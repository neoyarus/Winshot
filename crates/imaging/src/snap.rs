use image::RgbaImage;
use rayon::prelude::*;

const MIN_STRENGTH: f32 = 28.0;
const MIN_FRACTION: f32 = 0.55;

/// A detected boundary is the first pixel on the right or below the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub pixel_boundary: u32,
    pub view_position: f32,
    pub strength: f32,
}

/// Keep only RGB and compute the original floating-point distances on the
/// candidate rows or columns. Quantizing them can turn a weak edge into a snap.
pub struct BoundarySnapIndex {
    width: usize,
    height: usize,
    colors: Vec<[u8; 3]>,
}

impl BoundarySnapIndex {
    pub fn new(image: &RgbaImage) -> Option<Self> {
        let (w, h) = image.dimensions();
        if w < 2 || h < 2 || u64::from(w) * u64::from(h) > 40_000_000 {
            return None;
        }
        let width = w as usize;
        let height = h as usize;
        let mut colors = Vec::new();
        colors.try_reserve_exact(width * height).ok()?;
        colors.resize(width * height, [0; 3]);
        colors
            .par_iter_mut()
            .zip(image.as_raw().as_chunks::<4>().0.par_iter())
            .with_min_len(16384)
            .for_each(|(rgb, p)| rgb.copy_from_slice(&p[..3]));
        Some(Self {
            width,
            height,
            colors,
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
        if ![at, from, to, radius].iter().all(|n| n.is_finite()) {
            return None;
        }
        let (size, span_size, step, neighbor) = if vertical {
            (self.width, self.height, self.width, 1)
        } else {
            (self.height, self.width, 1, self.width)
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
                let mut sum = 0.;
                let mut support = 0;
                for _ in first..=last {
                    let diff = color_distance(self.colors[i], self.colors[i - neighbor]);
                    sum += diff;
                    support += (diff >= MIN_STRENGTH) as u32;
                    i += step;
                }
                let mean = sum / count;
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

fn color_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let r = f32::from(a[0]) - f32::from(b[0]);
    let g = f32::from(a[1]) - f32::from(b[1]);
    let b = f32::from(a[2]) - f32::from(b[2]);
    (r * r + g * g + b * b).sqrt()
}
