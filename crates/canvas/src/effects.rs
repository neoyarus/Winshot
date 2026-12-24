//! Censor effects: the finished pixels that cover a region of the image.

use rayon::prelude::*;
use tiny_skia::{IntSize, Pixmap, PixmapRef};

use crate::color::Color;
use crate::geom::Rect;
use crate::model::{Annotation, CensorMode, Picture};
use crate::picture::demultiply;
use crate::raster::blur;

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
    let (w, h) = (bounds.w.round().max(1.0) as u32, bounds.h.round().max(1.0) as u32);
    let baked = match mode {
        CensorMode::Pixelate => average(source, region, (w / 16).max(1), (h / 16).max(1))?,
        CensorMode::Blur => {
            let sigma = (w.min(h) as f64 * 0.03).max(10.0);
            // Half resolution looks the same under a blur this strong and is four times faster.
            let mut pixmap = average(source, region, w.div_ceil(2), h.div_ceil(2))?;
            blur(&mut pixmap, sigma / 2.0);
            pixmap
        }
        _ => erase(source, region, scale, w, h)?,
    };
    Some(demultiply(baked).into())
}

/// Resamples `region` of the source to `w`×`h`, averaging the pixels under each result pixel.
///
/// Places outside the source repeat its edge, so a censor hanging over the edge stays opaque.
fn average(source: PixmapRef<'_>, region: Rect, w: u32, h: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let data = source.data();
    let stride = source.width() as usize * 4;
    let span = |start: f64, size: f64, i: usize, count: u32, limit: u32| {
        let step = size / count as f64;
        let a = (start + i as f64 * step).round().clamp(0.0, limit as f64 - 1.0) as usize;
        let b = (start + (i + 1) as f64 * step).round().clamp(0.0, limit as f64) as usize;
        a..b.max(a + 1)
    };
    let columns: Vec<_> = (0..w as usize).map(|x| span(region.x, region.w, x, w, source.width())).collect();
    out.data_mut().par_chunks_exact_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let rows = span(region.y, region.h, y, h, source.height());
        for (p, columns) in row.chunks_exact_mut(4).zip(&columns) {
            let mut sum = [0u64; 4];
            for y in rows.clone() {
                for s in data[y * stride + columns.start * 4..y * stride + columns.end * 4].chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += s[c] as u64;
                    }
                }
            }
            let n = (rows.len() * columns.len()) as u64;
            for c in 0..4 {
                p[c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    });
    Some(out)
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
