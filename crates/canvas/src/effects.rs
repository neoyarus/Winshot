//! Censor effects: the finished pixels that cover a region of the image.

use rayon::prelude::*;
use tiny_skia::{IntSize, Pixmap, PixmapRef};

use crate::color::Color;
use crate::geom::Rect;
use crate::model::{Annotation, CensorMode, Picture};
use crate::picture::demultiply;
use crate::raster::{Surface, blur, rounded_rect};

const MAX_PIXELS: f64 = 128.0 * 1024.0 * 1024.0;

/// Applies the annotation's censor to what is under it. `scale` is image pixels per canvas unit.
pub(crate) fn bake(annotation: &Annotation, under: &Picture, scale: f64) -> Option<Picture> {
    let bounds = annotation.bounds();
    if !annotation.tool.is_censor() || !bounds.has_area() || bounds.w * bounds.h > MAX_PIXELS {
        return None;
    }
    let mode = annotation.effective_censor();
    if mode == CensorMode::Solid {
        let Color { r, g, b, a } = annotation.color;
        return Some(image::RgbaImage::from_pixel(1, 1, image::Rgba([r, g, b, a])).into());
    }
    let source = under.pixels()?;
    let region = bounds.scaled(scale);
    let (w, h) = point_size(bounds);
    let baked = match mode {
        CensorMode::Pixelate => mosaic(source, region, bounds)?,
        CensorMode::Blur => {
            let sigma = (w.min(h) as f64 * 0.03).max(10.0);
            let mut pixmap = resize(source, region, w, h, true)?;
            blur(&mut pixmap, sigma);
            pixmap
        }
        _ => erase(source, region, scale, w, h)?,
    };
    Some(demultiply(baked).into())
}

fn point_size(bounds: Rect) -> (u32, u32) {
    (bounds.w.round_ties_even().max(1.0) as u32, bounds.h.round_ties_even().max(1.0) as u32)
}

fn mosaic_size(bounds: Rect) -> (u32, u32) {
    let (w, h) = ((bounds.w * 2.0).max(1.0) as u32, (bounds.h * 2.0).max(1.0) as u32);
    if f64::from(w) * f64::from(h) > MAX_PIXELS {
        // Keep an oversized mask closed without allocating an oversized 2× copy.
        let (w, h) = point_size(bounds);
        ((w / 16).max(1), (h / 16).max(1))
    } else {
        (w, h)
    }
}

pub(crate) fn baked_pixels(a: &Annotation) -> u64 {
    let (w, h) = match a.effective_censor() {
        CensorMode::Solid => (1, 1),
        CensorMode::Pixelate => mosaic_size(a.bounds()),
        CensorMode::Blur | CensorMode::Erase => point_size(a.bounds()),
    };
    u64::from(w) * u64::from(h)
}

/// WPF first renders one pixel per point, reduces that 8× and then 2× with
/// interpolation, and finally expands the blocks with nearest-neighbor sampling.
fn mosaic(source: PixmapRef<'_>, region: Rect, bounds: Rect) -> Option<Pixmap> {
    let (w, h) = point_size(bounds);
    let (tw, th) = ((w / 8).max(1), (h / 8).max(1));
    let tiny =
        if region.w == f64::from(w) && region.h == f64::from(h) && region.x.fract() == 0. && region.y.fract() == 0. {
            resize(source, region, tw, th, true)?
        } else {
            let patch = resize(source, region, w, h, true)?;
            resize(patch.as_ref(), Rect::new(0., 0., w.into(), h.into()), tw, th, true)?
        };
    let (sw, sh) = ((tw / 2).max(1), (th / 2).max(1));
    let small = resize(tiny.as_ref(), Rect::new(0., 0., tw.into(), th.into()), sw, sh, true)?;
    let (ow, oh) = mosaic_size(bounds);
    if (ow, oh) == (sw, sh) {
        return Some(small);
    }
    expand_mosaic(small.as_ref(), ow, oh)
}

fn expand_mosaic(source: PixmapRef<'_>, w: u32, h: u32) -> Option<Pixmap> {
    let (sw, sh) = (source.width() as usize, source.height() as usize);
    let (w, h) = (w as usize, h as usize);
    // Use the same inverse f32 transform and pixel centers as tiny-skia.
    let inverse =
        tiny_skia::Transform::from_scale((w as f64 / sw as f64) as f32, (h as f64 / sh as f64) as f32).invert()?;
    let runs = |len, step, limit| {
        let sampled: Vec<_> = (0..len).map(|i| (((i as f32 + 0.5) * step) as usize).min(limit)).collect();
        sampled.chunk_by(|a, b| a == b).map(|run| (run[0], run.len())).collect::<Vec<_>>()
    };
    let columns = runs(w, inverse.sx, sw - 1);
    let rows = runs(h, inverse.sy, sh - 1);
    let mut expanded = Pixmap::new(w as u32, h as u32)?;
    let mut rest = expanded.data_mut().as_chunks_mut::<4>().0;
    let bands: Vec<_> = rows
        .into_iter()
        .map(|(y, count)| (y, rest.split_off_mut(..count * w).expect("complete output rows")))
        .collect();
    let source = source.data().as_chunks::<4>().0;
    bands.into_par_iter().for_each(|(y, band)| {
        let (first, remaining) = band.split_at_mut(w);
        let mut row = &mut *first;
        for &(x, count) in &columns {
            row.split_off_mut(..count).expect("complete output columns").fill(source[y * sw + x]);
        }
        for row in remaining.chunks_exact_mut(w) {
            row.copy_from_slice(first);
        }
    });
    Some(expanded)
}

/// Clamp the sampling position at the image edge when a censor extends outside it.
fn resize(source: PixmapRef<'_>, region: Rect, w: u32, h: u32, smooth: bool) -> Option<Pixmap> {
    let mut surface = Surface::new(w, h, tiny_skia::Transform::identity())?;
    let (sx, sy) = (f64::from(w) / region.w, f64::from(h) / region.h);
    let destination =
        Rect::new(-region.x * sx, -region.y * sy, f64::from(source.width()) * sx, f64::from(source.height()) * sy);
    let path = rounded_rect(Rect::new(0., 0., w.into(), h.into()), 0.);
    surface.fill_image(path, source, destination, smooth, true);
    Some(surface.pixmap)
}

type Rgba = [f32; 4];

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

/// Fills the region by blending between the pixels just outside its four edges.
fn erase(source: PixmapRef<'_>, region: Rect, scale: f64, w: u32, h: u32) -> Option<Pixmap> {
    const SAMPLES: i32 = 3;
    let (sw, sh) = (source.width() as f64, source.height() as f64);
    let data = source.data();
    let sample = |x: f64, y: f64| -> Rgba {
        let x = x.floor().clamp(0.0, sw - 1.0) as usize;
        let y = y.floor().clamp(0.0, sh - 1.0) as usize;
        let i = (y * source.width() as usize + x) * 4;
        std::array::from_fn(|c| data[i + c] as f32)
    };
    // An edge on the image border has nothing outside it, so the opposite edge stands in for it
    // instead of the pixels being erased.
    let (left, right) = (region.x > 0.0, region.right() < sw);
    let (top, bottom) = (region.y > 0.0, region.bottom() < sh);
    if !(left || right || top || bottom) {
        return Pixmap::from_vec(vec![0, 0, 0, 255], IntSize::from_wh(1, 1)?);
    }
    let pair = |first: bool, last: bool, at: &dyn Fn(f64, bool) -> Rgba| -> (Rgba, Rgba) {
        let side = |end: bool| {
            let mut sum = [0.0; 4];
            for d in 1..=SAMPLES {
                let s = at((d as f64 - 0.5) * scale, end);
                sum = std::array::from_fn(|c| sum[c] + s[c] / SAMPLES as f32);
            }
            sum
        };
        let (a, b) = (side(!first), side(last));
        (a, b)
    };
    let horizontal: Vec<_> = (0..h)
        .map(|y| {
            let cy = region.y + (y as f64 + 0.5) * region.h / h as f64;
            pair(left, right, &|d, end| sample(if end { region.right() + d } else { region.x - d }, cy))
        })
        .collect();
    let vertical: Vec<_> = (0..w)
        .map(|x| {
            let cx = region.x + (x as f64 + 0.5) * region.w / w as f64;
            pair(top, bottom, &|d, end| sample(cx, if end { region.bottom() + d } else { region.y - d }))
        })
        .collect();

    let mut out = Pixmap::new(w, h)?;
    out.data_mut().par_chunks_exact_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let ty = y as f32 / (h.max(2) - 1) as f32;
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let tx = x as f32 / (w.max(2) - 1) as f32;
            let across = mix(horizontal[y].0, horizontal[y].1, tx);
            let down = mix(vertical[x].0, vertical[x].1, ty);
            let color = if !left && !right {
                down
            } else if !top && !bottom {
                across
            } else {
                mix(across, down, 0.5)
            };
            for c in 0..4 {
                p[c] = color[c] as u8;
            }
        }
    });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mosaic_expansion_matches_nearest_neighbor_rasterization() {
        for (sw, sh, w, h) in [(1, 1, 63, 51), (3, 5, 80, 115), (7, 13, 34, 95), (127, 17, 4179, 567)] {
            let mut source = Pixmap::new(sw, sh).unwrap();
            for (i, p) in source.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let a = (i * 61) as u8;
                *p = [a / 2, a / 3, a, a];
            }
            let region = Rect::new(0., 0., sw.into(), sh.into());
            let expected = resize(source.as_ref(), region, w, h, false).unwrap();
            let expanded = expand_mosaic(source.as_ref(), w, h).unwrap();
            assert_eq!(expanded.data(), expected.data(), "{sw}×{sh} → {w}×{h}");
        }
    }
}
