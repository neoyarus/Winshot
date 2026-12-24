//! Pixel conversion, scaling and blending on the CPU. Colour is BGRA unless noted.

/// Converts top-down BGRA to limited-range BT.709 NV12. Width and height must be even.
pub fn bgra_to_nv12(bgra: &[u8], stride: usize, width: usize, height: usize, out: &mut Vec<u8>) {
    out.resize(width * height * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(width * height);
    for (y, (luma, chroma)) in luma
        .chunks_exact_mut(width * 2)
        .zip(chroma.chunks_exact_mut(width))
        .enumerate()
    {
        let top = &bgra[y * 2 * stride..][..width * 4];
        let bottom = &bgra[(y * 2 + 1) * stride..][..width * 4];
        let (first, second) = luma.split_at_mut(width);
        for (out, p) in first.iter_mut().zip(top.chunks_exact(4)) {
            *out = to_luma(p);
        }
        for (out, p) in second.iter_mut().zip(bottom.chunks_exact(4)) {
            *out = to_luma(p);
        }
        for ((out, a), c) in chroma
            .chunks_exact_mut(2)
            .zip(top.chunks_exact(8))
            .zip(bottom.chunks_exact(8))
        {
            let sum = |i: usize| {
                i32::from(a[i]) + i32::from(a[i + 4]) + i32::from(c[i]) + i32::from(c[i + 4])
            };
            let (b, g, r) = (sum(0), sum(1), sum(2));
            out[0] = (128 + ((112 * b - 87 * g - 25 * r + 512) >> 10)) as u8;
            out[1] = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)) as u8;
        }
    }
}

fn to_luma(p: &[u8]) -> u8 {
    (16 + ((16 * u32::from(p[0]) + 157 * u32::from(p[1]) + 47 * u32::from(p[2]) + 128) >> 8)) as u8
}

/// A decoded NV12 picture in borrowed memory.
pub struct Nv12<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    /// Rows of luma before the chroma plane starts, which can exceed the visible height.
    pub coded_height: usize,
}

/// Converts limited-range NV12 to opaque BGRA.
pub fn nv12_to_bgra(source: &Nv12, width: usize, height: usize, bt709: bool) -> Vec<u8> {
    let (rv, gu, gv, bu) = if bt709 {
        (459, 55, 136, 541)
    } else {
        (409, 100, 208, 516)
    };
    let mut out = vec![255; width * height * 4];
    let chroma = &source.data[source.stride * source.coded_height..];
    for (y, row) in out.chunks_exact_mut(width * 4).enumerate() {
        let luma = &source.data[y * source.stride..];
        let uv = &chroma[y / 2 * source.stride..];
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let c = 298 * (i32::from(luma[x]) - 16) + 128;
            let u = i32::from(uv[x & !1]) - 128;
            let v = i32::from(uv[x | 1]) - 128;
            p[0] = ((c + bu * u) >> 8).clamp(0, 255) as u8;
            p[1] = ((c - gu * u - gv * v) >> 8).clamp(0, 255) as u8;
            p[2] = ((c + rv * v) >> 8).clamp(0, 255) as u8;
        }
    }
    out
}

/// A tightly packed BGRA image.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Bitmap {
    /// The largest centred part with the given aspect ratio, resized. Shrinking averages every covered pixel.
    pub fn cover(&self, width: usize, height: usize, mirror: bool) -> Bitmap {
        let (w, h) = (self.width as f64, self.height as f64);
        let scale = (width as f64 / w).max(height as f64 / h);
        let (crop_w, crop_h) = (width as f64 / scale, height as f64 / scale);
        let columns = spans((w - crop_w) / 2.0, crop_w, width, self.width);
        let rows = spans((h - crop_h) / 2.0, crop_h, height, self.height);
        let mut out = vec![255; width * height * 4];
        let mut line = vec![[0f32; 3]; width];
        for (row, target) in rows.iter().zip(out.chunks_exact_mut(width * 4)) {
            line.fill([0.0; 3]);
            for &(y, weight) in row {
                let source = &self.data[y * self.width * 4..][..self.width * 4];
                for (sum, column) in line.iter_mut().zip(&columns) {
                    for &(x, w) in column {
                        for (sum, value) in sum.iter_mut().zip(&source[x * 4..x * 4 + 3]) {
                            *sum += f32::from(*value) * w * weight;
                        }
                    }
                }
            }
            for (x, sum) in line.iter().enumerate() {
                let x = if mirror { width - 1 - x } else { x };
                for (out, sum) in target[x * 4..x * 4 + 3].iter_mut().zip(sum) {
                    *out = (sum + 0.5) as u8;
                }
            }
        }
        Bitmap {
            width,
            height,
            data: out,
        }
    }

    pub fn resize(&self, width: usize, height: usize) -> Bitmap {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        self.cover(width, height, false)
    }
}

/// For each output pixel, the source pixels it covers and their shares: bilinear when growing, area when shrinking.
fn spans(start: f64, length: f64, count: usize, limit: usize) -> Vec<Vec<(usize, f32)>> {
    let step = length / count as f64;
    let reach = step.max(1.0);
    (0..count)
        .map(|i| {
            let centre = start + (i as f64 + 0.5) * step;
            let (from, to) = (centre - reach / 2.0, centre + reach / 2.0);
            let mut span: Vec<(usize, f32)> = Vec::new();
            for x in from.floor() as i64..to.ceil() as i64 {
                let share = (to.min(x as f64 + 1.0) - from.max(x as f64)) as f32;
                if share <= 0.0 {
                    continue;
                }
                let x = x.clamp(0, limit as i64 - 1) as usize;
                match span.last_mut() {
                    Some(last) if last.0 == x => last.1 += share,
                    _ => span.push((x, share)),
                }
            }
            let total: f32 = span.iter().map(|s| s.1).sum();
            span.iter_mut().for_each(|s| s.1 /= total);
            span
        })
        .collect()
}

/// A premultiplied BGRA picture to draw over a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub x: i32,
    pub y: i32,
    pub image: std::sync::Arc<Bitmap>,
    pub opacity: f32,
}

/// A rectangle inside a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Patch {
    /// The part of the frame this patch touches.
    pub fn area(&self, width: usize, height: usize) -> Option<Area> {
        let left = i64::from(self.x).clamp(0, width as i64);
        let top = i64::from(self.y).clamp(0, height as i64);
        let right = (i64::from(self.x) + self.image.width as i64).clamp(0, width as i64);
        let bottom = (i64::from(self.y) + self.image.height as i64).clamp(0, height as i64);
        (right > left && bottom > top).then_some(Area {
            x: left as usize,
            y: top as usize,
            width: (right - left) as usize,
            height: (bottom - top) as usize,
        })
    }

    /// Blends onto `target`, whose first byte is the frame's pixel at `area`'s corner.
    pub fn blend(&self, target: &mut [u8], stride: usize, area: Area) {
        let opacity = (self.opacity.clamp(0.0, 1.0) * 256.0) as u32;
        let left = (area.x as i64 - i64::from(self.x)) as usize;
        let top = (area.y as i64 - i64::from(self.y)) as usize;
        for y in 0..area.height {
            let source = &self.image.data[((top + y) * self.image.width + left) * 4..];
            let row = &mut target[y * stride..][..area.width * 4];
            for (out, p) in row.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
                let keep = 255 - ((u32::from(p[3]) * opacity) >> 8);
                for (out, value) in out.iter_mut().zip(p) {
                    let value =
                        ((u32::from(*value) * opacity) >> 8) + (u32::from(*out) * keep + 127) / 255;
                    *out = value.min(255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn solid(width: usize, height: usize, bgra: [u8; 4]) -> Bitmap {
        Bitmap {
            width,
            height,
            data: bgra.repeat(width * height),
        }
    }

    #[test]
    fn nv12_round_trip_keeps_colours() {
        for colour in [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [30, 60, 220, 255],
            [200, 90, 20, 255],
        ] {
            // Four bytes of padding per row.
            let mut source = Vec::new();
            for _ in 0..6 {
                source.extend(colour.repeat(8));
                source.extend([9; 4]);
            }
            let mut nv12 = Vec::new();
            bgra_to_nv12(&source, 36, 8, 6, &mut nv12);
            let picture = Nv12 {
                data: &nv12,
                stride: 8,
                coded_height: 6,
            };
            for p in nv12_to_bgra(&picture, 8, 6, true).chunks_exact(4) {
                for (a, b) in p.iter().zip(colour) {
                    assert!(a.abs_diff(b) <= 4, "{p:?} {colour:?}");
                }
            }
        }
    }

    #[test]
    fn resizing_averages_and_mirrors() {
        let mut image = solid(4, 2, [0, 0, 0, 255]);
        for y in 0..2 {
            image.data[y * 16 + 8..y * 16 + 16].fill(200);
        }
        let small = image.resize(2, 1);
        assert_eq!((small.data[0], small.data[4]), (0, 200));
        let mirrored = image.cover(2, 1, true);
        assert_eq!((mirrored.data[0], mirrored.data[4]), (200, 0));
        let square = solid(64, 36, [10, 20, 30, 255]).cover(90, 90, false);
        assert!(square.data.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
    }

    #[test]
    fn patches_blend_and_clip() {
        let mut frame = solid(4, 4, [100, 100, 100, 255]);
        let mut patch = Patch {
            x: -1,
            y: 3,
            image: Arc::new(solid(3, 3, [128, 0, 0, 128])),
            opacity: 1.0,
        };
        let area = patch.area(4, 4).unwrap();
        assert_eq!(
            area,
            Area {
                x: 0,
                y: 3,
                width: 2,
                height: 1
            }
        );
        patch.blend(&mut frame.data[3 * 16..], 16, area);
        assert_eq!(&frame.data[48..52], [178, 50, 50, 255]);
        assert_eq!(&frame.data[56..60], [100, 100, 100, 255]);
        assert_eq!(&frame.data[32..36], [100, 100, 100, 255]);
        patch.x = 4;
        assert_eq!(patch.area(4, 4), None);
    }
}
