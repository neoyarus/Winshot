//! Draws annotations. The screen and the exported image go through the same code.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, PathBuilder, Pattern, Pixmap, PixmapPaint, Point,
    SpreadMode, Transform,
};

use crate::color::Color;
use crate::geom::{Pt, Rect, flatten_curve, polyline_length, pt, sample_path};
use crate::model::*;
use crate::raster::{Pen, Surface, blur, curve, dots_along, ellipse, polyline, rounded_rect};
use crate::text;

pub(crate) struct Scene<'a> {
    /// The image under the annotations, added pictures included. Loupes magnify it.
    pub under: &'a Picture,
    /// Image pixels per canvas unit.
    pub scale: f64,
}

/// Draws a whole document: added pictures, censors, the spotlight dim, then everything else.
pub(crate) fn draw_all<'a>(
    surface: &mut Surface,
    scene: &Scene<'_>,
    annotations: impl Iterator<Item = &'a Annotation> + Clone,
    dim_bounds: Rect,
    dimming: impl Iterator<Item = &'a Annotation>,
) {
    let layer = |a: &Annotation| if a.is_image_layer { 0 } else { 1 + u8::from(!a.tool.is_censor()) };
    for a in annotations.clone().filter(|a| layer(a) == 0) {
        draw(surface, scene, a);
    }
    for a in annotations.clone().filter(|a| layer(a) == 1) {
        draw(surface, scene, a);
    }
    draw_dim(surface, dimming, dim_bounds);
    for a in annotations.filter(|a| layer(a) == 2) {
        draw(surface, scene, a);
    }
}

pub(crate) fn draw(surface: &mut Surface, scene: &Scene<'_>, a: &Annotation) {
    if a.supports_rotation() && a.rotation != 0.0 {
        let c = a.bounds().center();
        let turn = Transform::from_rotate_at(a.rotation.to_degrees() as f32, c.x as f32, c.y as f32);
        surface.with_transform(turn, |s| draw_upright(s, scene, a));
    } else {
        draw_upright(surface, scene, a);
    }
}

fn draw_upright(s: &mut Surface, scene: &Scene<'_>, a: &Annotation) {
    match a.tool {
        Tool::Pencil => freeform(s, a, a.color.alpha(), a.stroke_width),
        Tool::Marker => freeform(s, a, 0.35, a.stroke_width * 6.0),
        Tool::Line => line(s, a),
        Tool::Arrow => arrow(s, a),
        Tool::Rectangle | Tool::FilledRectangle | Tool::Ellipse => shape(s, a),
        Tool::Text => text_box(s, a),
        Tool::Number => number(s, a),
        Tool::Stamp => {
            if let Some(stamp) = &a.stamp {
                picture(s, stamp, a.bounds());
            }
        }
        Tool::Pixelate | Tool::Blur => censor(s, a),
        Tool::Loupe => loupe(s, scene, a),
        Tool::Measure => measure(s, a, scene.scale),
        Tool::Highlight => {
            let r = a.bounds();
            if r.w > 1.0 && r.h > 1.0 {
                preview_border(s, r, 0.6, a.line_style == LineStyle::Dashed);
            }
        }
        Tool::TranslateOverlay => translation(s, a),
        Tool::Select | Tool::Crop | Tool::ColorSampler => {}
    }
}

fn picture(s: &mut Surface, picture: &Picture, dst: Rect) {
    if !dst.has_area() {
        return;
    }
    let shrink = (dst.w / picture.width() as f64).max(dst.h / picture.height() as f64) * s.scale();
    if let Some(pixels) = picture.pixels_for(shrink as f32) {
        s.fill_image(rounded_rect(dst, 0.0), pixels, dst, true, false);
    }
}

fn freeform(s: &mut Surface, a: &Annotation, alpha: f64, width: f64) {
    let points = a.points.as_deref().unwrap_or_default();
    let ink = a.color.with_alpha(1.0);
    if points.is_empty() || width <= 0.0 {
        return;
    }
    s.group(a.visual_bounds(), alpha, |s| {
        if points.len() == 1 {
            return s.discs(points, width / 2.0, ink);
        }
        match &a.pressures {
            Some(pressures) if pressures.len() == points.len() && a.line_style == LineStyle::Solid => {
                let radius = |i: usize| (width * (0.2 + 0.8 * pressures[i].clamp(0.0, 1.0).powf(0.6))).max(0.5) / 2.0;
                let mut b = PathBuilder::new();
                b.push_circle(points[0].x as f32, points[0].y as f32, radius(0) as f32);
                s.fill(b.finish(), ink);
                for (i, w) in points.windows(2).enumerate() {
                    let (r0, r1) = (radius(i), radius(i + 1));
                    s.discs(&w[1..], r1, ink);
                    if (w[1] - w[0]).len() > 0.1 {
                        let n = (w[1] - w[0]).normal().unit();
                        s.fill(polyline(&[w[0] + n * r0, w[1] + n * r1, w[1] - n * r1, w[0] - n * r0], true), ink);
                    }
                }
            }
            _ if a.line_style == LineStyle::Dotted => {
                let count = (polyline_length(points) / (width * 2.0).max(6.0)).round().max(1.0) as usize;
                s.discs(&dots_along(points, count, false, 0.0), width / 2.0, ink);
            }
            _ => {
                let mut pen = Pen::new(ink, width);
                if a.line_style == LineStyle::Dashed {
                    pen.dash = Some((width * 3.0, width * 2.0, 0.0));
                }
                s.stroke(polyline(points, false), pen);
            }
        }
    });
}

/// Extra stroke width that leaves a 3 unit outline on each side.
const OUTLINE: f64 = 6.0;

fn line(s: &mut Surface, a: &Annotation) {
    let points = a.waypoints();
    let flat = flatten_curve(&points, a.bend());
    let mut draw = |color, extra| {
        let pen = Pen::new(color, a.stroke_width);
        s.stroke_styled(curve(&points, a.bend()), &flat, pen, a.line_style, extra);
    };
    if let Some(outline) = a.outline_color {
        draw(outline, OUTLINE);
    }
    draw(a.color, 0.0);
}

fn arrow(s: &mut Surface, a: &Annotation) {
    let mut points = a.waypoints();
    if a.arrow_reversed {
        points.reverse();
    }
    let ink = a.color.with_alpha(1.0);
    let (bounds, alpha) = (a.visual_bounds(), a.color.alpha());
    match a.arrow_style {
        ArrowStyle::Thick => {
            let shape = thick_arrow(&points, a);
            if let (Some(shape), Some(outline)) = (&shape, a.outline_color) {
                s.stroke(Some(shape.clone()), Pen::new(outline, OUTLINE));
            }
            s.fill(shape, a.color);
        }
        ArrowStyle::Sketchy => {
            if let Some(outline) = a.outline_color {
                sketchy_arrow(s, &points, a, outline, OUTLINE);
            }
            s.group(bounds, alpha, |s| sketchy_arrow(s, &points, a, ink, 0.0));
        }
        _ => {
            if let Some(outline) = a.outline_color {
                plain_arrow(s, &points, a, outline, OUTLINE);
            }
            s.group(bounds, alpha, |s| plain_arrow(s, &points, a, ink, 0.0));
        }
    }
}

/// Single, double, open and tail arrows. `extra` widens everything for the outline.
fn plain_arrow(s: &mut Surface, points: &[Pt], a: &Annotation, color: Color, extra: f64) {
    let mut points = points.to_vec();
    let last = points.len() - 1;
    let (first, tip, bend) = (points[0], points[last], a.bend());
    let width = a.stroke_width;
    let length = (width * 5.0).max(14.0).min(((tip - first).len() * 0.45).max(4.0));
    let head = |tip: Pt, previous: Pt| {
        let d = tip - previous;
        let d = if d.len_sq() > 0.0 { d / d.len() } else { pt(1.0, 0.0) };
        let base = tip - d * (length * 30f64.to_radians().cos());
        let side = d.normal() * (length * 0.5);
        [tip, base + side, base - side, base]
    };
    let end = head(tip, if last > 1 { points[last - 1] } else { bend.unwrap_or(first) });
    let start = head(first, if last > 1 { points[1] } else { bend.unwrap_or(tip) });
    let double = a.arrow_style == ArrowStyle::Double;
    let open = a.arrow_style == ArrowStyle::Open;
    if double {
        points[0] = start[3];
    }
    points[last] = end[3];

    let flat = flatten_curve(&points, bend);
    s.stroke_styled(curve(&points, bend), &flat, Pen::new(color, width), a.line_style, extra);
    let solid_head = |s: &mut Surface, h: [Pt; 4]| {
        let path = polyline(&h[..3], true);
        s.stroke(path.clone(), Pen::new(color, extra));
        s.fill(path, color);
    };
    if open {
        s.stroke(polyline(&[end[1], tip, end[2]], false), Pen::new(color, width + extra));
    } else {
        solid_head(s, end);
    }
    if double {
        solid_head(s, start);
    }
    if a.arrow_style == ArrowStyle::Tail {
        s.discs(&[first], (width * 2.0).max(4.0) + extra / 2.0, color);
    }
}

fn thick_arrow(points: &[Pt], a: &Annotation) -> Option<tiny_skia::Path> {
    let mut points = points.to_vec();
    let last = points.len() - 1;
    let bend = a.bend();
    let total =
        if last > 1 { polyline_length(&flatten_curve(&points, None)) } else { (points[last] - points[0]).len() };
    if total <= 1.0 {
        return None;
    }
    let tip = points[last];
    let direction = (tip - if last > 1 { points[last - 1] } else { bend.unwrap_or(points[0]) }).unit();
    let raw = (a.stroke_width * 1.5).max(4.0);
    let scale = (total / (raw * 6.0)).min(1.0);
    let tail = (a.stroke_width * 0.5).max(2.0) * scale;
    let shaft = raw * scale;
    let head = shaft * 2.0;
    let length = (total * 0.35).min(head * 1.8);
    let rounding = (length * 0.22).min(head * 0.3);
    let base = tip - direction * length;
    points[last] = base;

    let steps = if last > 1 { (points.len() * 32).max(64) } else { 64 };
    let (mut left, mut right) = (Vec::with_capacity(steps + 1), Vec::with_capacity(steps + 1));
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let (center, tangent) = sample_path(&points, bend, t);
        let offset = tangent.normal().unit() * (tail + (shaft - tail) * t);
        left.push(center + offset);
        right.push(center - offset);
    }
    let wing = direction.normal() * head;
    let corners = [left[steps], base + wing, tip, base - wing, right[steps]];
    let along = |a: Pt, b: Pt| a.lerp(b, (rounding / (b - a).len().max(0.001)).min(0.45));

    let mut b = PathBuilder::new();
    b.move_to(left[0].x as f32, left[0].y as f32);
    for p in &left[1..] {
        b.line_to(p.x as f32, p.y as f32);
    }
    for w in corners.windows(3) {
        let (from, corner, to) = (along(w[1], w[0]), w[1], along(w[1], w[2]));
        b.line_to(from.x as f32, from.y as f32);
        let c = (corner.x as f32, corner.y as f32);
        b.cubic_to(c.0, c.1, c.0, c.1, to.x as f32, to.y as f32);
    }
    for p in right.iter().rev() {
        b.line_to(p.x as f32, p.y as f32);
    }
    b.close();
    b.finish()
}

fn sketchy_arrow(s: &mut Surface, points: &[Pt], a: &Annotation, color: Color, extra: f64) {
    let bend = a.bend();
    let total = polyline_length(&flatten_curve(points, bend));
    if total <= 4.0 {
        return;
    }
    // The C# app draws the same arrow from the same seed, so the random numbers are taken in its order.
    let mut seed = a.random_seed;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    macro_rules! between {
        ($a:expr, $b:expr) => {
            $a + next() as f64 / u32::MAX as f64 * ($b - $a)
        };
    }
    use std::f64::consts::{PI, TAU};
    let (phase_a, phase_b, pressure) = (between!(0.0, TAU), between!(0.0, TAU), between!(0.0, TAU));
    let amplitude = (a.stroke_width * 0.18).clamp(0.45, 1.8);
    let width = a.stroke_width.max(1.2);
    let head = (width * 4.3).max(13.0).min(total * 0.27);
    let gap = (width * 0.28).max(1.5).min((total * 0.025).max(2.0));
    let shaft = (total - head - gap).max(0.0);
    let steps = ((total / 6.0) as usize).clamp(12, 140);
    let samples: Vec<Pt> = (0..=steps)
        .map(|i| {
            let progress = shaft * i as f64 / (steps as f64 * total);
            let (p, tangent) = sample_path(points, bend, progress);
            let wobble = (progress * 8.5 + phase_a).sin() + (progress * 19.0 + phase_b).sin() * 0.24;
            p + tangent.normal().unit() * (wobble * amplitude * (progress * PI).sin().max(0.0).powf(0.85))
        })
        .collect();
    if shaft > 2.0 {
        for (i, w) in samples.windows(2).enumerate() {
            let progress = (i + 1) as f64 / steps as f64;
            let taper = (0.92 + 0.08 * (progress * PI).sin()) * (0.91 + 0.16 * (progress * 2.15 * PI + pressure).sin());
            s.stroke(polyline(w, false), Pen::new(color, width * taper + extra));
        }
    }

    let direction = sample_path(points, bend, 1.0).1.unit();
    let normal = direction.normal();
    let nose = points[points.len() - 1]
        + direction * between!(head * 0.04, head * 0.14)
        + normal * between!(-head * 0.05, head * 0.05);
    let spread = (width * 2.6).max(8.0);
    let (left_length, right_length) = (head * between!(0.92, 1.18), head * between!(0.78, 1.08));
    let (left_spread, right_spread) = (spread * between!(0.95, 1.25), spread * between!(0.85, 1.15));
    let left =
        nose - direction * left_length + normal * left_spread + direction * (between!(-0.18, 0.18) * left_spread);
    let right =
        nose - direction * right_length - normal * right_spread + direction * (between!(-0.18, 0.18) * right_spread);
    let left_bow = between!(0.10, 0.22) * left_length * if next() & 1 == 0 { 1.0 } else { -1.0 };
    let right_bow = between!(0.10, 0.22) * right_length * if next() & 1 == 0 { 1.0 } else { -1.0 };
    let (left_at, right_at) = (between!(0.40, 0.62), between!(0.40, 0.62));
    let left_nudge = between!(-0.08, 0.08) * left_length;
    let right_nudge = between!(-0.08, 0.08) * right_length;
    let pen = Pen::new(color, width + extra);
    let bow = |to: Pt, at: f64, side: Pt| curve(&[nose, to], Some(nose.lerp(to, at) + side));
    s.stroke(bow(left, left_at, normal * left_bow + direction * left_nudge), pen);
    s.stroke(bow(right, right_at, normal * right_bow + direction * right_nudge), pen);
}

fn shape(s: &mut Surface, a: &Annotation) {
    let r = a.bounds();
    if !r.has_area() {
        return;
    }
    let fill = if a.tool == Tool::FilledRectangle { RectFill::Fill } else { a.fill };
    // An outline follows a solid edge only.
    let style = if a.outline_color.is_some() { LineStyle::Solid } else { a.line_style };
    let (rx, ry) = (r.w / 2.0, r.h / 2.0);
    let corner = if a.corner_radius > 0.0 {
        a.corner_radius
    } else if a.is_rounded {
        rx.min(ry) * 0.4
    } else {
        0.0
    }
    .min(rx.min(ry));
    let oval = a.tool == Tool::Ellipse;
    if !oval && corner < 1.0 && fill == RectFill::Stroke && style != LineStyle::Solid {
        return patterned_rect(s, a, r, style);
    }
    let path = if oval { ellipse(r) } else { rounded_rect(r, corner) };
    let miter = !oval && corner <= 0.0;
    if fill == RectFill::StrokeAndFill {
        s.fill(path.clone(), a.color.with_alpha(a.color.alpha() * 0.5));
    }
    if let Some(outline) = a.outline_color {
        s.stroke(path.clone(), Pen { miter, ..Pen::new(outline, a.stroke_width + OUTLINE) });
    }
    if fill == RectFill::Fill {
        s.fill(path, a.color);
    } else {
        let flat = if style == LineStyle::Solid { Vec::new() } else { shape_outline(r, corner, oval) };
        s.stroke_styled(path, &flat, Pen { miter, ..Pen::new(a.color, a.stroke_width) }, style, 0.0);
    }
}

/// The outline as a closed polyline, for spacing dashes and dots along it.
fn shape_outline(r: Rect, corner: f64, oval: bool) -> Vec<Pt> {
    let c = r.center();
    let arc = |center: Pt, rx: f64, ry: f64, from: f64, to: f64, n: usize| {
        (0..=n).map(move |i| {
            let t = (from + (to - from) * i as f64 / n as f64).to_radians();
            center + pt(t.cos() * rx, t.sin() * ry)
        })
    };
    if oval {
        return arc(c, r.w / 2.0, r.h / 2.0, 0.0, 360.0, 180).collect();
    }
    let (ix, iy) = (r.w / 2.0 - corner, r.h / 2.0 - corner);
    let mut points: Vec<Pt> = [(1.0, -1.0, -90.0), (1.0, 1.0, 0.0), (-1.0, 1.0, 90.0), (-1.0, -1.0, 180.0)]
        .into_iter()
        .flat_map(|(x, y, from)| arc(c + pt(ix * x, iy * y), corner, corner, from, from + 90.0, 16))
        .collect();
    points.push(points[0]);
    points
}

/// Dashes and dots laid out per side, so every corner looks the same.
fn patterned_rect(s: &mut Surface, a: &Annotation, r: Rect, style: LineStyle) {
    let width = a.stroke_width;
    let corners = r.corners();
    for i in 0..4 {
        let (from, to) = (corners[i], corners[(i + 1) % 4]);
        let length = (to - from).len();
        if style == LineStyle::Dotted {
            let count = (length / (width * 2.0).max(6.0)).round().max(1.0) as usize;
            s.discs(&dots_along(&[from, to], count, true, 0.0), width / 2.0, a.color);
        } else if length > width {
            let inset = (to - from).unit() * (width / 2.0);
            let side = [from + inset, to - inset];
            s.stroke_styled(polyline(&side, false), &side, Pen::new(a.color, width), style, 0.0);
        }
    }
}

pub(crate) const TEXT_INSET: f64 = 4.0;

/// Width of the stroke around letters. Half of it is under the letters.
pub(crate) fn text_stroke_width(font_size: f64) -> f64 {
    (font_size * 0.09).max(1.0)
}

fn text_box(s: &mut Surface, a: &Annotation) {
    let Some(r) = a.text_rect.filter(|r| r.has_area()) else { return };
    if a.text_background.is_some() || a.text_outline.is_some() {
        let pill = rounded_rect(r.expand(TEXT_INSET), 4.0);
        if let Some(fill) = a.text_background {
            s.fill(pill.clone(), fill);
        }
        if let Some(outline) = a.text_outline {
            s.stroke(pill, Pen::new(outline, 2.0));
        }
    }
    // WPF preserves the saved glyphs, including fonts that may no longer
    // be installed. It regenerates stroked attributed text on load.
    if let Some(image) = &a.text_image
        && (a.text_stroke.is_none() || a.rich_text.is_none())
    {
        picture(s, image, r);
    } else if let Some(rich) = a.styled_text() {
        draw_letters(s, a, &rich, r.min(), r.w);
    }
}

fn draw_letters(s: &mut Surface, a: &Annotation, rich: &RichText, origin: Pt, width: f64) {
    let layout = text::Layout::new(rich, width - 2.0 * TEXT_INSET, a.font_size, a.color);
    let stroke = a.text_stroke.map(|c| (c, text_stroke_width(a.font_size)));
    layout.draw(s, origin + pt(TEXT_INSET, TEXT_INSET), stroke);
}

/// The WPF editor commits a 2× image alongside the editable text, so the
/// exact glyphs remain available when the project is opened on another PC.
pub(crate) fn text_snapshot(a: &Annotation) -> Option<Picture> {
    let r = a.text_rect.filter(|r| r.has_area())?;
    let rich = a.styled_text()?;
    let (w, h) = ((r.w * 2.0).round_ties_even() as u32, (r.h * 2.0).round_ties_even() as u32);
    if u64::from(w) * u64::from(h) > 128 * 1024 * 1024 {
        return None;
    }
    let mut s = Surface::new(w, h, Transform::from_scale(2., 2.))?;
    draw_letters(&mut s, a, &rich, Pt::default(), r.w);
    // If rendering failed, keep the editable fallback instead of a blank bitmap.
    if !s.pixmap.data().chunks_exact(4).any(|p| p[3] != 0) {
        return None;
    }
    Some(crate::picture::demultiply(s.pixmap).into())
}

fn number(s: &mut Surface, a: &Annotation) {
    let Some(n) = a.number else { return };
    let radius = a.number_radius();
    let (center, tip) = (a.start, a.end);
    let delta = tip - center;
    let cone = (delta.len() > radius + 3.0).then(|| {
        let side = delta.normal().unit() * (radius * 0.55);
        [center + side, tip, center - side]
    });
    if let Some(outline) = a.outline_color {
        s.discs(&[center], radius + 3.0, outline);
        if let Some([left, _, right]) = cone {
            // Only the part of the cone outside the disc's own outline.
            let reach = |inner: Pt| {
                let v = inner - tip;
                let (qa, qb) = (v.len_sq(), 2.0 * delta.dot(v));
                let disc = qb * qb - 4.0 * qa * (delta.len_sq() - (radius + 3.0).powi(2));
                let t = if disc >= 0.0 { (-qb - disc.sqrt()) / (2.0 * qa) } else { 1.0 };
                tip.lerp(inner, t.clamp(0.0, 1.0))
            };
            s.stroke(polyline(&[reach(left), tip, reach(right)], false), Pen::new(outline, OUTLINE));
        }
    }
    let ink = a.color.with_alpha(1.0);
    s.group(a.visual_bounds(), a.color.alpha(), |s| {
        s.discs(&[center], radius, ink);
        s.fill(cone.and_then(|c| polyline(&c, true)), ink);
    });
    let label = a.number_format.format(n);
    let layout = text::Layout::label(&label, radius * 1.1, a.color.contrast(0.6), 700, false);
    let (w, h) = layout.size();
    layout.draw(s, center - pt(w, h) / 2.0, None);
}

/// The ruler's text: a length, or a length with its two sides when it is not straight.
pub(crate) fn measure_label(a: &Annotation, scale: f64) -> String {
    let d = a.end - a.start;
    let (w, h, length) = (d.x.abs(), d.y.abs(), d.len());
    if let Some(c) = a.calibration.filter(|c| c.is_valid()) {
        return if w * scale < 3.0 {
            c.format(h)
        } else if h * scale < 3.0 {
            c.format(w)
        } else {
            format!("{} ({} × {})", c.format(length), c.format(w), c.format(h))
        };
    }
    let (unit, k) = if a.measure_in_points { ("pt", 1.0) } else { ("px", scale) };
    // Tolerates the last bit lost in scaling, so a 40 pixel line never reads as 39.
    let whole = |v: f64| (v * k + 1e-6) as i64;
    let (w, h) = (whole(w), whole(h));
    if w < 3 {
        format!("{h}{unit}")
    } else if h < 3 {
        format!("{w}{unit}")
    } else {
        format!("{}{unit} ({w} × {h})", whole(length))
    }
}

fn measure(s: &mut Surface, a: &Annotation, scale: f64) {
    let d = a.end - a.start;
    if d.len() <= 1.0 {
        return;
    }
    let normal = d.normal().unit();
    let pen = Pen::new(a.color, 1.5);
    s.stroke(polyline(&[a.start, a.end], false), pen);
    for end in [a.start, a.end] {
        s.stroke(polyline(&[end - normal * 6.0, end + normal * 6.0], false), pen);
    }
    let layout = text::Layout::label(&measure_label(a, scale), 11.0, Color::WHITE, 600, true);
    let (w, h) = layout.size();
    let origin = a.start.lerp(a.end, 0.5) + normal * 12.0 - pt(w, h) / 2.0;
    let plate = Rect::new(origin.x - 4.0, origin.y - 2.0, w + 8.0, h + 4.0);
    s.fill(rounded_rect(plate, 4.0), Color::BLACK.with_alpha(0.75));
    layout.draw(s, origin, None);
}

fn translation(s: &mut Surface, a: &Annotation) {
    let r = a.bounds();
    let Some(content) = a.text.as_deref().filter(|t| !t.is_empty() && r.w > 2.0 && r.h > 2.0) else { return };
    s.fill(rounded_rect(r, 3.0), a.color);
    let room = r.expand2(-3.0, -2.0);
    if !room.has_area() {
        return;
    }
    let ink = a.color.contrast(0.55);
    let mut size = a.font_size.max(8.0);
    loop {
        let layout = text::Layout::wrapped(content, room.w, size, ink, 500);
        if layout.size().1 <= room.h || size <= 8.0 {
            // The minimum font size can still wrap to several lines. WPF clips
            // those glyphs to the inset rectangle so they never cover a neighbor.
            let Some((x, y, w, h)) = s.device_box(room) else { return };
            let transform = s.transform.post_translate(-x as f32, -y as f32);
            let Some(mut layer) = Surface::new(w, h, transform) else { return };
            layout.draw(&mut layer, room.min(), None);
            let Some(mut mask) = tiny_skia::Mask::new(w, h) else { return };
            let Some(path) = rounded_rect(room, 0.0) else { return };
            mask.fill_path(&path, FillRule::Winding, true, transform);
            layer.pixmap.apply_mask(&mask);
            s.pixmap.draw_pixmap(x, y, layer.pixmap.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            return;
        }
        size = (size - 1.0).max(8.0);
    }
}

fn preview_border(s: &mut Surface, r: Rect, alpha: f64, dashed: bool) {
    let pen = Pen { flat: true, miter: true, ..Pen::new(Color::WHITE.with_alpha(alpha), 1.5) };
    s.stroke(rounded_rect(r, 0.0), Pen { dash: dashed.then_some((4.0, 4.0, 0.0)), ..pen });
}

fn censor(s: &mut Surface, a: &Annotation) {
    let r = a.bounds();
    if r.w <= 4.0 || r.h <= 4.0 {
        return;
    }
    let mode = a.effective_censor();
    if let Some(pixels) = a.baked.as_ref().and_then(Picture::pixels) {
        // Replaces what is there: blending would let it show through where the image is translucent.
        return s.fill_image(rounded_rect(r, 0.0), pixels, r, mode != CensorMode::Pixelate, mode != CensorMode::Solid);
    }
    let (fill, border) = match mode {
        CensorMode::Solid => return s.fill(rounded_rect(r, 0.0), a.color),
        CensorMode::Blur => (Color::WHITE.with_alpha(0.35), 0.7),
        CensorMode::Erase => (Color::rgb(128, 128, 128).with_alpha(0.2), 0.5),
        CensorMode::Pixelate => (Color::BLACK.with_alpha(0.3), 0.5),
    };
    s.fill(rounded_rect(r, 0.0), fill);
    preview_border(s, r, border, true);
}

pub(crate) const LOUPE_RING: f64 = 4.0;

fn loupe(s: &mut Surface, scene: &Scene<'_>, a: &Annotation) {
    let lens = a.loupe_lens();
    let radius = lens.w / 2.0;
    if radius <= 0.0 {
        return;
    }
    let center = lens.center();
    let ring = a.outline_color.unwrap_or(Color::RED);
    if let Some(source) = a.loupe_source.filter(|r| r.has_area()) {
        let (origin, source_radius) = (source.center(), source.w.min(source.h) / 2.0);
        let pen = if a.loupe_outline { Pen::new(ring, LOUPE_RING * 0.6) } else { Pen::new(Color::WHITE, 2.0) };
        let d = center - origin;
        if d.len() > source_radius + radius {
            let u = d.unit();
            s.stroke(polyline(&[origin + u * source_radius, center - u * radius], false), pen);
        }
        s.stroke(ellipse(Rect::around(origin, source_radius)), pen);
    }

    let shadows = loupe_shadows(lens.w.round().clamp(1.0, 512.0) as u32);
    if let Some((outer, inner)) = &*shadows {
        let around = lens.expand(28.0).offset(pt(0.0, 6.0));
        s.fill_image(rounded_rect(around, 0.0), outer.as_ref(), around, true, false);
        s.fill(ellipse(lens), Color::WHITE);
        magnified(s, scene, lens, a.loupe_sample());
        let width = LOUPE_RING.min(radius);
        let track = ellipse(lens.expand(-width / 2.0));
        if a.loupe_outline {
            s.stroke(track, Pen::new(ring, width));
        } else {
            let grey = tiny_skia::Color::from_rgba(0.7, 0.7, 0.7, 0.85);
            let white = tiny_skia::Color::from_rgba(1.0, 1.0, 1.0, 0.95);
            if let (Some(grey), Some(white)) = (grey, white)
                && let Some(gradient) = LinearGradient::new(
                    Point::from_xy(center.x as f32, lens.top() as f32),
                    Point::from_xy(center.x as f32, lens.bottom() as f32),
                    vec![GradientStop::new(0.0, white), GradientStop::new(1.0, grey)],
                    SpreadMode::Pad,
                    Transform::identity(),
                )
            {
                s.stroke_shader(track, width, gradient);
            }
        }
        let inside = lens.expand(12.0).offset(pt(0.0, 3.0));
        s.fill_image(ellipse(lens), inner.as_ref(), inside, true, false);
    }
}

fn magnified(s: &mut Surface, scene: &Scene<'_>, lens: Rect, sample: Rect) {
    let Some(pixels) = scene.under.pixels() else { return };
    let zoom = lens.w / sample.w;
    let k = (zoom / scene.scale) as f32;
    let place =
        Transform::from_row(k, 0.0, 0.0, k, (lens.x - sample.x * zoom) as f32, (lens.y - sample.y * zoom) as f32);
    // Only the image itself: past its edge the lens stays white.
    let image = Rect::new(0.0, 0.0, pixels.width() as f64, pixels.height() as f64).scaled(k as f64);
    let image = image.offset(lens.min() - sample.min() * zoom);
    let Some(mask_box) = s.device_box(lens) else { return };
    let (x, y, w, h) = mask_box;
    let transform = s.transform.post_translate(-x as f32, -y as f32);
    let shader = Pattern::new(pixels, SpreadMode::Pad, FilterQuality::Nearest, 1.0, place);
    if image.intersect(lens) == Some(lens) {
        return s.fill_shader(ellipse(lens), shader);
    }
    let Some(mut layer) = Surface::new(w, h, transform) else { return };
    layer.fill_shader(rounded_rect(image, 0.0), shader);
    let Some(mut mask) = tiny_skia::Mask::new(w, h) else { return };
    if let Some(path) = ellipse(lens) {
        mask.fill_path(&path, FillRule::Winding, true, transform);
    }
    layer.pixmap.apply_mask(&mask);
    s.pixmap.draw_pixmap(x, y, layer.pixmap.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

type Shadows = Option<(Pixmap, Pixmap)>;

/// The drop shadow around a lens and the shade inside its edge.
fn loupe_shadows(size: u32) -> Rc<Shadows> {
    thread_local!(static CACHE: RefCell<HashMap<u32, Rc<Shadows>>> = RefCell::default());
    CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 16 && !cache.contains_key(&size) {
            cache.clear();
        }
        cache.entry(size).or_insert_with(|| Rc::new(make_shadows(size))).clone()
    })
}

fn make_shadows(size: u32) -> Shadows {
    let d = size as f64;
    let shade = Color::BLACK.with_alpha(0.4);
    let mut outer = Surface::new(size + 56, size + 56, Transform::identity())?;
    outer.fill(ellipse(Rect::new(28.0, 28.0, d, d)), shade);
    blur(&mut outer.pixmap, 14.0);
    let mut inner = Surface::new(size + 24, size + 24, Transform::identity())?;
    let mut b = PathBuilder::new();
    b.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, d as f32 + 24.0, d as f32 + 24.0)?);
    b.push_oval(tiny_skia::Rect::from_xywh(12.0, 12.0, d as f32, d as f32)?);
    inner.fill_even_odd(b.finish(), shade);
    blur(&mut inner.pixmap, 6.0);
    Some((outer.pixmap, inner.pixmap))
}

/// Darkens `bounds` except inside the union of the spotlights.
fn draw_dim<'a>(s: &mut Surface, spotlights: impl Iterator<Item = &'a Annotation>, bounds: Rect) {
    let (mut holes, mut opacity): (Vec<Rect>, f64) = (Vec::new(), 0.0);
    for a in spotlights.filter(|a| a.tool == Tool::Highlight) {
        opacity = opacity.max(a.dim_opacity.min(1.0));
        holes.extend(a.bounds().intersect(bounds).filter(|r| r.w > 1.0 && r.h > 1.0));
    }
    if holes.is_empty() || opacity <= 0.0 {
        return;
    }
    let Some((x, y, w, h)) = s.device_box(bounds) else { return };
    let transform = s.transform.post_translate(-x as f32, -y as f32);
    let (Some(mut mask), Some(mut layer)) = (tiny_skia::Mask::new(w, h), Surface::new(w, h, transform)) else { return };
    let mut b = PathBuilder::new();
    for r in &holes {
        if let Some(r) = tiny_skia::Rect::from_xywh(r.x as f32, r.y as f32, r.w as f32, r.h as f32) {
            b.push_rect(r);
        }
    }
    if let Some(path) = b.finish() {
        mask.fill_path(&path, FillRule::Winding, true, transform);
    }
    mask.invert();
    layer.fill(rounded_rect(bounds, 0.0), Color::BLACK.with_alpha(opacity));
    layer.pixmap.apply_mask(&mask);
    s.pixmap.draw_pixmap(x, y, layer.pixmap.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}
