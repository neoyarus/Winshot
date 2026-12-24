//! Studio's colors and controls. They are drawn here so that Studio looks the same whatever
//! style the window around it uses.

use super::icons::{self, Icon};
use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};
use winshot_resources::tr;

/// Keep a single line inside its allotted space. Text here may be a file
/// name or an already translated string, so it is never looked up again.
pub fn line(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.));
    painter.layout_job(job)
}

const fn gray(v: u8) -> Color32 {
    Color32::from_gray(v)
}

const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}

pub const WINDOW: Color32 = Color32::from_rgb(19, 19, 22);
pub const PANEL: Color32 = Color32::from_rgb(27, 27, 30);
pub const RAISED: Color32 = Color32::from_rgb(34, 34, 38);
pub const STAGE: Color32 = Color32::from_rgb(14, 14, 16);
pub const CONTROL: Color32 = white(18);
pub const HOVER: Color32 = white(28);
pub const CARD: Color32 = white(11);
pub const LANE: Color32 = white(7);
pub const SEPARATOR: Color32 = white(18);
pub const TEXT: Color32 = gray(235);
pub const SECONDARY: Color32 = gray(156);
pub const TERTIARY: Color32 = gray(108);
pub const ACCENT: Color32 = Color32::from_rgb(140, 77, 217);
pub const DANGER: Color32 = Color32::from_rgb(255, 115, 115);

pub const ZOOM: Color32 = Color32::from_rgb(125, 102, 255);
pub const CUT: Color32 = Color32::from_rgb(237, 77, 84);
pub const SPEED: Color32 = Color32::from_rgb(26, 179, 158);
pub const FREEZE: Color32 = Color32::from_rgb(77, 133, 250);
pub const TITLE: Color32 = Color32::from_rgb(255, 184, 51);
pub const CENSOR: Color32 = Color32::from_rgb(245, 107, 77);
pub const CAPTION: Color32 = Color32::from_rgb(140, 158, 184);

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Dark colors and tight spacing for the egui widgets used inside Studio.
pub fn apply(ui: &mut Ui) {
    let style = ui.style_mut();
    style.visuals = egui::Visuals::dark();
    let v = &mut style.visuals;
    v.panel_fill = PANEL;
    v.window_fill = RAISED;
    v.window_stroke = Stroke::new(1.0_f32, white(26));
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = Color32::from_rgb(18, 18, 20);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.6);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.inactive.weak_bg_fill = CONTROL;
    v.widgets.inactive.bg_fill = CONTROL;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.active.weak_bg_fill = HOVER;
    v.widgets.open.weak_bg_fill = HOVER;
    style.spacing.item_spacing = vec2(8.0, 10.0);
    style.spacing.button_padding = vec2(9.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.menu_margin = egui::Margin::same(6);
    style.text_styles.insert(egui::TextStyle::Body, font(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, font(12.5));
}

/// Takes the keyboard away from a text field when the user moves on to something else.
pub fn release_focus(ui: &Ui) {
    ui.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        let stroke = Stroke::new(1.5_f32, Color32::from_rgb(190, 150, 245));
        ui.painter()
            .rect_stroke(rect.expand(1.5), radius + 1, stroke, StrokeKind::Middle);
    }
}

fn button_info(response: &Response, enabled: bool, name: &str) {
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
}

/// A square button with only an icon. Its name is the tooltip and what screen readers say.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, size: Vec2, active: bool) -> Response {
    let name = tr(name);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    button_info(&response, enabled, &name);
    let fill = if active {
        ACCENT.gamma_multiply(0.24)
    } else if response.hovered() && enabled {
        HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 7, fill);
    let color = if active {
        Color32::from_rgb(178, 122, 245)
    } else {
        TEXT
    };
    icons::draw(
        ui.painter(),
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(size.y.min(40.0) * 0.5)),
        color,
    );
    focus_ring(ui, &response, rect, 7);
    response.on_hover_text(name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Primary,
    Danger,
}

pub struct Pill<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    pub tone: Tone,
    pub menu: bool,
    /// Zero sizes the button to its label.
    pub width: f32,
}

impl<'a> Pill<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            tone: Tone::Normal,
            menu: false,
            width: 0.0,
        }
    }

    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    pub fn width(self, width: f32) -> Self {
        Self { width, ..self }
    }

    pub fn menu(self) -> Self {
        Self { menu: true, ..self }
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let enabled = ui.is_enabled();
        let color = match self.tone {
            Tone::Normal => TEXT,
            Tone::Primary => Color32::WHITE,
            Tone::Danger => DANGER,
        };
        let label = tr(self.label);
        let extra =
            if self.icon.is_some() { 18.0 } else { 0.0 } + if self.menu { 13.0 } else { 0.0 };
        let width = if self.width > 0. {
            self.width.min(ui.available_width())
        } else {
            ui.available_width()
        };
        let galley = line(ui.painter(), &label, font(12.5), color, width - extra - 18.);
        let content = galley.size().x + extra;
        let width = if self.width > 0. {
            width
        } else {
            width.min(content + 24.)
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width.max(1.), 28.), Sense::click());
        button_info(&response, enabled, &label);
        let painter = &ui.painter_at(rect);
        painter.rect_filled(
            rect,
            8,
            if self.tone == Tone::Primary {
                ACCENT
            } else {
                CONTROL
            },
        );
        if response.hovered() && enabled {
            painter.rect_filled(
                rect,
                8,
                if response.is_pointer_button_down_on() {
                    CONTROL
                } else {
                    HOVER
                },
            );
        }
        let mut x = rect.center().x - content / 2.0;
        let square = |x: f32, size: f32| {
            Rect::from_center_size(pos2(x + size / 2.0, rect.center().y), Vec2::splat(size))
        };
        if let Some(icon) = self.icon {
            icons::draw(painter, icon, square(x, 13.0), color);
            x += 18.0;
        }
        painter.galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley.clone(),
            color,
        );
        if self.menu {
            icons::draw(
                painter,
                Icon::ChevronDown,
                square(x + galley.size().x + 5.0, 8.0),
                color,
            );
        }
        focus_ring(ui, &response, rect, 8);
        if galley.elided {
            response.on_hover_text(label)
        } else {
            response
        }
    }
}

pub fn header(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(tr(title).to_uppercase())
            .font(font(10.5))
            .color(SECONDARY),
    );
}

pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, white(13)))
        .corner_radius(10)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner
}

pub fn note(ui: &mut Ui, icon: Icon, text: &str) {
    note_text(ui, icon, &tr(text));
}

pub fn note_text(ui: &mut Ui, icon: Icon, text: &str) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(13.0, 15.0), Sense::hover());
                icons::draw(
                    ui.painter(),
                    icon,
                    Rect::from_center_size(rect.center(), Vec2::splat(13.0)),
                    SECONDARY,
                );
                ui.add(
                    egui::Label::new(egui::RichText::new(text).font(font(11.5)).color(SECONDARY))
                        .wrap(),
                );
            });
        });
}

/// A titled slider with its value on the right. Returns true when the value changed.
pub fn slider(
    ui: &mut Ui,
    title: &str,
    value: &mut f64,
    range: (f64, f64),
    format: impl Fn(f64) -> String,
) -> bool {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
    let track = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 18.0), rect.max);
    let mut response = ui.interact(
        track,
        ui.id().with(("slider", title)),
        Sense::click_and_drag(),
    );
    let (min, max) = range;
    let (left, right) = (track.left() + 7.0, track.right() - 7.0);
    let mut next = *value;
    if (response.dragged() || response.clicked())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        next = min + ((pointer.x - left) / (right - left)).clamp(0.0, 1.0) as f64 * (max - min);
    }
    if response.clicked() {
        response.request_focus();
    }
    if response.has_focus() {
        // Arrows adjust the slider instead of moving the focus or the playhead.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        let steps = ui.input(|i| {
            i.num_presses(egui::Key::ArrowRight) as f64 - i.num_presses(egui::Key::ArrowLeft) as f64
        });
        next += steps * (max - min) / 50.0;
    }
    let next = next.clamp(min, max);
    let changed = next != *value
        && (response.is_pointer_button_down_on() || response.clicked() || response.has_focus());
    if changed {
        *value = next;
        response.mark_changed();
    }
    let label = tr(title);
    response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *value, &label));

    let shown = ui.is_enabled();
    let painter = ui.painter();
    let value_rect = painter.text(
        rect.right_top() + vec2(0.0, 1.0),
        Align2::RIGHT_TOP,
        format(*value),
        mono(11.0),
        SECONDARY,
    );
    let color = if shown { TEXT } else { TERTIARY };
    let text = line(
        painter,
        &label,
        font(12.5),
        color,
        value_rect.left() - rect.left() - 6.,
    );
    if text.elided {
        ui.interact(
            Rect::from_min_size(rect.min, text.size()),
            response.id.with("title"),
            Sense::hover(),
        )
        .on_hover_text(label);
    }
    painter.galley(rect.min, text, color);
    let y = track.center().y;
    let fraction = ((*value - min) / (max - min)).clamp(0.0, 1.0) as f32;
    let knob = left + (right - left) * fraction;
    let bar = |a: f32, b: f32| Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0));
    painter.rect_filled(bar(left - 5.0, right + 5.0), 2, white(38));
    painter.rect_filled(bar(left - 5.0, knob), 2, ACCENT);
    painter.circle_filled(
        pos2(knob, y),
        if response.hovered() || response.dragged() {
            7.5
        } else {
            6.5
        },
        Color32::WHITE,
    );
    if response.has_focus() {
        painter.circle_stroke(pos2(knob, y), 9.5, Stroke::new(1.5_f32, ACCENT));
    }
    changed
}

pub fn toggle(ui: &mut Ui, title: &str, detail: Option<&str>, on: &mut bool) -> bool {
    let width = ui.available_width();
    let title = tr(title);
    let text = ui
        .painter()
        .layout(title.clone(), font(12.5), TEXT, (width - 48.).max(1.));
    let small = detail.map(|d| {
        ui.painter()
            .layout(tr(d), font(11.0), TERTIARY, (width - 48.).max(1.))
    });
    let height = text.size().y + small.as_ref().map_or(0.0, |g| g.size().y + 3.0);
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(width, height.max(18.0)), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, &title));
    let below = rect.left_top() + vec2(0.0, text.size().y + 3.0);
    ui.painter().galley(rect.left_top(), text, TEXT);
    if let Some(small) = small {
        ui.painter().galley(below, small, TERTIARY);
    }
    let switch = Rect::from_min_size(pos2(rect.right() - 34.0, rect.top()), vec2(34.0, 18.0));
    let slide = ui.ctx().animate_bool(response.id, *on);
    ui.painter()
        .rect_filled(switch, 9, white(40).lerp_to_gamma(ACCENT, slide));
    let x = egui::lerp(switch.left() + 9.0..=switch.right() - 9.0, slide);
    ui.painter()
        .circle_filled(pos2(x, switch.center().y), 7.0, Color32::WHITE);
    focus_ring(ui, &response, switch, 9);
    response.changed()
}

/// A row of choices, one of them active.
pub fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    title: Option<&str>,
    choices: &[(T, &str)],
    value: &mut T,
) -> bool {
    let Some(&(_, first)) = choices.first() else {
        return false;
    };
    if let Some(title) = title {
        ui.label(tr(title));
        ui.add_space(-4.0);
    }
    // Long translations should still expose complete choices. Keep the
    // compact segmented control when all labels fit and use a menu otherwise.
    let labels: Vec<_> = choices.iter().map(|(item, key)| (*item, tr(key))).collect();
    let cell_width = ui.available_width() / choices.len() as f32;
    if labels.iter().any(|(_, text)| {
        ui.painter()
            .layout_no_wrap(text.clone(), font(12.), TEXT)
            .size()
            .x
            + 6.
            > cell_width
    }) {
        return popup_choice(
            ui,
            title.unwrap_or(first),
            ui.available_width(),
            &labels,
            value,
        );
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().rect_filled(rect, 6, CONTROL);
    let width = rect.width() / choices.len() as f32;
    let mut changed = false;
    for (i, (choice, label)) in labels.iter().enumerate() {
        let cell = Rect::from_min_size(
            rect.left_top() + vec2(width * i as f32, 0.0),
            vec2(width, rect.height()),
        );
        let response = ui.interact(
            cell,
            ui.id().with(("segment", title, i, choices[i].1)),
            Sense::click(),
        );
        if response.clicked() && *value != *choice {
            *value = *choice;
            changed = true;
        }
        let active = *value == *choice;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), active, label)
        });
        if active {
            ui.painter().rect_filled(cell.shrink(1.0), 5, ACCENT);
        } else if response.hovered() {
            ui.painter().rect_filled(cell.shrink(1.0), 5, HOVER);
        }
        let color = if active { Color32::WHITE } else { TEXT };
        ui.painter().text(
            cell.center(),
            Align2::CENTER_CENTER,
            label,
            font(12.0),
            color,
        );
        focus_ring(ui, &response, cell.shrink(1.0), 5);
    }
    changed
}

pub fn popup_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    width: f32,
    choices: &[(T, String)],
    value: &mut T,
) -> bool {
    let current = choices
        .iter()
        .find(|c| c.0 == *value)
        .map_or("", |c| c.1.as_str());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .height(320.0)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (choice, label) in choices {
                changed |= ui.selectable_value(value, *choice, label).changed();
            }
        });
    changed
}

/// The nine anchor positions on a small picture of the screen.
pub fn position_grid(ui: &mut Ui, value: &mut crate::model::Position) -> bool {
    use crate::model::Position;
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().min(171.0), 96.0), Sense::hover());
    ui.painter().rect_filled(rect, 10, white(13));
    let mut changed = false;
    for &position in Position::ALL {
        let anchor = position.anchor();
        let step = vec2(rect.width() / 3.0, rect.height() / 3.0);
        let cell = Rect::from_min_size(
            rect.left_top()
                + vec2(
                    anchor.x as f32 * 2.0 * step.x,
                    anchor.y as f32 * 2.0 * step.y,
                ),
            step,
        );
        let response = ui.interact(
            cell,
            ui.id().with(("position", position as usize)),
            Sense::click(),
        );
        if response.clicked() && *value != position {
            *value = position;
            changed = true;
        }
        let active = *value == position;
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::RadioButton,
                ui.is_enabled(),
                active,
                tr(match position {
                    Position::TopLeft => "Top Left",
                    Position::TopRight => "Top Right",
                    Position::BottomLeft => "Bottom Left",
                    Position::BottomRight => "Bottom Right",
                    _ => position.label(),
                }),
            )
        });
        let inner = rect.shrink2(vec2(16.0, 14.0));
        let at = inner.left_top()
            + vec2(
                anchor.x as f32 * inner.width(),
                anchor.y as f32 * inner.height(),
            );
        if active {
            ui.painter()
                .rect_filled(Rect::from_center_size(at, vec2(14.0, 10.0)), 3, ACCENT);
        } else {
            ui.painter()
                .circle_filled(at, 4.0, white(if response.hovered() { 130 } else { 72 }));
        }
        focus_ring(
            ui,
            &response,
            Rect::from_center_size(at, vec2(16.0, 12.0)),
            4,
        );
    }
    changed
}

/// A grid of square swatches. `draw` paints one into the rectangle it is given.
pub fn swatches(
    ui: &mut Ui,
    names: &[String],
    selected: Option<usize>,
    mut draw: impl FnMut(&egui::Painter, usize, Rect),
) -> Option<usize> {
    const COLUMNS: usize = 6;
    const GAP: f32 = 9.0;
    let size = (ui.available_width() - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let rows = names.len().div_ceil(COLUMNS);
    let height = rows as f32 * (size + GAP) - GAP;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut picked = None;
    for (i, name) in names.iter().enumerate() {
        let corner = vec2((i % COLUMNS) as f32, (i / COLUMNS) as f32) * (size + GAP);
        let cell = Rect::from_min_size(rect.left_top() + corner, Vec2::splat(size));
        if !ui.is_rect_visible(cell) {
            continue;
        }
        let response = ui.interact(cell, ui.id().with(("swatch", name)), Sense::click());
        let active = selected == Some(i);
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), active, name)
        });
        if response.clicked() {
            picked = Some(i);
        }
        let inner = cell.shrink(1.5);
        draw(ui.painter(), i, inner);
        let (outline, stroke) = if active {
            (inner.expand(2.5), Stroke::new(2.0_f32, Color32::WHITE))
        } else {
            (
                inner,
                Stroke::new(1.0_f32, white(if response.hovered() { 110 } else { 30 })),
            )
        };
        ui.painter().rect_stroke(
            outline,
            if active { 10 } else { 8 },
            stroke,
            StrokeKind::Middle,
        );
        focus_ring(ui, &response, cell, 9);
    }
    picked
}

pub fn color32(c: crate::model::Rgba) -> Color32 {
    let byte = |v: f64| (v * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(byte(c.r), byte(c.g), byte(c.b), byte(c.a))
}

pub fn color_row(ui: &mut Ui, title: &str, color: &mut crate::model::Rgba) -> bool {
    let mut changed = false;
    let title = tr(title);
    ui.horizontal(|ui| {
        let available = (ui.available_width() - 56.).max(1.);
        ui.add_sized([available, 20.], egui::Label::new(&title).truncate());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut raw = [color.r, color.g, color.b, color.a].map(|v| (v * 255.0).round() as u8);
            let response = ui.color_edit_button_srgba_unmultiplied(&mut raw);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::ColorButton, true, &title));
            if response.changed() {
                let [r, g, b, a] = raw.map(|v| v as f64 / 255.0);
                *color = crate::model::Rgba::new(r, g, b, a);
                changed = true;
            }
        });
    });
    changed
}

/// "1:02.35", or "1:01:02.35" from an hour on.
pub fn clock(seconds: f64) -> String {
    let hundredths = (seconds.max(0.0) * 100.0).round() as u64;
    let (minutes, s, fraction) = (hundredths / 6000, hundredths / 100 % 60, hundredths % 100);
    if minutes >= 60 {
        format!("{}:{:02}:{s:02}.{fraction:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}:{s:02}.{fraction:02}")
    }
}

pub fn file_size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", b / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.2} GB", b / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_controls_keep_long_labels_inside_their_column() {
        let long = "A very long label that cannot fit inside the inspector";
        let other = "Another choice only shown in the menu";
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(128., 144.))),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    apply(ui);
                    let column = ui.available_rect_before_wrap();
                    let pill = Pill::new(long).icon(Icon::Plus).menu().width(240.).show(ui);
                    assert!(pill.rect.width() <= 128., "{column:?} vs {:?}", pill.rect);
                    let mut current = 1;
                    assert!(!segments(ui, None, &[(1, long), (2, other)], &mut current));
                    assert_eq!(current, 1);
                    assert!(
                        ui.min_rect().right() <= column.right(),
                        "{column:?} vs {:?}",
                        ui.min_rect()
                    );
                });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(&text.galley),
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|g| g.elided && g.text() == long));
        assert!(!labels.iter().any(|g| g.text() == other));
    }

    #[test]
    fn times_and_sizes_read_naturally() {
        assert_eq!(clock(62.349), "1:02.35");
        assert_eq!(clock(59.999), "1:00.00");
        assert_eq!(clock(3661.5), "1:01:01.50");
        assert_eq!(
            (file_size(999).as_str(), file_size(31_400_000).as_str()),
            ("999 B", "31.4 MB")
        );
    }
}
