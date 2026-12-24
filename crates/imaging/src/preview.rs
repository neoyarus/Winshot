//! Bounded area filtering for live previews in straight alpha.
//!
//! Integrate exact pixel coverage at ordinary zoom levels. On a very long
//! scroll capture, probe four adjacent pairs per axis so a thumbnail update
//! never requires reading the entire growing canvas.

use image::RgbaImage;
use rayon::prelude::*;

#[derive(Clone, Copy, Default)]
struct Weights {
    taps: [(u32, u32); 8],
    len: usize,
}

impl Weights {
    fn for_pixel(index: u32, source: u32, target: u32) -> Self {
        // All positions share a denominator of target, so even a half-covered
        // edge pixel can be weighed without a floating-point conversion.
        let (s, t) = (source as u64, target as u64);
        let lo = index as u64 * s;
        let hi = lo + s;
        let first = lo / t;
        let end = hi.div_ceil(t);
        let len = (end - first) as usize;
        let mut taps = [(0, 0); 8];
        if len <= 8 {
            for (position, tap) in (first..end).zip(&mut taps) {
                let covered = hi.min((position + 1) * t) - lo.max(position * t);
                *tap = (position as u32, covered as u32);
            }
            Self { taps, len }
        } else {
            for i in 0..4 {
                let center = ((lo + s * (2 * i + 1) as u64 / 8) / t) as u32;
                taps[2 * i] = (center - 1, 1);
                taps[2 * i + 1] = (center, 1);
            }
            Self { taps, len: 8 }
        }
    }

    fn samples(&self) -> &[(u32, u32)] {
        &self.taps[..self.len]
    }
}

pub(crate) fn thumbnail(
    bytes: &[u8],
    (w, h): (u32, u32),
    (width, height): (u32, u32),
) -> RgbaImage {
    debug_assert!(w > 0 && h > 0 && width > 0 && height > 0);
    debug_assert_eq!(bytes.len(), w as usize * h as usize * 4);
    if (width, height) == (w, h) {
        return RgbaImage::from_raw(w, h, bytes.to_vec()).expect("complete source rows");
    }
    // Cache column coverage across rows, without allocating a table as wide
    // as a panoramic full-size export.
    let columns: Vec<_> = (0..width.min(16384))
        .map(|x| Weights::for_pixel(x, w, width))
        .collect();
    let source = bytes.as_chunks::<4>().0;
    let mut target = RgbaImage::new(width, height);
    target
        .as_mut()
        .par_chunks_exact_mut(width as usize * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let rows = Weights::for_pixel(y as u32, h, height);
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let extra;
                let cols = if let Some(c) = columns.get(x) {
                    c
                } else {
                    extra = Weights::for_pixel(x as u32, w, width);
                    &extra
                };
                let mut rgb = [0_u64; 3];
                let mut alpha = 0_u64;
                let mut coverage = 0_u64;
                for &(iy, wy) in rows.samples() {
                    let start = iy as usize * w as usize;
                    let line = &source[start..start + w as usize];
                    for &(ix, wx) in cols.samples() {
                        let p = line[ix as usize];
                        let area = wx as u64 * wy as u64;
                        let opacity = p[3] as u64 * area;
                        for c in 0..3 {
                            rgb[c] += p[c] as u64 * opacity;
                        }
                        alpha += opacity;
                        coverage += area;
                    }
                }
                for c in 0..3 {
                    pixel[c] = ((rgb[c] + alpha / 2) / alpha.max(1)) as u8;
                }
                pixel[3] = ((alpha + coverage / 2) / coverage) as u8;
            }
        });
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn averaging_invisible_colors_does_not_add_a_halo() {
        let image = RgbaImage::from_fn(2, 2, |x, y| {
            if x == y {
                Rgba([230, 10, 0, 255])
            } else {
                Rgba([0, 255, 244, 0])
            }
        });
        assert_eq!(
            thumbnail(image.as_raw(), (2, 2), (1, 1))[(0, 0)],
            Rgba([230, 10, 0, 128])
        );
    }

    #[test]
    fn fractional_coverage_and_thin_lines_survive_downscaling() {
        let middle =
            RgbaImage::from_fn(3, 1, |x, _| Rgba([if x == 1 { 255 } else { 0 }, 0, 0, 255]));
        let reduced = thumbnail(middle.as_raw(), (3, 1), (2, 1));
        assert!(reduced.pixels().all(|p| *p == Rgba([85, 0, 0, 255])));
        for n in [8, 9, 10, 17, 99, 1024, 4096] {
            let stripes = RgbaImage::from_fn(1, n, |_, y| {
                Rgba([0, 0, if y % 2 == 0 { 255 } else { 0 }, 255])
            });
            let pixel = thumbnail(stripes.as_raw(), (1, n), (1, 1))[(0, 0)];
            assert_eq!(pixel, Rgba([0, 0, 128, 255]));
        }
    }

    #[test]
    fn sample_windows_stay_within_the_source() {
        for source in 1..120 {
            for target in 1..=source {
                for x in 0..target {
                    let weights = Weights::for_pixel(x, source, target);
                    assert!(!weights.samples().is_empty());
                    assert!(weights.samples().iter().all(|&(i, w)| i < source && w > 0));
                }
            }
        }
    }
}
