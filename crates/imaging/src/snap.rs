use std::sync::Arc;

use image::RgbaImage;

const MIN_STRENGTH: f32 = 28.0;
const MIN_FRACTION: f32 = 0.55;

/// A detected boundary is the first pixel on the right or below the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub pixel_boundary: u32,
    pub view_position: f32,
    pub strength: f32,
}

/// Share the frozen RGBA capture and read RGB only where an edge is queried.
pub struct BoundarySnapIndex {
    image: Arc<RgbaImage>,
}

impl BoundarySnapIndex {
    pub fn new(image: Arc<RgbaImage>) -> Option<Self> {
        let (w, h) = image.dimensions();
        if w < 2 || h < 2 || u64::from(w) * u64::from(h) > 40_000_000 {
            return None;
        }
        Some(Self { image })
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
        let sx = self.image.width() as f32 / w;
        let sy = self.image.height() as f32 / h;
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
        let (width, height) = (self.image.width() as usize, self.image.height() as usize);
        let pixels = self.image.as_raw().as_chunks::<4>().0;
        let (size, span_size, step, neighbor) = if vertical {
            (width, height, width, 1)
        } else {
            (height, width, 1, width)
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
                    first * width + boundary
                } else {
                    boundary * width + first
                };
                let mut sum = 0.;
                let mut support = 0;
                for start in (first..=last).step_by(64) {
                    let end = (start + 64).min(last + 1);
                    for _ in start..end {
                        let diff = color_distance(pixels[i], pixels[i - neighbor]);
                        sum += diff;
                        support += (diff >= MIN_STRENGTH) as u32;
                        i += step;
                    }
                    let remaining = (last + 1 - end) as u32;
                    if ((support + remaining) as f32) / count < MIN_FRACTION {
                        break;
                    }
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

fn color_distance(a: [u8; 4], b: [u8; 4]) -> f32 {
    let r = f32::from(a[0]) - f32::from(b[0]);
    let g = f32::from(a[1]) - f32::from(b[1]);
    let b = f32::from(a[2]) - f32::from(b[2]);
    (r * r + g * g + b * b).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn shares_capture_pixels_and_ignores_alpha_at_edges() {
        let image = Arc::new(RgbaImage::from_fn(12, 10, |x, y| {
            let gray = if y >= 6 { 225 } else { 25 };
            Rgba([gray, gray, gray, if x >= 5 { 255 } else { 0 }])
        }));
        let snap = BoundarySnapIndex::new(image.clone()).unwrap();
        assert!(Arc::ptr_eq(&image, &snap.image));
        assert_eq!(snap.vertical(5., 0., 9., 2.), None);
        assert_eq!(snap.horizontal(5., 0., 11., 2.), Some(6));
    }

    #[test]
    fn an_edge_can_reach_the_support_threshold_near_the_end() {
        let image = RgbaImage::from_fn(2, 200, |x, y| {
            let gray = if x == 1 && y >= 90 { 255 } else { 0 };
            Rgba([gray, gray, gray, 255])
        });
        let snap = BoundarySnapIndex::new(image.into()).unwrap();
        assert_eq!(snap.vertical(1., 0., 199., 1.), Some(1));
        assert_eq!(snap.vertical(1., 0., 198., 1.), None);
    }
}
