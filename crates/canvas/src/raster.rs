//! A drawing surface over a tiny-skia pixmap, in canvas units.

use rayon::prelude::*;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint,
    PixmapRef, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::color::Color;
use crate::geom::{Pt, Rect, curve_segments, polyline_length};
use crate::model::LineStyle;

pub(crate) struct Surface {
    pub pixmap: Pixmap,
    /// Canvas units to device pixels.
    pub transform: Transform,
}

fn paint(color: Color) -> Paint<'static> {
    let mut p = Paint { anti_alias: true, ..Paint::default() };
    p.set_color_rgba8(color.r, color.g, color.b, color.a);
    p
}

/// The stroke of a pen: width, dash pattern and joins.
#[derive(Clone, Copy)]
pub(crate) struct Pen {
    pub color: Color,
    pub width: f64,
    pub flat: bool,
    pub miter: bool,
    /// On and off lengths, and the offset the pattern starts at.
    pub dash: Option<(f64, f64, f64)>,
}

impl Pen {
    pub fn new(color: Color, width: f64) -> Pen {
        Pen { color, width, flat: false, miter: false, dash: None }
    }

    fn stroke(self) -> Stroke {
        Stroke {
            width: self.width as f32,
            line_cap: if self.flat || self.dash.is_some() { LineCap::Butt } else { LineCap::Round },
            line_join: if self.miter { LineJoin::Miter } else { LineJoin::Round },
            miter_limit: 10.0,
            dash: self.dash.and_then(|(on, off, phase)| StrokeDash::new(vec![on as f32, off as f32], phase as f32)),
        }
    }
}

impl Surface {
    pub fn new(width: u32, height: u32, transform: Transform) -> Option<Surface> {
        Some(Surface { pixmap: Pixmap::new(width, height)?, transform })
    }

    /// Device pixels per canvas unit.
    pub fn scale(&self) -> f64 {
        (self.transform.sx.hypot(self.transform.ky)) as f64
    }

    pub fn with_transform(&mut self, inner: Transform, draw: impl FnOnce(&mut Surface)) {
        let outer = self.transform;
        self.transform = outer.pre_concat(inner);
        draw(self);
        self.transform = outer;
    }

    pub fn fill(&mut self, path: Option<Path>, color: Color) {
        if let Some(path) = path
            && color.a > 0
        {
            self.pixmap.fill_path(&path, &paint(color), FillRule::Winding, self.transform, None);
        }
    }

    pub fn fill_even_odd(&mut self, path: Option<Path>, color: Color) {
        if let Some(path) = path {
            self.pixmap.fill_path(&path, &paint(color), FillRule::EvenOdd, self.transform, None);
        }
    }

    pub fn stroke(&mut self, path: Option<Path>, pen: Pen) {
        if let Some(path) = path
            && pen.width > 0.0
            && pen.color.a > 0
        {
            self.pixmap.stroke_path(&path, &paint(pen.color), &pen.stroke(), self.transform, None);
        }
    }

    /// Strokes a polyline-based path in a line style, fitting the pattern to its length.
    ///
    /// `extra` widens the stroke for an outline without changing the pattern.
    pub fn stroke_styled(&mut self, path: Option<Path>, flat: &[Pt], pen: Pen, style: LineStyle, extra: f64) {
        let wide = Pen { width: pen.width + extra, ..pen };
        let w = pen.width;
        match style {
            LineStyle::Solid => self.stroke(path, wide),
            LineStyle::Dashed => {
                let length = polyline_length(flat);
                let cycle = length / (length / (w.max(0.0001) * 5.0)).round_ties_even().max(1.0);
                self.stroke(path, Pen { dash: Some((cycle * 0.6, cycle * 0.4, cycle * 0.3)), ..wide });
            }
            LineStyle::Dotted => {
                let length = polyline_length(flat);
                let count = (length / (w * 2.0).max(6.0)).round_ties_even().max(1.0) as usize;
                // Fitted lines start half a period in, matching WPF ApplyFitted.
                let dots = dots_along(flat, count, true, 0.5);
                self.discs(&dots, wide.width / 2.0, pen.color);
            }
        }
    }

    pub fn discs(&mut self, centers: &[Pt], radius: f64, color: Color) {
        let mut b = PathBuilder::new();
        for c in centers {
            b.push_circle(c.x as f32, c.y as f32, radius as f32);
        }
        self.fill(b.finish(), color);
    }

    /// Draws shapes as one layer, so overlapping translucent parts do not darken each other.
    pub fn group(&mut self, bounds: Rect, alpha: f64, draw: impl FnOnce(&mut Surface)) {
        if alpha >= 1.0 {
            return draw(self);
        }
        let Some((x, y, w, h)) = self.device_box(bounds) else { return };
        let transform = self.transform.post_translate(-x as f32, -y as f32);
        let Some(mut layer) = Surface::new(w, h, transform) else { return };
        draw(&mut layer);
        let paint = PixmapPaint { opacity: alpha as f32, ..PixmapPaint::default() };
        self.pixmap.draw_pixmap(x, y, layer.pixmap.as_ref(), &paint, Transform::identity(), None);
    }

    /// The device pixels covered by canvas `bounds`, clipped to the surface: x, y, width, height.
    pub fn device_box(&self, bounds: Rect) -> Option<(i32, i32, u32, u32)> {
        let mut points = bounds.corners().map(|p| tiny_skia::Point::from_xy(p.x as f32, p.y as f32));
        self.transform.map_points(&mut points);
        let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in points {
            (l, t, r, b) = (l.min(p.x), t.min(p.y), r.max(p.x), b.max(p.y));
        }
        let (l, t) = (l.floor().max(0.0) as i32 - 1, t.floor().max(0.0) as i32 - 1);
        let (l, t) = (l.max(0), t.max(0));
        let r = (r.ceil() as i32 + 1).min(self.pixmap.width() as i32);
        let b = (b.ceil() as i32 + 1).min(self.pixmap.height() as i32);
        (r > l && b > t).then(|| (l, t, (r - l) as u32, (b - t) as u32))
    }

    /// Fills `path` with the image stretched over `dst`.
    pub fn fill_image(&mut self, path: Option<Path>, image: PixmapRef<'_>, dst: Rect, smooth: bool, replace: bool) {
        let Some(path) = path else { return };
        let local = Transform::from_row(
            (dst.w / image.width() as f64) as f32,
            0.0,
            0.0,
            (dst.h / image.height() as f64) as f32,
            dst.x as f32,
            dst.y as f32,
        );
        let quality = if smooth { FilterQuality::Bilinear } else { FilterQuality::Nearest };
        let paint = Paint {
            shader: Pattern::new(image, SpreadMode::Pad, quality, 1.0, local),
            blend_mode: if replace { BlendMode::Source } else { BlendMode::SourceOver },
            anti_alias: true,
            force_hq_pipeline: false,
        };
        self.pixmap.fill_path(&path, &paint, FillRule::Winding, self.transform, None);
    }

    pub fn fill_shader(&mut self, path: Option<Path>, shader: Shader<'_>) {
        if let Some(path) = path {
            let paint = Paint { shader, anti_alias: true, ..Paint::default() };
            self.pixmap.fill_path(&path, &paint, FillRule::Winding, self.transform, None);
        }
    }

    pub fn stroke_shader(&mut self, path: Option<Path>, width: f64, shader: Shader<'_>) {
        if let Some(path) = path {
            let paint = Paint { shader, anti_alias: true, ..Paint::default() };
            let stroke = Stroke { width: width as f32, ..Stroke::default() };
            self.pixmap.stroke_path(&path, &paint, &stroke, self.transform, None);
        }
    }
}

pub(crate) fn polyline(points: &[Pt], close: bool) -> Option<Path> {
    let (first, rest) = points.split_first()?;
    let mut b = PathBuilder::new();
    b.move_to(first.x as f32, first.y as f32);
    for p in rest {
        b.line_to(p.x as f32, p.y as f32);
    }
    if close {
        b.close();
    }
    b.finish()
}

pub(crate) fn curve(points: &[Pt], control: Option<Pt>) -> Option<Path> {
    if points.len() == 2 && control.is_none() {
        return polyline(points, false);
    }
    let first = points.first()?;
    let mut b = PathBuilder::new();
    b.move_to(first.x as f32, first.y as f32);
    for s in curve_segments(points, control) {
        b.cubic_to(s.c1.x as f32, s.c1.y as f32, s.c2.x as f32, s.c2.y as f32, s.b.x as f32, s.b.y as f32);
    }
    b.finish()
}

fn skia_rect(r: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

pub(crate) fn ellipse(r: Rect) -> Option<Path> {
    PathBuilder::from_oval(skia_rect(r)?)
}

pub(crate) fn rounded_rect(r: Rect, radius: f64) -> Option<Path> {
    let rect = skia_rect(r)?;
    let c = radius.min(r.w / 2.0).min(r.h / 2.0) as f32;
    if c <= 0.0 {
        return Some(PathBuilder::from_rect(rect));
    }
    // Cubic approximation of a quarter circle.
    let k = c * 0.447_715_24;
    let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let mut p = PathBuilder::new();
    p.move_to(l + c, t);
    p.line_to(r - c, t);
    p.cubic_to(r - k, t, r, t + k, r, t + c);
    p.line_to(r, b - c);
    p.cubic_to(r, b - k, r - k, b, r - c, b);
    p.line_to(l + c, b);
    p.cubic_to(l + k, b, l, b - k, l, b - c);
    p.line_to(l, t + c);
    p.cubic_to(l, t + k, l + k, t, l + c, t);
    p.close();
    p.finish()
}

/// Equally spaced points along the path. Fitted dashes have a half-step offset,
/// while freehand strokes keep the two endpoints and rectangles share corners.
pub(crate) fn dots_along(points: &[Pt], count: usize, omit_end: bool, offset: f64) -> Vec<Pt> {
    let total = polyline_length(points);
    if total <= 0.0 {
        return points.first().copied().into_iter().collect();
    }
    let step = total / count as f64;
    let (mut segment, mut passed) = (0, 0.0);
    let mut out = Vec::with_capacity(count + 1);
    for i in 0..count + usize::from(!omit_end) {
        let distance = (i as f64 + offset) * step;
        loop {
            let length = (points[segment + 1] - points[segment]).len();
            if passed + length >= distance || segment + 2 == points.len() {
                let f = if length > 0.0 { ((distance - passed) / length).min(1.0) } else { 0.0 };
                out.push(points[segment].lerp(points[segment + 1], f));
                break;
            }
            passed += length;
            segment += 1;
        }
    }
    out
}

/// Three box passes approximating a Gaussian, extending the edge pixels outward.
pub(crate) fn blur(pixmap: &mut Pixmap, sigma: f64) {
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let mut small = (4.0 * sigma * sigma + 1.0).sqrt().floor() as i64;
    small -= i64::from(small % 2 == 0);
    let s = small as f64;
    let small_passes =
        ((12.0 * sigma * sigma - 3.0 * s * s - 12.0 * s - 9.0) / (-4.0 * s - 4.0)).round_ties_even() as i64;
    // Lines run along rows, so the vertical pass works on a transposed copy.
    let mut data = pixmap.data().to_vec();
    let mut turned = vec![0u8; data.len()];
    for pass in 0..3 {
        let radius = ((if pass < small_passes { small } else { small + 2 }) - 1) / 2;
        if radius < 1 {
            continue;
        }
        box_rows(&data, &mut turned, w, h, radius as usize);
        box_rows(&turned, &mut data, h, w, radius as usize);
    }
    pixmap.data_mut().copy_from_slice(&data);
}

/// Blurs each row of `src` and writes it as a column of `dst`.
fn box_rows(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let diameter = (radius * 2 + 1) as u32;
    let mut rows = vec![0u8; src.len()];
    rows.par_chunks_exact_mut(w * 4).zip(src.par_chunks_exact(w * 4)).for_each(|(out, row)| {
        for c in 0..4 {
            let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize * 4 + c] as u32;
            let mut sum = at(0) * (radius as u32 + 1) + (1..=radius as isize).map(at).sum::<u32>();
            for x in 0..w {
                out[x * 4 + c] = ((sum + diameter / 2) / diameter) as u8;
                sum = sum + at((x + radius + 1) as isize) - at(x as isize - radius as isize);
            }
        }
    });
    dst.par_chunks_exact_mut(h * 4).enumerate().for_each(|(x, column)| {
        for (y, p) in column.chunks_exact_mut(4).enumerate() {
            let i = (y * w + x) * 4;
            p.copy_from_slice(&rows[i..i + 4]);
        }
    });
}
