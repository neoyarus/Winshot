//! Images on screen. The GPU samples only four texels per pixel, so anything
//! shown smaller than its pixels is resampled on a worker first.
use crate::{operations::Task, platform::desktop::Region, style};
use egui::{Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureOptions};
use image::{
    RgbaImage,
    imageops::{self, FilterType},
};
use std::{
    borrow::Cow,
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a size must stay before it is worth resampling for.
const SETTLE: Duration = Duration::from_millis(120);

/// Resamples in premultiplied color, so that transparent pixels can't darken
/// the edges next to them.
pub fn resample(image: &RgbaImage, width: u32, height: u32) -> ColorImage {
    let size = [width as usize, height as usize];
    let opaque = image.pixels().all(|pixel| pixel[3] == 255);
    let source = if opaque {
        Cow::Borrowed(image)
    } else {
        let mut copy = image.clone();
        for pixel in copy.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        Cow::Owned(copy)
    };
    let result = if source.dimensions() == (width, height) {
        source
    } else {
        Cow::Owned(imageops::resize(
            source.as_ref(),
            width,
            height,
            FilterType::Triangle,
        ))
    };
    ColorImage::from_rgba_premultiplied(size, result.as_raw())
}

/// The largest size with the image's proportions inside the bounds.
pub fn fit((w, h): (u32, u32), (max_w, max_h): (u32, u32)) -> (u32, u32) {
    let scale =
        (f64::from(max_w) / f64::from(w.max(1))).min(f64::from(max_h) / f64::from(h.max(1)));
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (side(w), side(h))
}

/// The centered part of an image that fills the bounds.
pub fn cover((w, h): (u32, u32), (bound_w, bound_h): (u32, u32)) -> Region {
    let (cw, ch) = fit((bound_w, bound_h), (w, h));
    let (cw, ch) = (cw.min(w), ch.min(h));
    Region::new(((w - cw) / 2) as i32, ((h - ch) / 2) as i32, cw, ch)
}

/// An image for a card of the given pixels, filling it or fitted inside.
/// Without `enlarge`, a small image keeps its size.
pub fn card(image: &RgbaImage, bounds: (u32, u32), fill: bool, enlarge: bool) -> ColorImage {
    if fill {
        let area = cover(image.dimensions(), bounds);
        let part = imageops::crop_imm(image, area.x as u32, area.y as u32, area.w, area.h);
        if image.pixels().all(|p| p[3] == 255) {
            let reduced = imageops::resize(&*part, bounds.0, bounds.1, FilterType::Triangle);
            return ColorImage::from_rgba_premultiplied(
                [bounds.0 as usize, bounds.1 as usize],
                reduced.as_raw(),
            );
        }
        return resample(&part.to_image(), bounds.0, bounds.1);
    }
    let (mut w, mut h) = fit(image.dimensions(), bounds);
    if !enlarge {
        (w, h) = (w.min(image.width()), h.min(image.height()));
    }
    resample(image, w, h)
}

pub fn gray(image: &mut ColorImage) {
    for pixel in &mut image.pixels {
        let [r, g, b, a] = pixel.to_array().map(u32::from);
        let luma = ((r * 299 + g * 587 + b * 114) / 1000) as u8;
        *pixel = Color32::from_rgba_premultiplied(luma, luma, luma, a as u8);
    }
}

enum Source {
    Whole(TextureHandle),
    Tiles(style::Tiles),
}

type Size = (u32, u32);

/// A full-size image that can be shown at any size.
pub struct Picture {
    pub image: Arc<RgbaImage>,
    source: Option<Source>,
    reduced: Option<(Size, TextureHandle)>,
    work: Option<(Size, Task<ColorImage>)>,
    wanted: Size,
    since: Instant,
}

impl Picture {
    pub fn new(image: Arc<RgbaImage>) -> Self {
        Self {
            image,
            source: None,
            reduced: None,
            work: None,
            wanted: (0, 0),
            since: Instant::now(),
        }
    }

    pub fn paint(&mut self, ctx: &Context, painter: &Painter, rect: Rect) {
        let size = (rect.size() * ctx.pixels_per_point()).round();
        let size = (size.x.max(1.) as u32, size.y.max(1.) as u32);
        let limit = ctx.input(|i| i.max_texture_side) as u32;
        let (w, h) = self.image.dimensions();
        let first = self.wanted == (0, 0);
        if size != self.wanted {
            self.wanted = size;
            self.since = Instant::now();
        }
        if let Some((size, task)) = &self.work
            && let Some(result) = task.poll()
        {
            if let Ok(image) = result {
                let texture = ctx.load_texture("reduced image", image, TextureOptions::LINEAR);
                self.reduced = Some((*size, texture));
            }
            self.work = None;
        }
        let smaller = size.0 < w || size.1 < h;
        if smaller && size.0.max(size.1) <= limit {
            let ready = matches!(&self.reduced, Some((at, _)) if *at == size);
            if !ready && self.work.is_none() {
                if first || self.since.elapsed() >= SETTLE {
                    let image = self.image.clone();
                    let task = Task::start(move || Ok(resample(&image, size.0, size.1)));
                    self.work = Some((size, task));
                } else {
                    ctx.request_repaint_after(SETTLE);
                }
            }
            if self.work.is_some() {
                ctx.request_repaint_after(Duration::from_millis(15));
            }
            if let Some((at, texture)) = &self.reduced
                && *at == size
            {
                painter.image(texture.id(), rect, style::UV, Color32::WHITE);
                return;
            }
        }
        let source = self.source.get_or_insert_with(|| {
            if w.max(h) <= limit {
                Source::Whole(style::texture(ctx, "image", &self.image))
            } else {
                Source::Tiles(style::Tiles::new(ctx, &self.image))
            }
        });
        match source {
            Source::Whole(texture) => {
                painter.image(texture.id(), rect, style::UV, Color32::WHITE);
            }
            Source::Tiles(tiles) => tiles.paint(painter, rect),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn fits_and_covers() {
        assert_eq!(fit((2000, 1000), (240, 160)), (240, 120));
        assert_eq!(fit((10, 100_000), (240, 160)), (1, 160));
        let wide = cover((2000, 1000), (240, 160));
        assert_eq!(wide, Region::new(250, 0, 1500, 1000));
        let tall = cover((1000, 20_000), (240, 160));
        assert_eq!((tall.w, tall.h, tall.x), (1000, 667, 0));
        assert_eq!(cover((1, 1), (240, 160)), Region::new(0, 0, 1, 1));
    }

    #[test]
    fn cards_have_their_size() {
        let image = RgbaImage::from_pixel(300, 100, Rgba([10, 20, 30, 255]));
        assert_eq!(card(&image, (60, 40), true, true).size, [60, 40]);
        assert_eq!(card(&image, (60, 40), false, true).size, [60, 20]);
        assert_eq!(card(&image, (900, 900), false, false).size, [300, 100]);
        assert_eq!(card(&image, (900, 900), false, true).size, [900, 300]);
    }

    #[test]
    fn cover_resamples_the_same_pixels_as_a_copied_crop() {
        let mut image = RgbaImage::from_fn(83, 73, |x, y| {
            Rgba([(x * 27 + y) as u8, (y * 31) as u8, (x * y) as u8, 255])
        });
        let bounds = (24, 16);
        let area = cover(image.dimensions(), bounds);
        for alpha in [255, 127, 0] {
            image[(area.x as u32 + 14, area.y as u32 + 15)][3] = alpha;
            let part = area.crop(&image).unwrap();
            assert_eq!(
                card(&image, bounds, true, true),
                resample(&part, bounds.0, bounds.1)
            );
        }
    }

    #[test]
    fn transparent_neighbors_do_not_darken() {
        let mut image = RgbaImage::from_pixel(2, 1, Rgba([255; 4]));
        image[(0, 0)] = Rgba([0, 0, 0, 0]);
        let [r, _, _, a] = resample(&image, 1, 1).pixels[0].to_array();
        assert!(r == a && a > 100);
    }

    #[test]
    fn gray_keeps_alpha() {
        let mut image =
            ColorImage::filled([1, 1], Color32::from_rgba_premultiplied(100, 0, 0, 128));
        gray(&mut image);
        assert_eq!(image.pixels[0].to_array(), [29, 29, 29, 128]);
    }
}
