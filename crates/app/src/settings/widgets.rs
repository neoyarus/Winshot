//! The two-column form the settings panes are made of. Labels are translation keys unless noted.
use crate::{preferences::Prefs, style};
use egui::color_picker::{Alpha, color_picker_hsva_2d, show_color_at};
use egui::*;
use egui::{ecolor::Hsva, text::LayoutJob};
use winshot_resources::tr;

const LABEL: f32 = 180.;
/// Where the right column starts.
const INDENT: f32 = LABEL + 10.;
const ROW: f32 = 26.;
const CONTROL: f32 = 250.;

pub fn section(ui: &mut Ui, title: &str) {
    section_text(ui, &tr(title));
}

/// `title` is already translated.
pub fn section_text(ui: &mut Ui, title: &str) {
    if ui.min_rect().height() > 20. {
        ui.add_space(16.);
    }
    ui.label(
        RichText::new(title.to_uppercase())
            .size(11.5)
            .strong()
            .color(style::SOFT),
    );
    ui.add_space(3.);
}

/// A checkbox that stands out from the dark panel. `label` is already translated.
pub fn check(ui: &mut Ui, on: &mut bool, label: impl Into<String>) -> Response {
    ui.scope(|ui| {
        let checked = *on;
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, edge) in [
            (&mut widgets.inactive, 95),
            (&mut widgets.hovered, 170),
            (&mut widgets.active, 220),
        ] {
            state.corner_radius = CornerRadius::same(4);
            state.bg_fill = if checked {
                style::ACCENT
            } else {
                Color32::from_rgb(21, 21, 24)
            };
            state.bg_stroke = if checked && edge == 95 {
                Stroke::NONE
            } else {
                Stroke::new(1_f32, Color32::from_white_alpha(edge))
            };
        }
        ui.checkbox(on, label.into())
    })
    .inner
}

/// A right-aligned label and its controls, which wrap within the right column. `label` is already translated.
pub fn row_text<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut job = LayoutJob::simple(
        label.into(),
        FontId::proportional(14.),
        ui.visuals().text_color(),
        LABEL,
    );
    job.halign = Align::RIGHT;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let height = galley.size().y.max(ROW);
    let area = ui.available_rect_before_wrap();
    let y = area.top() + (height - galley.size().y) / 2.;
    ui.painter().galley(
        pos2(area.left() + LABEL, y),
        galley,
        ui.visuals().text_color(),
    );

    let right = Rect::from_min_size(
        area.min + vec2(INDENT, 0.),
        vec2((area.width() - INDENT).max(80.), height),
    );
    let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
    ui.scope_builder(UiBuilder::new().max_rect(right).layout(layout), |ui| {
        ui.set_min_height(height);
        add(ui)
    })
    .inner
}

pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    row_text(ui, tr(label).trim(), add)
}

/// Content of the right column without a label.
pub fn indented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut area = ui.available_rect_before_wrap();
    area.min.x += INDENT.min(area.width() - 80.);
    ui.scope_builder(UiBuilder::new().max_rect(area), add).inner
}

/// A small explanation below a control. `text` is already translated.
pub fn hint(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.add(Label::new(RichText::new(text).size(12.).color(style::SOFT)).wrap())
}

/// Returns true when it was switched.
pub fn toggle(ui: &mut Ui, prefs: &mut Prefs, label: &str, key: &str, fallback: bool) -> bool {
    let mut on = prefs.flag(key, fallback);
    let changed = check(ui, &mut on, tr(label)).changed();
    if changed {
        prefs.set(key, on);
    }
    changed
}

pub fn indented_toggle(
    ui: &mut Ui,
    prefs: &mut Prefs,
    label: &str,
    key: &str,
    fallback: bool,
) -> bool {
    indented(ui, |ui| toggle(ui, prefs, label, key, fallback))
}

/// A drop-down list. The items' text is already translated. Returns true when another item was picked.
pub fn choose<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    items: &[(T, String)],
) -> bool {
    let shown = items
        .iter()
        .find(|(item, _)| item == value)
        .map(|(_, text)| text.as_str())
        .unwrap_or_default();
    let width = CONTROL.min(ui.available_width());
    let mut picked = None;
    ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(shown)
        .truncate()
        .show_ui(ui, |ui| {
            for (item, text) in items {
                if ui.selectable_label(item == value, text).clicked() && item != value {
                    picked = Some(item.clone());
                }
            }
        });
    let changed = picked.is_some();
    if let Some(item) = picked {
        *value = item;
    }
    changed
}

fn choice_row(
    ui: &mut Ui,
    label: &str,
    key: &str,
    index: usize,
    items: Vec<String>,
) -> Option<usize> {
    let mut picked = index;
    let items: Vec<_> = items.into_iter().enumerate().collect();
    row(ui, label, |ui| choose(ui, key, &mut picked, &items)).then_some(picked)
}

/// A row that picks one saved text. The first item stands for anything unknown.
pub fn choice(
    ui: &mut Ui,
    prefs: &mut Prefs,
    label: &str,
    key: &str,
    items: &[(&str, &str)],
) -> bool {
    let index = items
        .iter()
        .position(|(value, _)| *value == prefs.text(key, ""))
        .unwrap_or(0);
    let picked = choice_row(
        ui,
        label,
        key,
        index,
        items.iter().map(|(_, text)| tr(text)).collect(),
    );
    if let Some(index) = picked {
        prefs.set(key, items[index].0);
    }
    picked.is_some()
}

/// A row that picks one saved number. `fallback` stands for anything unknown.
pub fn choice_number(
    ui: &mut Ui,
    prefs: &mut Prefs,
    label: &str,
    key: &str,
    items: &[(i32, &str)],
    fallback: i32,
) {
    let find = |number| items.iter().position(|(value, _)| *value == number);
    let index = find(prefs.int(key, fallback))
        .or_else(|| find(fallback))
        .unwrap_or(0);
    if let Some(index) = choice_row(
        ui,
        label,
        key,
        index,
        items.iter().map(|(_, text)| tr(text)).collect(),
    ) {
        prefs.set(key, items[index].0);
    }
}

pub const CORNERS: [(&str, &str); 4] = [
    ("bottomRight", "Bottom Right"),
    ("bottomLeft", "Bottom Left"),
    ("topRight", "Top Right"),
    ("topLeft", "Top Left"),
];

/// A whole number that can be dragged or typed.
pub fn number(
    ui: &mut Ui,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    speed: f32,
) -> bool {
    ui.add(
        DragValue::new(value)
            .range(range)
            .speed(speed)
            .update_while_editing(false),
    )
    .changed()
}

pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    ui.add(field(ui, value, hint, width))
}

pub fn field<'a>(ui: &Ui, value: &'a mut String, hint: &str, width: f32) -> TextEdit<'a> {
    let margin = Margin::symmetric(8, 4);
    TextEdit::singleline(value)
        .hint_text(RichText::new(hint).color(Color32::from_gray(105)))
        .margin(margin)
        .desired_width(width.min(ui.available_width()) - margin.sum().x)
}

/// A text setting that is saved as it is typed.
pub fn text_row(
    ui: &mut Ui,
    prefs: &mut Prefs,
    label: &str,
    key: &str,
    fallback: &str,
    hint: &str,
) {
    let mut value = prefs.string(key, fallback);
    if row(ui, label, |ui| {
        text_field(ui, &mut value, hint, 340.).changed()
    }) {
        prefs.set(key, value);
    }
}

/// A symbol in the text color.
pub fn symbol(ui: &mut Ui, name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_symbol(ui, name, rect, ui.visuals().text_color());
}

pub fn paint_symbol(ui: &Ui, name: &str, rect: Rect, color: Color32) {
    let pixels = (rect.width() * ui.pixels_per_point()).round().max(1.) as u32;
    let id = Id::new(("settings symbol", name, pixels));
    let saved = ui.data(|data| data.get_temp::<TextureHandle>(id));
    let texture = saved.or_else(|| {
        let image = winshot_resources::icon(name, pixels, [255; 4])?;
        let texture = style::texture(ui.ctx(), name, &image);
        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        ui.painter().image(texture.id(), rect, style::UV, color);
    }
}

/// A button of `side` points around a symbol.
pub fn small_button(ui: &mut Ui, name: &str, tooltip: &str, side: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    let tooltip = tr(tooltip);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), &tooltip));
    let strong = response.hovered() || response.has_focus();
    if strong {
        ui.painter()
            .rect_filled(rect, 5, Color32::from_white_alpha(22));
    }
    let color = if strong { style::TEXT } else { style::SOFT };
    paint_symbol(
        ui,
        name,
        Rect::from_center_size(rect.center(), Vec2::splat((side * 0.66).round())),
        color,
    );
    response.on_hover_text(tooltip)
}

/// A color that opens a picker. Returns true while it changes.
pub fn color_well(
    ui: &mut Ui,
    id: Id,
    color: &mut winshot_canvas::Color,
    name: &str,
    opaque: bool,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(44., 26.), Sense::click());
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::ColorButton, ui.is_enabled(), tr(name)));
    show_color_at(ui.painter(), (*color).into(), rect.shrink(2.));
    let edge = if response.hovered() || response.has_focus() {
        style::TEXT
    } else {
        style::DIVIDER
    };
    ui.painter()
        .rect_stroke(rect, 4, Stroke::new(2_f32, edge), StrokeKind::Inside);

    let before = *color;
    Popup::from_toggle_button_response(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let rgba = [color.r, color.g, color.b, color.a];
            // Gray has no hue of its own, so the picker's last one is kept while the color is the same.
            let kept = ui
                .data(|data| data.get_temp::<Hsva>(id))
                .filter(|c| c.to_srgba_unmultiplied() == rgba);
            let mut hsva = kept.unwrap_or_else(|| Hsva::from_srgba_unmultiplied(rgba));
            let alpha = if opaque {
                Alpha::Opaque
            } else {
                Alpha::OnlyBlend
            };
            if color_picker_hsva_2d(ui, &mut hsva, alpha) {
                let [r, g, b, a] = hsva.to_srgba_unmultiplied();
                *color = winshot_canvas::Color { r, g, b, a };
                ui.data_mut(|data| data.insert_temp(id, hsva));
            }
            ui.horizontal(|ui| {
                ui.label("Hex");
                let field = id.with("hex");
                let shown = if opaque {
                    color.hex()
                } else {
                    color.hex_argb()
                };
                let typed = ui.data(|data| data.get_temp::<String>(field));
                let editing = ui.memory(|memory| memory.has_focus(field));
                let mut text = typed.filter(|_| editing).unwrap_or(shown);
                let edit = TextEdit::singleline(&mut text)
                    .id(field)
                    .font(TextStyle::Monospace)
                    .desired_width(96.);
                if ui.add(edit).changed()
                    && let Some(parsed) = parse_whole_hex(&text, opaque)
                {
                    *color = parsed;
                }
                ui.data_mut(|data| data.insert_temp(field, text));
            });
        });
    *color != before
}

/// Ignores `#RGB`, which every longer color passes through while it is typed.
fn parse_whole_hex(text: &str, opaque: bool) -> Option<winshot_canvas::Color> {
    let digits = text.trim().trim_start_matches('#').len();
    let color = (digits >= 6)
        .then(|| winshot_canvas::Color::parse_hex(text))
        .flatten()?;
    Some(if opaque { color.with_alpha(1.) } else { color })
}

/// An info symbol with a list of tokens and what they mean.
pub fn info(ui: &mut Ui, tooltip: &str, title: &str, subtitle: &str, items: &[(&str, &str)]) {
    let response = small_button(ui, "info.circle", tooltip, 24.);
    Popup::from_toggle_button_response(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(520.);
            ui.strong(tr(title));
            hint(ui, tr(subtitle));
            ui.add_space(6.);
            Grid::new(title)
                .num_columns(2)
                .spacing([16., 4.])
                .show(ui, |ui| {
                    for (token, meaning) in items {
                        ui.add(
                            Label::new(RichText::new(*token).monospace().size(12.))
                                .selectable(true),
                        );
                        ui.add(Label::new(
                            RichText::new(tr(meaning)).size(12.).color(style::SOFT),
                        ));
                        ui.end_row();
                    }
                });
        });
}

/// Shortens a path in the middle to `max` characters.
pub fn shorten(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.into();
    }
    let tail = max.saturating_sub(1) / 2;
    let head = max.saturating_sub(1) - tail;
    chars[..head]
        .iter()
        .chain(&['…'])
        .chain(&chars[chars.len() - tail..])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths_keep_both_ends() {
        assert_eq!(shorten(r"C:\a", 10), r"C:\a");
        assert_eq!(shorten("0123456789", 6), "012…89");
        assert_eq!(shorten("äöüßäöüß", 5), "äö…üß");
        assert_eq!(shorten("abc", 1), "…");
    }

    #[test]
    fn typed_colors_wait_for_all_digits() {
        assert_eq!(parse_whole_hex("#123", true), None);
        assert_eq!(parse_whole_hex("8011zz33", false), None);
        assert_eq!(
            parse_whole_hex("80112233", true),
            Some(winshot_canvas::Color::rgb(0x11, 0x22, 0x33))
        );
        assert_eq!(parse_whole_hex(" #80112233", false).unwrap().a, 0x80);
    }
}
