use image::RgbaImage;
use rayon::prelude::*;

const MIN_STRENGTH: f32 = 28.0;
const MIN_FRACTION: f32 = 0.55;
const SCALE: f32 = 128.0;

/// A detected boundary is the first pixel on the right or below the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub pixel_boundary: u32,
    pub view_position: f32,
    pub strength: f32,
}

/// Query strong edges in the frozen screenshot. Each direction uses a
/// fixed-point distance so the index uses one extra RGBA image of memory.
pub struct BoundarySnapIndex {
    width: usize,
    height: usize,
    differences: Vec<[u16; 2]>,
}

impl BoundarySnapIndex {
    pub fn new(image: &RgbaImage) -> Option<Self> {
        let (w, h) = image.dimensions();
        if w < 2 || h < 2 || u64::from(w) * u64::from(h) > 40_000_000 {
            return None;
        }
        let width = w as usize;
        let height = h as usize;
        let mut differences = Vec::new();
        differences.try_reserve_exact(width * height).ok()?;
        differences.resize(width * height, [0, 0]);
        let src = image.as_raw();
        differences
            .par_chunks_exact_mut(width)
            .with_min_len(8)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, entry) in row.iter_mut().enumerate() {
                    let i = (y * width + x) * 4;
                    if x > 0 {
                        entry[0] = distance(src, i - 4, i);
                    }
                    if y > 0 {
                        entry[1] = distance(src, i - width * 4, i);
                    }
                }
            });
        Some(Self {
            width,
            height,
            differences,
        })
    }

    /// All coordinates and the search radius are relative to the screenshot, in pixels.
    pub fn vertical(&self, x: f32, y1: f32, y2: f32, radius: f32) -> Option<u32> {
        self.find(true, x, y1, y2, radius).map(|h| h.pixel_boundary)
    }
    pub fn horizontal(&self, y: f32, x1: f32, x2: f32, radius: f32) -> Option<u32> {
        self.find(false, y, x1, x2, radius)
            .map(|h| h.pixel_boundary)
    }

    /// Map a display-space query onto the bitmap. Supply [left, top, width, height]
    /// in logical units for the complete image, including any off-screen origin.
    pub fn nearest_vertical(
        &self,
        view: [f32; 4],
        x: f32,
        y1: f32,
        y2: f32,
        radius: f32,
    ) -> Option<Hit> {
        self.in_view(view, true, x, y1, y2, radius)
    }
    pub fn nearest_horizontal(
        &self,
        view: [f32; 4],
        y: f32,
        x1: f32,
        x2: f32,
        radius: f32,
    ) -> Option<Hit> {
        self.in_view(view, false, y, x1, x2, radius)
    }
    fn in_view(
        &self,
        [x, y, w, h]: [f32; 4],
        vertical: bool,
        at: f32,
        from: f32,
        to: f32,
        radius: f32,
    ) -> Option<Hit> {
        if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
            return None;
        }
        let sx = self.width as f32 / w;
        let sy = self.height as f32 / h;
        let (origin, across, scale, other) = if vertical {
            (x, y, sx, sy)
        } else {
            (y, x, sy, sx)
        };
        let mut hit = self.find(
            vertical,
            (at - origin) * scale,
            (from - across) * other,
            (to - across) * other,
            radius * scale,
        )?;
        hit.view_position = hit.pixel_boundary as f32 / scale + origin;
        Some(hit)
    }
    fn find(&self, vertical: bool, at: f32, from: f32, to: f32, radius: f32) -> Option<Hit> {
        if ![at, from, to, radius].iter().all(|n| n.is_finite()) || radius < 0.0 {
            return None;
        }
        let (size, span_size, step, channel) = if vertical {
            (self.width, self.height, self.width, 0)
        } else {
            (self.height, self.width, 1, 1)
        };
        let center = (at.round() as usize).min(size);
        let radius = (radius.round() as usize).clamp(1, size);
        let first = from.min(to).round() as usize;
        let last = (from.max(to).round() as usize).min(span_size - 1);
        if first > last {
            return None;
        }
        let count = (last - first + 1) as f32;
        // Nearest first, with the lower coordinate winning exact ties.
        for distance in 0..=radius {
            for boundary in [center.saturating_sub(distance), center + distance] {
                if boundary == 0 || boundary >= size {
                    continue;
                }
                let mut i = if vertical {
                    first * self.width + boundary
                } else {
                    boundary * self.width + first
                };
                let mut sum: u64 = 0;
                let mut support = 0;
                for _ in first..=last {
                    let diff = self.differences[i][channel];
                    sum += u64::from(diff);
                    support += (diff >= (MIN_STRENGTH * SCALE) as u16) as u32;
                    i += step;
                }
                let mean = sum as f32 / (SCALE * count);
                if mean >= MIN_STRENGTH && support as f32 / count >= MIN_FRACTION {
                    return Some(Hit {
                        pixel_boundary: boundary as u32,
                        view_position: boundary as f32,
                        strength: mean,
                    });
                }
                if distance == 0 {
                    break;
                }
            }
        }
        None
    }
}

fn distance(src: &[u8], i: usize, j: usize) -> u16 {
    let r = src[i] as f32 - src[j] as f32;
    let g = src[i + 1] as f32 - src[j + 1] as f32;
    let b = src[i + 2] as f32 - src[j + 2] as f32;
    ((r * r + g * g + b * b).sqrt() * SCALE).round() as u16
}
