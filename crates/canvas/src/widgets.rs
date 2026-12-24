//! The small controls of the toolbar.

use egui::{Align2, Color32, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::color::Color;
use crate::icons::paint_icon;
use crate::settings::Theme;

pub const BUTTON_SIZE: f32 = 32.0;
pub(crate) const STRIP_PADDING: f32 = 4.0;
pub(crate) const STRIP_SPACING: f32 = 2.0;
pub(crate) const CORNER: f32 = 6.0;
pub(crate) const ROW_HEIGHT: f32 = 34.0;

fn faded(color: Color, alpha: f64) -> Color32 {
    color.with_alpha(alpha).into()
}

/// A square button for a tool strip, so the host's buttons look like the canvas's own.
///
/// `icon` is a name for [`crate::paint_icon`]. `tint` replaces the theme's icon color, for a button that is active.
pub fn strip_button(
    ui: &mut Ui,
    theme: &Theme,
    icon: &str,
    tooltip: &str,
    selected: bool,
    tint: Option<Color>,
) -> Response {
    let paint = |p: &Painter, r: Rect, c: Color32| {
        paint_icon(p, icon, Rect::from_center_size(r.center(), Vec2::splat(15.0)), tint.map_or(c, Into::into));
    };
    strip_button_with(ui, theme, tooltip, selected, paint)
}

pub(crate) fn strip_button_with(
    ui: &mut Ui,
    theme: &Theme,
    tooltip: &str,
    selected: bool,
    paint: impl FnOnce(&Painter, Rect, Color32),
) -> Response {
    let (r, response) = ui.allocate_exact_size(Vec2::splat(BUTTON_SIZE), Sense::click());
    let enabled = ui.is_enabled();
    let fill = if response.is_pointer_button_down_on() {
        faded(theme.accent, 0.6)
    } else if selected {
        theme.accent.into()
    } else if response.hovered() || response.has_focus() {
        faded(theme.icon, 0.12)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, CORNER, fill);
    // On the accent color, the icon is white in the light theme too.
    let icon = if selected { Color::WHITE } else { theme.icon };
    paint(ui.painter(), r, faded(icon, if enabled { 1.0 } else { 0.35 }));
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, tooltip));
    response.on_hover_text(tooltip)
}

/// One choice of a segmented control.
pub enum Segment<'a> {
    Text(&'a str),
    /// A sample drawn in a box of this size, and its name.
    Sample(Vec2, &'a str, &'a dyn Fn(&Painter, Rect, Color32)),
}

/// Lays out one row of controls from left to right.
pub struct Row<'u> {
    pub ui: &'u mut Ui,
    pub theme: Theme,
    pub x: f32,
    pub top: f32,
    count: usize,
}

const LABEL: FontId = FontId::proportional(10.5);
const VALUE: FontId = FontId::monospace(10.5);

impl<'u> Row<'u> {
    pub fn new(ui: &'u mut Ui, theme: Theme, x: f32, top: f32) -> Row<'u> {
        Row { ui, theme, x, top, count: 0 }
    }

    fn place(&mut self, width: f32, height: f32) -> Rect {
        let r = Rect::from_min_size(pos2(self.x, self.top + (ROW_HEIGHT - height) / 2.0), vec2(width, height));
        self.x += width;
        r
    }

    fn interact(&mut self, r: Rect, sense: Sense) -> Response {
        self.count += 1;
        let id = self.ui.id().with(("option", self.count));
        self.ui.interact(r, id, sense)
    }

    pub fn space(&mut self, width: f32) {
        self.x += width;
    }

    pub fn separator(&mut self) {
        self.x += 6.0;
        let r = self.place(1.0, 18.0);
        self.ui.painter().rect_filled(r, 0.0, faded(self.theme.icon, 0.12));
        self.x += 6.0;
    }

    fn text(&self, r: Rect, align: Align2, text: &str, font: FontId, color: Color32) {
        self.ui.painter().text(align.pos_in_rect(&r), align, text, font, color);
    }

    fn width(&self, text: &str, font: &FontId) -> f32 {
        self.ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE).size().x.ceil()
    }

    pub fn label(&mut self, text: &str, alpha: f64) {
        let r = self.place(self.width(text, &LABEL), 20.0);
        self.text(r, Align2::LEFT_CENTER, text, LABEL, faded(self.theme.icon, alpha));
    }

    pub fn value(&mut self, text: &str, width: f32, align: Align2) {
        let r = self.place(width, 20.0);
        self.text(r, align, text, VALUE, faded(self.theme.icon, 0.7));
    }

    /// A named slider with its value. Returns the new value while it is dragged.
    pub fn slider(
        &mut self,
        name: &str,
        value: f64,
        (min, max): (f64, f64),
        (width, value_width): (f32, f32),
        enabled: bool,
        format: impl Fn(f64) -> String,
    ) -> Option<f64> {
        let fade = if enabled { 1.0 } else { 0.35 };
        self.label(name, 0.5 * fade);
        self.x += 4.0;
        let changed = self.slider_track(name, value, (min, max), width, enabled);
        self.x += 4.0;
        let text = format(changed.unwrap_or(value));
        let r = self.place(value_width.max(self.width(&text, &VALUE)), 20.0);
        self.text(r, Align2::RIGHT_CENTER, &text, VALUE, faded(self.theme.icon, 0.7 * fade));
        changed
    }

    /// Just the interactive track, for pickers with a fixed-width label column.
    pub fn slider_track(
        &mut self,
        name: &str,
        value: f64,
        (min, max): (f64, f64),
        width: f32,
        enabled: bool,
    ) -> Option<f64> {
        let fade = if enabled { 1.0 } else { 0.35 };
        let r = self.place(width, 20.0);
        let response = self.interact(r, if enabled { Sense::click_and_drag() } else { Sense::hover() });
        let track = r.shrink2(vec2(6.0, 8.0));
        let mut changed = None;
        if let Some(p) = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on()) {
            let t = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64;
            changed = Some(min + (max - min) * t).filter(|v| (v - value).abs() > 1e-9);
        }
        if response.has_focus() {
            let step = (max - min) / 50.0;
            let keys = self
                .ui
                .input(|i| i.num_presses(egui::Key::ArrowRight) as f64 - i.num_presses(egui::Key::ArrowLeft) as f64);
            if keys != 0.0 {
                changed = Some((value + step * keys).clamp(min, max));
            }
        }
        let shown = changed.unwrap_or(value);
        let t = ((shown - min) / (max - min)).clamp(0.0, 1.0) as f32;
        let knob = pos2(track.left() + track.width() * t, track.center().y);
        let painter = self.ui.painter();
        painter.rect_filled(track, 2.0, faded(self.theme.icon, 0.23 * fade));
        painter.rect_filled(
            Rect::from_min_max(track.min, pos2(knob.x, track.bottom())),
            2.0,
            faded(self.theme.accent, fade),
        );
        let grey = Color32::from_gray(if enabled { 248 } else { 140 });
        painter.circle(knob, 6.0, grey, Stroke::new(0.5_f32, Color32::from_black_alpha(48)));
        response.widget_info(|| egui::WidgetInfo::slider(enabled, shown, name));
        changed
    }

    /// A row of exclusive choices. Returns the one clicked. Choices from `enabled` on cannot be picked.
    pub fn segments(&mut self, items: &[Segment<'_>], selected: Option<usize>, enabled: usize) -> Option<usize> {
        self.segments_with_min_width(items, selected, enabled, 0.)
    }

    pub fn segments_with_min_width(
        &mut self,
        items: &[Segment<'_>],
        selected: Option<usize>,
        enabled: usize,
        min: f32,
    ) -> Option<usize> {
        let widths: Vec<f32> = items
            .iter()
            .map(|item| match item {
                Segment::Text(text) => (self.width(text, &LABEL) + 16.0).max(min),
                Segment::Sample(size, ..) => size.x + 8.0,
            })
            .collect();
        let whole = self.place(widths.iter().sum(), 22.0);
        self.ui.painter().rect_filled(whole, 5.0, faded(self.theme.icon, 0.12));
        let mut clicked = None;
        let mut x = whole.left();
        for (i, (item, width)) in items.iter().zip(widths).enumerate() {
            let r = Rect::from_min_size(pos2(x, whole.top()), vec2(width, 22.0));
            x += width;
            let on = selected == Some(i);
            let usable = i < enabled;
            let response = self.interact(r, if usable { Sense::click() } else { Sense::hover() });
            if response.clicked() {
                clicked = Some(i);
            }
            let fill = if on {
                self.theme.accent.into()
            } else if response.hovered() && usable {
                faded(self.theme.icon, 0.12)
            } else {
                Color32::TRANSPARENT
            };
            self.ui.painter().rect_filled(r, 5.0, fill);
            let ink = if on { Color32::WHITE } else { faded(self.theme.icon, if usable { 0.85 } else { 0.3 }) };
            let name = match item {
                Segment::Text(text) => {
                    self.text(r, Align2::CENTER_CENTER, text, LABEL, ink);
                    *text
                }
                Segment::Sample(size, name, draw) => {
                    draw(self.ui.painter(), Rect::from_center_size(r.center(), *size), ink);
                    *name
                }
            };
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, usable, on, name));
            if matches!(item, Segment::Sample(..)) {
                response.on_hover_text(name);
            }
        }
        clicked
    }

    /// Returns the new state when clicked.
    pub fn checkbox(&mut self, title: &str, on: bool, tooltip: Option<&str>) -> Option<bool> {
        let r = self.place(self.width(title, &LABEL) + 18.0, 20.0);
        let response = self.interact(r, Sense::click());
        let b = Rect::from_center_size(pos2(r.left() + 6.0, r.center().y), Vec2::splat(12.0));
        let fill = if on { self.theme.accent.into() } else { faded(self.theme.icon, 0.12) };
        let border = Stroke::new(0.5_f32, faded(self.theme.icon, 0.3));
        self.ui.painter().rect(b, 3.0, fill, border, StrokeKind::Inside);
        if on {
            let mark = [vec2(2.5, 6.0), vec2(5.0, 8.5), vec2(9.5, 3.5)].map(|v| b.min + v);
            self.ui.painter().line(mark.to_vec(), Stroke::new(1.4_f32, Color32::WHITE));
        }
        let alpha = if response.hovered() { 1.0 } else { 0.7 };
        self.text(r, Align2::RIGHT_CENTER, title, LABEL, faded(self.theme.icon, alpha));
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, title));
        let clicked = response.clicked();
        if let Some(tooltip) = tooltip {
            response.on_hover_text(tooltip);
        }
        clicked.then_some(!on)
    }

    fn face(&mut self, r: Rect, response: &Response, fill: Color32) {
        self.ui.painter().rect_filled(r, 5.0, fill);
        if response.is_pointer_button_down_on() {
            self.ui.painter().rect_filled(r, 5.0, faded(self.theme.accent, 0.6));
        } else if response.hovered() {
            self.ui.painter().rect_filled(r, 5.0, faded(self.theme.icon, 0.12));
        }
    }

    /// A text button that stays down while `on`.
    pub fn toggle(&mut self, title: &str, on: bool) -> bool {
        let r = self.place(self.width(title, &LABEL) + 14.0, 22.0);
        let response = self.interact(r, Sense::click());
        let fill = if on { self.theme.accent.into() } else { Color32::TRANSPARENT };
        self.face(r, &response, fill);
        let ink = if on { Color32::WHITE } else { faded(self.theme.icon, 0.7) };
        self.text(r, Align2::CENTER_CENTER, title, LABEL, ink);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, title));
        response.clicked()
    }

    /// A button with an arrow that tells it opens a list.
    pub fn menu_button(&mut self, title: &str) -> Response {
        let r = self.place(self.width(title, &LABEL) + 28.0, 22.0);
        let response = self.interact(r, Sense::click());
        self.face(r, &response, faded(self.theme.icon, 0.12));
        self.text(r.translate(vec2(8.0, 0.0)), Align2::LEFT_CENTER, title, LABEL, faded(self.theme.icon, 0.9));
        let arrow = Rect::from_center_size(pos2(r.right() - 11.0, r.center().y), Vec2::splat(9.0));
        paint_icon(self.ui.painter(), "caret-down", arrow, faded(self.theme.icon, 0.7));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, title));
        response
    }

    pub fn button(&mut self, title: &str, icon: Option<&str>) -> Response {
        let icon_width = if icon.is_some() { 17.0 } else { 0.0 };
        let r = self.place(self.width(title, &LABEL) + 16.0 + icon_width, 22.0);
        let response = self.interact(r, Sense::click());
        self.face(r, &response, faded(self.theme.icon, 0.12));
        if let Some(icon) = icon {
            let at = Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), Vec2::splat(12.0));
            paint_icon(self.ui.painter(), icon, at, self.theme.icon.into());
        }
        let rest = Rect::from_min_max(pos2(r.left() + icon_width, r.top()), r.max);
        self.text(rest, Align2::CENTER_CENTER, title, LABEL, faded(self.theme.icon, 0.9));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
        response
    }

    /// A small button drawn by `paint`.
    pub fn picture_button(
        &mut self,
        size: Vec2,
        name: &str,
        on: bool,
        fill: Option<Color>,
        paint: impl FnOnce(&Painter, Rect, Color32),
    ) -> Response {
        let r = self.place(size.x, size.y);
        let response = self.interact(r, Sense::click());
        let fill = fill.map_or(if on { faded(self.theme.accent, 0.85) } else { Color32::TRANSPARENT }, Into::into);
        self.face(r, &response, fill);
        let ink = if on { Color32::WHITE } else { faded(self.theme.icon, 0.8) };
        paint(self.ui.painter(), r, ink);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, name));
        response.on_hover_text(name)
    }

    /// A square showing a color, dimmed while the color is not in use.
    pub fn swatch(&mut self, color: Color, on: bool, name: &str) -> Response {
        let r = self.place(18.0, 18.0);
        let response = self.interact(r, Sense::click());
        paint_swatch(self.ui.painter(), r, color, on, &self.theme);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, true, name));
        response.on_hover_text(name)
    }
}

pub(crate) fn paint_swatch(painter: &Painter, r: Rect, color: Color, on: bool, theme: &Theme) {
    let fade = if on { 1.0 } else { 0.3 };
    if color.a < 255 {
        paint_checkers(painter, r.shrink(1.0), 3.0);
    }
    let fill = color.with_alpha(color.alpha() * fade);
    painter.rect(r, 3.0, fill, Stroke::new(1.5_f32, faded(theme.icon, 0.4 * fade)), StrokeKind::Inside);
}

/// The backdrop that shows a color is translucent.
pub(crate) fn paint_checkers(painter: &Painter, r: Rect, cell: f32) {
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(r));
    painter.rect_filled(r, 0.0, Color32::from_gray(178));
    for y in 0..(r.height() / cell).ceil() as i32 {
        for x in (y % 2..(r.width() / cell).ceil() as i32).step_by(2) {
            let min = r.min + vec2(x as f32, y as f32) * cell;
            painter.rect_filled(Rect::from_min_size(min, Vec2::splat(cell)), 0.0, Color32::from_gray(128));
        }
    }
}
