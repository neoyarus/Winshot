//! What is on screen: the image in tiles, and annotation layers drawn at the screen's own resolution.

use std::sync::Arc;

use egui::{ColorImage, Context, Painter, Pos2, TextureFilter, TextureHandle, TextureOptions, pos2, vec2};
use tiny_skia::{PixmapRef, Transform};

use crate::draw::{Scene, draw_all};
use crate::geom::{Pt, Rect, pt};
use crate::model::{Annotation, Picture, Tool};
use crate::raster::Surface;

impl crate::Canvas {
    /// A detached editor has its own texture namespace, interaction IDs and
    /// pointer state. Preserve the edits and undo stack across that change.
    pub fn reset_view(&mut self) {
        self.commit_text();
        self.gesture = crate::Gesture::None;
        self.input = Default::default();
        self.toolbar = Default::default();
        self.popovers = Default::default();
        self.view = View::default();
    }
}

/// How canvas units map to the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mapping {
    /// The image on screen, in egui points.
    pub rect: egui::Rect,
    /// egui points per canvas unit.
    pub zoom: f64,
}

impl Default for Mapping {
    fn default() -> Self {
        Mapping { rect: egui::Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)), zoom: 1.0 }
    }
}

impl Mapping {
    pub fn to_screen(self, p: Pt) -> Pos2 {
        pos2((self.rect.min.x as f64 + p.x * self.zoom) as f32, (self.rect.min.y as f64 + p.y * self.zoom) as f32)
    }
    pub fn to_canvas(self, p: Pos2) -> Pt {
        pt((p.x - self.rect.min.x) as f64 / self.zoom, (p.y - self.rect.min.y) as f64 / self.zoom)
    }
    pub fn rect_to_screen(self, r: Rect) -> egui::Rect {
        egui::Rect::from_min_max(self.to_screen(r.min()), self.to_screen(r.max()))
    }
    pub fn rect_to_canvas(self, r: egui::Rect) -> Rect {
        Rect::from_points(self.to_canvas(r.min), self.to_canvas(r.max))
    }
}

#[derive(Default)]
pub(crate) struct View {
    tiles: Vec<Tile>,
    shown: Option<(Picture, TextureOptions)>,
    committed: Layer,
    live: Layer,
}

struct Tile {
    /// In image pixels.
    area: egui::Rect,
    texture: TextureHandle,
    /// The corner pixel, sent again to change how the texture is sampled.
    corner: ColorImage,
}

/// What a layer shows. An unchanged request reuses the texture.
pub(crate) struct Request {
    pub annotations: Vec<Arc<Annotation>>,
    /// Spotlights that dim this layer. They may be drawn by another one.
    pub spotlights: Vec<Arc<Annotation>>,
    pub under: Picture,
    pub scale: f64,
}

impl Request {
    fn shows_the_same(&self, other: &Request) -> bool {
        // Unchanged annotations are usually the same allocation, which is quicker to see than equal points.
        let same = |a: &[Arc<Annotation>], b: &[Arc<Annotation>]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
        };
        // Only loupes look at the image.
        let magnifies = self.annotations.iter().any(|a| a.tool == Tool::Loupe);
        same(&self.annotations, &other.annotations)
            && same(&self.spotlights, &other.spotlights)
            && (!magnifies || self.under == other.under)
            && self.scale == other.scale
    }
}

#[derive(Default)]
struct Layer {
    drawn: Option<Drawn>,
    resized_at: f64,
}

struct Drawn {
    request: Request,
    /// Screen pixels per canvas unit.
    density: f64,
    /// Where the image starts within a screen pixel.
    fraction: (f64, f64),
    /// The covered pixels, counted from the image's first one.
    region: [i32; 4],
    texture: Option<TextureHandle>,
}

impl View {
    pub fn paint_base(&mut self, painter: &Painter, map: Mapping, base: &Picture) {
        let ctx = painter.ctx();
        let screen_pixels = map.rect.width() * ctx.pixels_per_point() / base.width().max(1) as f32;
        let linear = TextureFilter::Linear;
        let options = TextureOptions {
            // Enlarged pixels stay sharp squares.
            magnification: if map.zoom > 1.00001 { TextureFilter::Nearest } else { linear },
            minification: linear,
            mipmap_mode: (screen_pixels < 0.7).then_some(linear),
            ..TextureOptions::LINEAR
        };
        if self.shown.as_ref().is_none_or(|(shown, _)| shown != base) {
            self.load_tiles(ctx, base, options);
        } else if self.shown.as_ref().is_some_and(|(_, o)| *o != options) {
            for tile in &mut self.tiles {
                tile.texture.set_partial([0, 0], tile.corner.clone(), options);
            }
        }
        self.shown = Some((base.clone(), options));
        let scale = vec2(map.rect.width() / base.width() as f32, map.rect.height() / base.height() as f32);
        for tile in &self.tiles {
            let place = |p: Pos2| map.rect.min + p.to_vec2() * scale;
            let rect = egui::Rect::from_min_max(place(tile.area.min), place(tile.area.max));
            if painter.clip_rect().intersects(rect) {
                painter.image(tile.texture.id(), rect, UV, egui::Color32::WHITE);
            }
        }
    }

    fn load_tiles(&mut self, ctx: &Context, base: &Picture, options: TextureOptions) {
        self.tiles.clear();
        let Some(pixels) = base.pixels() else { return };
        let side = ctx.input(|i| i.max_texture_side).max(256) as u32;
        for y in (0..base.height()).step_by(side as usize) {
            for x in (0..base.width()).step_by(side as usize) {
                let (w, h) = (side.min(base.width() - x), side.min(base.height() - y));
                let image = cut(pixels, x, y, w, h);
                self.tiles.push(Tile {
                    area: egui::Rect::from_min_size(pos2(x as f32, y as f32), vec2(w as f32, h as f32)),
                    corner: ColorImage::new([1, 1], vec![image.pixels[0]]),
                    texture: ctx.load_texture("winshot-image", image, options),
                });
            }
        }
    }

    pub fn paint_committed(&mut self, painter: &Painter, map: Mapping, selected: egui::Rect, request: Request) {
        self.committed.paint(painter, map, selected, request, 1.0);
    }

    pub fn paint_live(
        &mut self,
        painter: &Painter,
        map: Mapping,
        selected: egui::Rect,
        request: Request,
        opacity: f32,
    ) {
        self.live.paint(painter, map, selected, request, opacity);
    }
}

const UV: egui::Rect = egui::Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

fn cut(pixels: PixmapRef<'_>, x: u32, y: u32, w: u32, h: u32) -> ColorImage {
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    let mut colors = Vec::with_capacity(w * h);
    for row in pixels.data().as_chunks::<4>().0.chunks_exact(pixels.width() as usize).skip(y).take(h) {
        colors.extend(row[x..x + w].iter().map(|&[r, g, b, a]| egui::Color32::from_rgba_premultiplied(r, g, b, a)));
    }
    ColorImage::new([w, h], colors)
}

impl Layer {
    fn paint(&mut self, painter: &Painter, map: Mapping, selected: egui::Rect, request: Request, opacity: f32) {
        if request.annotations.is_empty() && request.spotlights.is_empty() {
            self.drawn = None;
            return;
        }
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point() as f64;
        let density = map.zoom * ppp;
        let origin = (map.rect.min.x as f64 * ppp, map.rect.min.y as f64 * ppp);
        // Rounded, so float noise while panning does not count as a change.
        let fraction = |v: f64| (v.rem_euclid(1.0) * 64.0).round() / 64.0 % 1.0;
        let fraction = (fraction(origin.0), fraction(origin.1));
        let whole = (origin.0 - fraction.0, origin.1 - fraction.1);

        // Only what is on screen and has something on it.
        let everything = !request.spotlights.is_empty();
        let mut content = map.rect_to_canvas(selected);
        if !everything {
            let bounds = request.annotations.iter().map(|a| a.visual_bounds()).reduce(Rect::union).unwrap_or_default();
            content = content.intersect(bounds).unwrap_or_default();
        }
        let clip = painter.clip_rect();
        let to_region = |r: Rect| {
            let start = |v: f64, f: f64| (v * density + f).floor() as i32 - 1;
            let end = |v: f64, f: f64| (v * density + f).ceil() as i32 + 1;
            [start(r.x, fraction.0), start(r.y, fraction.1), end(r.right(), fraction.0), end(r.bottom(), fraction.1)]
        };
        let content = to_region(content);
        let visible = |margin: f64| {
            let side = |edge: f32, whole: f64, margin: f64| (edge as f64 * ppp - whole + margin).round() as i32;
            let view = [
                side(clip.min.x, whole.0, -margin),
                side(clip.min.y, whole.1, -margin),
                side(clip.max.x, whole.0, margin),
                side(clip.max.y, whole.1, margin),
            ];
            [content[0].max(view[0]), content[1].max(view[1]), content[2].min(view[2]), content[3].min(view[3])]
        };
        let needed = visible(0.0);
        if needed[2] <= needed[0] || needed[3] <= needed[1] {
            return;
        }

        let now = ctx.input(|i| i.time);
        if let Some(drawn) = &self.drawn
            && drawn.request.shows_the_same(&request)
        {
            let covers = drawn.region[0] <= needed[0]
                && drawn.region[1] <= needed[1]
                && drawn.region[2] >= needed[2]
                && drawn.region[3] >= needed[3];
            let resized = (drawn.density - density).abs() > 1e-9;
            if !resized && drawn.fraction == fraction && covers {
                return drawn.paint(painter, whole, 1.0, ppp, opacity);
            }
            // While zooming, stretch the old pixels and sharpen them once the size settles.
            if resized {
                if self.resized_at == 0.0 {
                    self.resized_at = now;
                }
                if now - self.resized_at < 0.12 {
                    ctx.request_repaint_after_secs(0.05);
                    return drawn.paint(painter, whole, density / drawn.density, ppp, opacity);
                }
            }
        }
        self.resized_at = 0.0;

        let side = ctx.input(|i| i.max_texture_side) as i32;
        let mut region = visible(256.0);
        if region[2] - region[0] > side || region[3] - region[1] > side {
            region = needed;
        }
        let (w, h) = ((region[2] - region[0]).min(side), (region[3] - region[1]).min(side));
        let transform = Transform::from_row(
            density as f32,
            0.0,
            0.0,
            density as f32,
            (fraction.0 - region[0] as f64) as f32,
            (fraction.1 - region[1] as f64) as f32,
        );
        let Some(mut surface) = Surface::new(w as u32, h as u32, transform) else { return };
        let scene = Scene { under: &request.under, scale: request.scale };
        let bounds = map.rect_to_canvas(map.rect);
        let list = request.annotations.iter().map(|a| &**a);
        draw_all(&mut surface, &scene, list, bounds, request.spotlights.iter().map(|a| &**a));
        let image = ColorImage::from_rgba_premultiplied([w as usize, h as usize], surface.pixmap.data());
        let mut texture = self.drawn.take().and_then(|d| d.texture);
        match &mut texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => texture = Some(ctx.load_texture("winshot-annotations", image, TextureOptions::LINEAR)),
        }
        let drawn = Drawn { request, density, fraction, region, texture };
        drawn.paint(painter, whole, 1.0, ppp, opacity);
        self.drawn = Some(drawn);
    }
}

impl Drawn {
    fn paint(&self, painter: &Painter, whole: (f64, f64), stretch: f64, ppp: f64, opacity: f32) {
        let Some(texture) = &self.texture else { return };
        let place = |x: i32, y: i32| {
            pos2(((whole.0 + x as f64 * stretch) / ppp) as f32, ((whole.1 + y as f64 * stretch) / ppp) as f32)
        };
        let [l, t, r, b] = self.region;
        let tint = egui::Color32::WHITE.gamma_multiply(opacity);
        painter.image(texture.id(), egui::Rect::from_min_max(place(l, t), place(r, b)), UV, tint);
    }
}

/// The spotlights among `annotations`.
pub(crate) fn spotlights<'a>(annotations: impl Iterator<Item = &'a Arc<Annotation>>) -> Vec<Arc<Annotation>> {
    annotations.filter(|a| a.tool == Tool::Highlight).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_copies_premultiplied_pixels_from_each_source_row() {
        let raw: Vec<_> = (0..35).flat_map(|i| [i, 2 * i, 3 * i, 100]).collect();
        let source = PixmapRef::from_bytes(&raw, 7, 5).unwrap();
        let expected = [&raw[40..52], &raw[68..80]].concat();
        assert_eq!(cut(source, 3, 1, 3, 2), ColorImage::from_rgba_premultiplied([3, 2], &expected));
    }
}
