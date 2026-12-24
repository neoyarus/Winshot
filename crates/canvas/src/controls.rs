//! Handles and buttons around selected annotations, in screen points.

use egui::{Color32, FontId, Painter, Pos2, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::geom::{Pt, Rect, pt};
use crate::icons::paint_icon;
use crate::model::{Annotation, Tool};
use crate::settings::Theme;
use crate::view::Mapping;

/// A side or corner of a box: -1, 0 or 1 per axis.
pub(crate) type Side = (i8, i8);

pub(crate) const SIDES: [Side; 8] = [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, -1), (0, 1), (-1, 0), (1, 0)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Control {
    Delete,
    EditText,
    LoupeSourceSize,
    LoupeSource,
    Waypoint(usize),
    Bend,
    Resize(Side),
    Rotate,
}

impl Control {
    pub fn cursor(self, rotation: f64) -> egui::CursorIcon {
        use egui::CursorIcon::*;
        match self {
            Control::Delete | Control::EditText => PointingHand,
            Control::Rotate => Grab,
            Control::Resize((x, y)) => {
                // The arrow that matches the handle's direction after rotation.
                let angle = (y as f64).atan2(x as f64) + rotation;
                [ResizeHorizontal, ResizeNwSe, ResizeVertical, ResizeNeSw]
                    [(angle / std::f64::consts::FRAC_PI_4).round().rem_euclid(4.0) as usize]
            }
            _ => Move,
        }
    }
}

struct Handle {
    control: Control,
    at: Pos2,
    /// How far from the center a press still counts.
    reach: f32,
}

fn has_box(a: &Annotation) -> bool {
    !a.tool.has_waypoints()
}

/// The frame around an annotation, before rotation.
fn frame(a: &Annotation, map: Mapping) -> egui::Rect {
    map.rect_to_screen(a.bounds()).expand(4.0)
}

fn on_side(r: egui::Rect, side: Side) -> Pos2 {
    r.center() + vec2(side.0 as f32 * r.width() / 2.0, side.1 as f32 * r.height() / 2.0)
}

fn turned(a: &Annotation, p: Pos2, r: egui::Rect) -> Pos2 {
    if a.supports_rotation() && a.rotation != 0.0 {
        r.center() + egui::emath::Rot2::from_angle(a.rotation as f32) * (p - r.center())
    } else {
        p
    }
}

/// The space the frame takes up on screen, rotation included.
fn outer(a: &Annotation, map: Mapping) -> egui::Rect {
    let r = frame(a, map);
    let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|s| turned(a, on_side(r, s), r));
    egui::Rect::from_points(&corners)
}

fn bend_point(a: &Annotation) -> Pt {
    a.control.unwrap_or(a.start.lerp(a.end, 0.5))
}

/// Where waypoint `i` is shown. An unused number pointer waits beside its disc.
fn waypoint(a: &Annotation, points: &[Pt], i: usize) -> Pt {
    if a.tool == Tool::Number && i == 1 && (a.end - a.start).len() <= 4.0 {
        return a.start + pt(1.0, 1.0) * (std::f64::consts::FRAC_1_SQRT_2 * (16.0 + a.stroke_width * 3.0));
    }
    points[i]
}

/// The controls of a single selected annotation, the ones on top first.
fn handles(a: &Annotation, map: Mapping) -> Vec<Handle> {
    let mut out = Vec::new();
    let r = frame(a, map);
    let mut add = |control, at, reach| out.push(Handle { control, at, reach });
    if a.tool == Tool::Text {
        let outer = outer(a, map);
        add(Control::EditText, pos2(outer.right() + 17.0, outer.top() + 37.0), 11.0);
    }
    if let Some(source) = a.loupe_source.filter(|_| a.tool == Tool::Loupe) {
        let lens = map.to_screen(a.loupe_lens().center());
        let center = map.to_screen(source.center());
        let radius = (source.w.min(source.h) / 2.0 * map.zoom) as f32;
        let d = lens - center;
        let d = if d.length() > 1e-3 { d.normalized() } else { Vec2::X };
        add(Control::LoupeSourceSize, center + d * radius, 8.0);
        add(Control::LoupeSource, center, radius);
    }
    if !has_box(a) {
        let points = a.waypoints();
        for i in 0..points.len() {
            add(Control::Waypoint(i), map.to_screen(waypoint(a, &points, i)), 7.0);
        }
        if matches!(a.tool, Tool::Line | Tool::Arrow) && points.len() == 2 {
            add(Control::Bend, map.to_screen(bend_point(a)), 6.0);
        }
        return out;
    }
    if a.supports_rotation() {
        add(Control::Rotate, turned(a, pos2(r.center().x, r.top() - 20.0), r), 11.0);
    }
    if !matches!(a.tool, Tool::Pencil | Tool::Marker) {
        for side in SIDES {
            add(Control::Resize(side), turned(a, on_side(r, side), r), 7.0);
        }
    }
    out
}

/// The button that deletes the selection.
fn delete_button(selected: &[&Annotation], map: Mapping, label_width: f32) -> egui::Rect {
    let union = selected.iter().map(|a| outer(a, map)).reduce(egui::Rect::union).unwrap_or(egui::Rect::NOTHING);
    if selected.len() == 1 {
        return egui::Rect::from_min_size(pos2(union.right() + 6.0, union.top()), vec2(22.0, 22.0));
    }
    let width = 42.0 + label_width;
    egui::Rect::from_min_size(pos2(union.center().x - width / 2.0, union.bottom() + 8.0), vec2(width, 28.0))
}

pub(crate) struct Controls<'a> {
    pub selected: Vec<&'a Annotation>,
    pub map: Mapping,
    /// The caption of the button that deletes several annotations.
    pub delete_label: String,
}

const LABEL: FontId = FontId::proportional(13.0);

impl Controls<'_> {
    fn delete_rect(&self, painter: &Painter) -> egui::Rect {
        let width = if self.selected.len() > 1 {
            painter.layout_no_wrap(self.delete_label.clone(), LABEL, Color32::WHITE).size().x
        } else {
            0.0
        };
        delete_button(&self.selected, self.map, width)
    }

    /// The areas that react to the pointer.
    pub fn areas(&self, painter: &Painter) -> Vec<(Control, egui::Rect)> {
        if self.selected.is_empty() {
            return Vec::new();
        }
        let mut out = vec![(Control::Delete, self.delete_rect(painter))];
        if let [a] = self.selected[..] {
            let area = |h: Handle| (h.control, egui::Rect::from_center_size(h.at, Vec2::splat(h.reach * 2.0)));
            out.extend(handles(a, self.map).into_iter().map(area));
        }
        out
    }

    pub fn hit(&self, painter: &Painter, p: Pos2) -> Option<Control> {
        if self.selected.is_empty() {
            return None;
        }
        if self.delete_rect(painter).contains(p) {
            return Some(Control::Delete);
        }
        let [a] = self.selected[..] else { return None };
        handles(a, self.map).into_iter().find(|h| h.at.distance(p) <= h.reach).map(|h| h.control)
    }

    pub fn paint(&self, painter: &Painter, theme: &Theme) {
        let accent: Color32 = theme.accent.into();
        let line = Stroke::new(1.5_f32, accent);
        for a in self.selected.iter().filter(|a| has_box(a)) {
            let r = frame(a, self.map);
            let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|s| turned(a, on_side(r, s), r));
            painter.add(egui::Shape::closed_line(corners.to_vec(), line));
        }
        if let [a] = self.selected[..] {
            let r = frame(a, self.map);
            if has_box(a) && a.supports_rotation() {
                let (top, knob) = (turned(a, on_side(r, (0, -1)), r), turned(a, pos2(r.center().x, r.top() - 20.0), r));
                painter.line_segment([top, knob], Stroke::new(1.0_f32, Color32::from_white_alpha(102)));
            }
            let white = Stroke::new(1.0_f32, Color32::from_white_alpha(217));
            let last = a.waypoints().len() - 1;
            for h in handles(a, self.map).iter().rev() {
                match h.control {
                    Control::Waypoint(0) if a.tool == Tool::Number => {}
                    Control::Waypoint(i) => {
                        let radius = if i == 0 || i == last { 5.0 } else { 4.0 };
                        painter.circle(h.at, radius, accent, white);
                    }
                    Control::Bend => {
                        painter.circle(h.at, 4.0, accent, white);
                    }
                    Control::Resize(_) => {
                        painter.circle(h.at, 3.5, Color32::WHITE, line);
                    }
                    Control::LoupeSourceSize => {
                        painter.circle(h.at, 5.5, Color32::WHITE, line);
                    }
                    Control::LoupeSource => {
                        painter.circle_stroke(h.at, h.reach, white);
                    }
                    Control::Rotate => round_button(painter, h.at, "arrows-clockwise", Color32::WHITE, line),
                    Control::EditText => round_button(painter, h.at, "pencil-simple", Color32::WHITE, line),
                    Control::Delete => {}
                }
            }
        }
        if self.selected.is_empty() {
            return;
        }
        let delete = self.delete_rect(painter);
        let red = Color32::from_rgb(255, 102, 102);
        if self.selected.len() == 1 {
            let border = Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(230, 77, 77, 230));
            round_button(painter, delete.center(), "x", red, border);
        } else {
            let border = Stroke::new(0.5_f32, Color32::from_white_alpha(20));
            painter.rect(delete, 14.0, BUTTON, border, StrokeKind::Middle);
            let icon = egui::Rect::from_min_size(delete.min + vec2(12.0, 7.5), Vec2::splat(13.0));
            paint_icon(painter, "trash", icon, red);
            let at = pos2(delete.left() + 30.0, delete.center().y);
            painter.text(at, egui::Align2::LEFT_CENTER, &self.delete_label, LABEL, Color32::WHITE);
        }
    }
}

const BUTTON: Color32 = Color32::from_rgba_premultiplied(29, 29, 29, 240);

fn round_button(painter: &Painter, at: Pos2, icon: &str, color: Color32, border: Stroke) {
    painter.circle(at, 10.25, BUTTON, border);
    paint_icon(painter, icon, egui::Rect::from_center_size(at, Vec2::splat(10.0)), color);
}

pub(crate) fn paint_hover(painter: &Painter, a: &Annotation, map: Mapping) {
    let r = map.rect_to_screen(a.bounds());
    let corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|s| turned(a, on_side(r, s), r));
    painter.add(egui::Shape::closed_line(corners.to_vec(), Stroke::new(1.0_f32, Color32::from_white_alpha(102))));
}

pub(crate) const MIN_SIZE: f64 = 4.0;

/// Drags one side of `original` to `target`, keeping the opposite side and, if given, the proportions.
pub(crate) fn resized(original: Rect, side: Side, target: Pt, aspect: Option<f64>) -> Rect {
    let min = MIN_SIZE.min(original.w).min(original.h).max(1.0);
    let (mut l, mut t, mut r, mut b) = (original.x, original.y, original.right(), original.bottom());
    match side.0 {
        -1 => l = target.x.min(r - min),
        1 => r = target.x.max(l + min),
        _ => {}
    }
    match side.1 {
        -1 => t = target.y.min(b - min),
        1 => b = target.y.max(t + min),
        _ => {}
    }
    if let Some(ratio) = aspect.filter(|a| a.is_finite() && *a > 0.0) {
        let (mut w, mut h) = (r - l, b - t);
        if side.0 == 0 || side.1 != 0 && w / h < ratio {
            w = h * ratio
        } else {
            h = w / ratio
        }
        let grow = (min / w).max(min / h).max(1.0);
        (w, h) = (w * grow, h * grow);
        let along = |side: i8, start: f64, end: f64, size: f64, from: f64, length: f64| match side {
            -1 => (end - size, end),
            1 => (start, start + size),
            _ => (from + (length - size) / 2.0, from + (length + size) / 2.0),
        };
        (l, r) = along(side.0, l, r, w, original.x, original.w);
        (t, b) = along(side.1, t, b, h, original.y, original.h);
    }
    Rect::new(l, t, r - l, b - t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_the_opposite_side_and_the_proportions() {
        let r = Rect::new(10.0, 20.0, 100.0, 70.0);
        let shrunk = resized(r, (-1, 0), pt(150.0, 55.0), None);
        assert_eq!((shrunk.right(), shrunk.w), (110.0, MIN_SIZE));
        let locked = resized(r, (1, 1), pt(150.0, 109.0), Some(2.0));
        assert_eq!((locked.min(), locked.w / locked.h), (r.min(), 2.0));
        let up = resized(r, (0, -1), pt(0.0, -50.0), Some(1.0));
        assert_eq!((up.bottom(), up.center().x, up.w), (90.0, 60.0, 140.0));
    }
}
