//! Streaming GIF89a writer. Each frame stores only its changed rectangle with its own palette.

use anyhow::{Result, ensure};
use std::io::Write;

const BINS: usize = 1 << 15;
/// Smaller changes are the video encoder's noise. The bins of a palette are as wide.
const NOISE: u8 = 8;

pub struct GifWriter<W: Write> {
    out: W,
    width: usize,
    height: usize,
    /// What the GIF shows, without changes that were too small.
    shown: Vec<u8>,
    /// The encoded frame waiting for its delay, and when it appears in hundredths of a second.
    pending: Option<(u64, Vec<u8>)>,
}

impl<W: Write> GifWriter<W> {
    pub fn new(mut out: W, width: usize, height: usize) -> Result<Self> {
        ensure!(
            (1..=65535).contains(&width) && (1..=65535).contains(&height),
            "this size cannot be saved as a GIF"
        );
        out.write_all(b"GIF89a")?;
        out.write_all(&(width as u16).to_le_bytes())?;
        out.write_all(&(height as u16).to_le_bytes())?;
        out.write_all(&[0x70, 0, 0, 0x21, 0xff, 11])?;
        // Loop forever.
        out.write_all(b"NETSCAPE2.0\x03\x01\x00\x00\x00")?;
        Ok(Self {
            out,
            width,
            height,
            shown: Vec::new(),
            pending: None,
        })
    }

    /// Adds a tightly packed BGRA frame shown from `at` hundredths of a second. Unchanged frames extend the last one.
    pub fn frame(&mut self, bgra: &[u8], at: u64) -> Result<()> {
        ensure!(
            bgra.len() == self.width * self.height * 4,
            "a GIF frame has the wrong size"
        );
        let Some(area) = self.changed(bgra) else {
            return Ok(());
        };
        let encoded = encode(bgra, self.width, area);
        self.write_pending(at)?;
        self.pending = Some((at, encoded));
        if self.shown.is_empty() {
            self.shown.extend_from_slice(bgra);
        }
        let [left, top, right, bottom] = area;
        for y in top..bottom {
            let row = (y * self.width + left) * 4..(y * self.width + right) * 4;
            self.shown[row.clone()].copy_from_slice(&bgra[row]);
        }
        Ok(())
    }

    pub fn finish(mut self, end: u64) -> Result<W> {
        ensure!(self.pending.is_some(), "the recording has no frames");
        self.write_pending(end)?;
        self.out.write_all(&[0x3b])?;
        self.out.flush()?;
        Ok(self.out)
    }

    /// Left, top, right and bottom of what changed, with exclusive ends.
    fn changed(&self, bgra: &[u8]) -> Option<[usize; 4]> {
        if self.shown.is_empty() {
            return Some([0, 0, self.width, self.height]);
        }
        let row = self.width * 4;
        let mut area: Option<[usize; 4]> = None;
        for (y, (new, old)) in bgra
            .chunks_exact(row)
            .zip(self.shown.chunks_exact(row))
            .enumerate()
        {
            if new == old {
                continue;
            }
            let differs = |(a, b): (&[u8], &[u8])| (0..3).any(|i| a[i].abs_diff(b[i]) > NOISE);
            let mut pixels = new.chunks_exact(4).zip(old.chunks_exact(4));
            let Some(left) = pixels.position(differs) else {
                continue;
            };
            let right = self.width
                - new
                    .chunks_exact(4)
                    .zip(old.chunks_exact(4))
                    .rev()
                    .position(differs)
                    .unwrap_or(0);
            let area = area.get_or_insert([left, y, right, y + 1]);
            *area = [area[0].min(left), area[1], area[2].max(right), y + 1];
        }
        area
    }

    fn write_pending(&mut self, until: u64) -> Result<()> {
        if let Some((start, data)) = self.pending.take() {
            let mut left = until.saturating_sub(start).max(1);
            while left > 0 {
                let delay = left.min(65535) as u16;
                let [low, high] = delay.to_le_bytes();
                self.out.write_all(&[0x21, 0xf9, 4, 4, low, high, 0, 0])?;
                self.out.write_all(&data)?;
                left -= u64::from(delay);
            }
        }
        Ok(())
    }
}

fn bin(p: &[u8]) -> usize {
    usize::from(p[2] >> 3) << 10 | usize::from(p[1] >> 3) << 5 | usize::from(p[0] >> 3)
}

fn encode(bgra: &[u8], width: usize, [left, top, right, bottom]: [usize; 4]) -> Vec<u8> {
    let rows = || {
        (top..bottom)
            .flat_map(|y| bgra[(y * width + left) * 4..(y * width + right) * 4].chunks_exact(4))
    };
    let mut colours = vec![[0u64; 4]; BINS];
    for p in rows() {
        let colour = &mut colours[bin(p)];
        for (sum, value) in colour.iter_mut().zip([p[2], p[1], p[0], 1]) {
            *sum += u64::from(value);
        }
    }
    let (palette, lookup) = quantize(&colours);
    let bits = (1..8).find(|b| 1 << b >= palette.len()).unwrap_or(8);

    let mut out = vec![0x2c];
    for value in [left, top, right - left, bottom - top] {
        out.extend((value as u16).to_le_bytes());
    }
    out.push(0x80 | (bits as u8 - 1));
    out.extend(palette.iter().flatten());
    out.resize(out.len() + 3 * ((1 << bits) - palette.len()), 0);
    let mut lzw = Lzw::new(&mut out, bits.max(2));
    for p in rows() {
        lzw.add(lookup[bin(p)]);
    }
    lzw.finish();
    out
}

/// Median cut over the used 15-bit colours. Returns at most 256 colours and each bin's index.
fn quantize(colours: &[[u64; 4]]) -> (Vec<[u8; 3]>, Vec<u8>) {
    let mut used: Vec<u16> = (0..BINS as u16)
        .filter(|&i| colours[i as usize][3] > 0)
        .collect();
    let channel = |bin: u16, axis: usize| bin >> (10 - axis * 5) & 31;
    // The axis with the widest spread, and how much splitting there helps.
    let measure = |bins: &[u16]| {
        let count: u64 = bins.iter().map(|&b| colours[b as usize][3]).sum();
        (0..3)
            .map(|axis| {
                let values = bins.iter().map(|&b| channel(b, axis));
                let range = values.clone().max().unwrap_or(0) - values.min().unwrap_or(0);
                (axis, u64::from(range))
            })
            .max_by_key(|&(_, range)| range)
            .map(|(axis, range)| {
                let weight = (count as f64).sqrt() * (range * range) as f64;
                (axis, weight)
            })
            .unwrap_or((0, 0.0))
    };
    let mut boxes = vec![(0, used.len(), measure(&used))];
    while boxes.len() < 256 {
        let Some(widest) = (0..boxes.len())
            .filter(|&i| boxes[i].2.1 > 0.0)
            .max_by(|&a, &b| boxes[a].2.1.total_cmp(&boxes[b].2.1))
        else {
            break;
        };
        let (start, end, (axis, _)) = boxes[widest];
        let bins = &mut used[start..end];
        bins.sort_unstable_by_key(|&b| channel(b, axis));
        let total: u64 = bins.iter().map(|&b| colours[b as usize][3]).sum();
        let mut seen = 0;
        let half = bins
            .iter()
            .position(|&b| {
                seen += colours[b as usize][3];
                seen * 2 >= total
            })
            .unwrap_or(0);
        let middle = (half + 1).min(bins.len() - 1);
        let (low, high) = (measure(&bins[..middle]), measure(&bins[middle..]));
        boxes[widest] = (start, start + middle, low);
        boxes.push((start + middle, end, high));
    }

    let mut lookup = vec![0; BINS];
    let palette = boxes
        .iter()
        .enumerate()
        .map(|(index, &(start, end, _))| {
            let mut sum = [0u64; 4];
            for &b in &used[start..end] {
                lookup[b as usize] = index as u8;
                for (sum, value) in sum.iter_mut().zip(colours[b as usize]) {
                    *sum += value;
                }
            }
            let average = |i: usize| ((sum[i] + sum[3] / 2) / sum[3].max(1)) as u8;
            [average(0), average(1), average(2)]
        })
        .collect();
    (palette, lookup)
}

struct Lzw<'a> {
    out: &'a mut Vec<u8>,
    codes: Vec<u32>,
    min_width: u32,
    width: u32,
    next: u16,
    prefix: Option<u16>,
    bits: u32,
    bit_count: u32,
    block: Vec<u8>,
}

impl<'a> Lzw<'a> {
    const TABLE_BITS: u32 = 13;
    const TABLE_SIZE: usize = 1 << Self::TABLE_BITS;

    fn new(out: &'a mut Vec<u8>, min_width: u32) -> Self {
        out.push(min_width as u8);
        let mut lzw = Self {
            out,
            codes: vec![0; Self::TABLE_SIZE],
            min_width,
            width: 0,
            next: 0,
            prefix: None,
            bits: 0,
            bit_count: 0,
            block: Vec::with_capacity(255),
        };
        lzw.reset();
        lzw.emit(1 << min_width);
        lzw
    }

    fn reset(&mut self) {
        self.codes.fill(0);
        self.width = self.min_width + 1;
        self.next = (1 << self.min_width) + 2;
    }

    fn add(&mut self, index: u8) {
        let Some(prefix) = self.prefix else {
            self.prefix = Some(index.into());
            return;
        };
        let key = u32::from(prefix) << 8 | u32::from(index);
        let mut slot = (key.wrapping_mul(0x9e37_79b1) >> (32 - Self::TABLE_BITS)) as usize;
        // The 12-bit dictionary occupies less than half the table even before a reset.
        while self.codes[slot] != 0 {
            let entry = self.codes[slot];
            if entry >> 12 == key {
                self.prefix = Some((entry & 0xfff) as u16);
                return;
            }
            slot = (slot + 1) & (Self::TABLE_SIZE - 1);
        }
        self.emit(prefix);
        if self.next < 4096 {
            self.codes[slot] = (key << 12) | u32::from(self.next);
            self.next += 1;
            if u32::from(self.next) > 1 << self.width {
                self.width += 1;
            }
        } else {
            self.emit(1 << self.min_width);
            self.reset();
        }
        self.prefix = Some(index.into());
    }

    fn emit(&mut self, code: u16) {
        self.bits |= u32::from(code) << self.bit_count;
        self.bit_count += self.width;
        while self.bit_count >= 8 {
            self.byte(self.bits as u8);
            self.bits >>= 8;
            self.bit_count -= 8;
        }
    }

    fn byte(&mut self, value: u8) {
        self.block.push(value);
        if self.block.len() == 255 {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.block.is_empty() {
            self.out.push(self.block.len() as u8);
            self.out.append(&mut self.block);
        }
    }

    fn finish(mut self) {
        if let Some(prefix) = self.prefix {
            self.emit(prefix);
        }
        if u32::from(self.next) == 1 << self.width && self.width < 12 {
            self.width += 1;
        }
        self.emit((1 << self.min_width) + 1);
        if self.bit_count > 0 {
            self.byte(self.bits as u8);
        }
        self.flush();
        self.out.push(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{AnimationDecoder, codecs::gif::GifDecoder};
    use std::io::Cursor;

    fn decode(data: Vec<u8>) -> Vec<image::Frame> {
        GifDecoder::new(Cursor::new(data))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap()
    }

    #[test]
    fn noise_is_left_out_but_slow_changes_are_not() {
        let mut gif = GifWriter::new(Vec::new(), 4, 4).unwrap();
        let mut shown = Vec::new();
        for i in 0..20u8 {
            gif.frame(&[100 + i; 64], u64::from(i) * 10).unwrap();
            shown.push(gif.shown[0]);
        }
        assert_eq!(shown[8], 100);
        assert_eq!(shown[9], 109);
        assert_eq!(shown[19], 118);
    }

    #[test]
    fn decodes_to_the_same_pictures() {
        let (w, h) = (97, 61);
        // Noise fills the LZW table and needs every palette entry.
        let mut seed = 7u32;
        let mut noise = vec![255; w * h * 4];
        for p in noise.chunks_exact_mut(4) {
            for value in &mut p[..3] {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *value = (seed >> 24) as u8;
            }
        }
        let flat: Vec<u8> = [40, 80, 160, 255].repeat(w * h);
        let mut spot = flat.clone();
        spot[(30 * w + 50) * 4..][..3].copy_from_slice(&[0, 0, 255]);

        let mut gif = GifWriter::new(Vec::new(), w, h).unwrap();
        gif.frame(&noise, 0).unwrap();
        gif.frame(&noise, 5).unwrap();
        gif.frame(&flat, 10).unwrap();
        gif.frame(&spot, 20).unwrap();
        let frames = decode(gif.finish(50).unwrap());
        assert_eq!(frames.len(), 3);
        let delays: Vec<u32> = frames
            .iter()
            .map(|f| f.delay().numer_denom_ms().0)
            .collect();
        assert_eq!(delays, [100, 100, 300]);

        let rgb = |i: usize, x: u32, y: u32| frames[i].buffer().get_pixel(x, y).0;
        assert_eq!(rgb(1, 3, 3), [160, 80, 40, 255]);
        assert_eq!(rgb(2, 50, 30), [255, 0, 0, 255]);
        assert_eq!(rgb(2, 51, 30), [160, 80, 40, 255]);
        let error: u64 = frames[0]
            .buffer()
            .pixels()
            .zip(noise.chunks_exact(4))
            .map(|(a, b)| u64::from(a.0[0].abs_diff(b[2])))
            .sum();
        assert!(error / (w * h) as u64 <= 24, "average error {error}");
    }

    #[test]
    fn needs_a_frame() {
        assert!(GifWriter::new(Vec::new(), 4, 4).unwrap().finish(1).is_err());
        assert!(GifWriter::new(Vec::new(), 0, 4).is_err());
    }

    #[test]
    fn a_full_lzw_dictionary_preserves_every_index_after_reset() {
        let mut random = 1u32;
        let bgra: Vec<_> = (0..128 * 128)
            .flat_map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let value = random as u8;
                [value & 0xc0, (value & 0x38) << 2, (value & 7) << 5, 255]
            })
            .collect();
        let mut gif = GifWriter::new(Vec::new(), 128, 128).unwrap();
        gif.frame(&bgra, 0).unwrap();
        let frames = decode(gif.finish(10).unwrap());
        assert_eq!(frames.len(), 1);
        for (decoded, source) in frames[0].buffer().pixels().zip(bgra.chunks_exact(4)) {
            assert_eq!(decoded.0, [source[2], source[1], source[0], 255]);
        }
    }

    #[test]
    fn long_holds_are_split() {
        let mut gif = GifWriter::new(Vec::new(), 2, 2).unwrap();
        gif.frame(&[1; 16], 0).unwrap();
        assert_eq!(decode(gif.finish(70_000).unwrap()).len(), 2);
    }
}
