//! The two-column form the settings panes are made of. Labels are translation keys unless noted.
use super::appearance::emphasis;
use crate::{preferences::Prefs, style};
use egui::color_picker::show_color_at;
use egui::text::LayoutJob;
use egui::*;
use unicode_segmentation::UnicodeSegmentation;
use winshot_resources::tr;

const LABEL: f32 = 180.;
/// Where the right column starts.
const INDENT: f32 = LABEL + 8.;
const ROW: f32 = 22.;

pub fn group(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .stroke(ui.visuals().window_stroke)
        .corner_radius(6)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

pub fn section(ui: &mut Ui, title: &str) {
    section_text(ui, &tr(title));
}

/// `title` is already translated.
pub fn section_text(ui: &mut Ui, title: &str) {
    if ui.min_rect().height() > 20. {
        ui.add_space(14.);
    }
    ui.label(
        RichText::new(title.to_uppercase())
            .font(emphasis(ui, 10.))
            .color(ui.visuals().weak_text_color()),
    );
    ui.add_space(4.);
}

/// Settings uses the Windows accent for the checked state. Label is already translated.
pub fn check(ui: &mut Ui, on: &mut bool, label: impl Into<String>) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 17.;
        ui.spacing_mut().button_padding.y = 0.;
        let checked = *on;
        let accent = ui.visuals().selection.bg_fill;
        let text = ui.visuals().text_color();
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.corner_radius = CornerRadius::same(3);
            if checked {
                state.bg_fill = accent;
            }
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.6_f32, Color32::WHITE);
        }
        ui.checkbox(on, RichText::new(label.into()).color(text))
    })
    .inner
}

/// A right-aligned label and its controls, which wrap within the right column. `label` is already translated.
pub fn row_text<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    // The thumbnail settings have a second, nested label column.
    let label_width = LABEL.min((ui.available_width() - 176.).max(64.));
    let indent = label_width + (INDENT - LABEL);
    let mut job = LayoutJob::simple(
        label.into(),
        FontId::proportional(13.),
        ui.visuals().text_color(),
        label_width,
    );
    job.halign = Align::RIGHT;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let height = galley.size().y.max(ROW);
    let area = ui.available_rect_before_wrap();
    let y = area.top() + (height - galley.size().y) / 2.;
    ui.painter().galley(
        pos2(area.left() + label_width, y),
        galley,
        ui.visuals().text_color(),
    );

    let right = Rect::from_min_size(
        area.min + vec2(indent, 0.),
        vec2((area.width() - indent).max(80.), height),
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
    ui.add(
        Label::new(
            RichText::new(text)
                .size(10.)
                .color(ui.visuals().weak_text_color()),
        )
        .wrap(),
    )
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
    let font = emphasis(ui, 11.);
    let width = ui
        .painter()
        .layout_no_wrap(shown.into(), font.clone(), ui.visuals().text_color())
        .size()
        .x;
    let width = (width + 25.).clamp(46., 270.).min(ui.available_width());
    let mut picked = None;
    ComboBox::from_id_salt(id)
        .width(width)
        .icon(|ui, rect, visuals, _| {
            paint_symbol(ui, "chevron.down", rect, visuals.fg_stroke.color)
        })
        .selected_text(RichText::new(shown).font(font))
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

/// The old repeat buttons, with direct typing and dragging in the value field.
pub fn number(
    ui: &mut Ui,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    step: i32,
    wraps: bool,
) -> bool {
    let before = *value;
    let width = if *range.end() >= 1000 { 60. } else { 40. };
    ui.add_sized(
        [width, ROW],
        DragValue::new(value)
            .range(range.clone())
            .speed(if wraps { 0.1 } else { 100. })
            .update_while_editing(false),
    );
    let (area, _) = ui.allocate_exact_size(vec2(17., 20.), Sense::hover());
    let now = ui.input(|i| i.time);
    for (index, name, icon, delta) in [
        (0, "Increase", "chevron.up", step),
        (1, "Decrease", "chevron.down", -step),
    ] {
        let rect = Rect::from_min_size(area.min + vec2(0., index as f32 * 10.), vec2(17., 10.));
        let id = ui.next_auto_id().with(index);
        let button = ui.interact(rect, id, Sense::click());
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), tr(name)));
        let visuals = ui.style().interact(&button);
        ui.painter().rect_filled(rect, 2, visuals.bg_fill);
        paint_symbol(
            ui,
            icon,
            Rect::from_center_size(rect.center(), Vec2::splat(8.)),
            visuals.fg_stroke.color,
        );
        let mut change = button.clicked() && !ui.input(|i| i.pointer.any_released());
        if button.is_pointer_button_down_on() {
            let next = ui.data(|data| data.get_temp::<f64>(id));
            if next.is_none_or(|deadline| now >= deadline) {
                change = true;
                let delay = if next.is_none() { 0.5 } else { 0.1 };
                ui.data_mut(|data| data.insert_temp(id, now + delay));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            ui.data_mut(|data| data.remove::<f64>(id));
        }
        if change {
            *value = next_value(*value + delta, &range, wraps);
        }
    }
    *value != before
}

fn next_value(next: i32, range: &std::ops::RangeInclusive<i32>, wraps: bool) -> i32 {
    if wraps && next > *range.end() {
        *range.start()
    } else if wraps && next < *range.start() {
        *range.end()
    } else {
        next.clamp(*range.start(), *range.end())
    }
}

pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    ui.add(field(ui, value, hint, width))
}

pub fn field<'a>(ui: &Ui, value: &'a mut String, hint: &str, width: f32) -> TextEdit<'a> {
    let margin = Margin::symmetric(8, 4);
    TextEdit::singleline(value)
        .font(TextStyle::Monospace)
        .hint_text(RichText::new(hint).color(ui.visuals().weak_text_color()))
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
        text_field(ui, &mut value, hint, 360.).changed()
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
            .rect_filled(rect, 5, ui.visuals().widgets.hovered.bg_fill);
    }
    let color = if strong {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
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
    let (rect, response) = ui.allocate_exact_size(vec2(44., 32.), Sense::click());
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::ColorButton, ui.is_enabled(), tr(name)));
    ui.painter()
        .rect_filled(rect, 4, ui.style().interact(&response).bg_fill);
    let swatch = rect.shrink(5.);
    if color.a == 255 {
        ui.painter().rect_filled(swatch, 2, Color32::from(*color));
    } else {
        show_color_at(ui.painter(), (*color).into(), swatch);
    }
    let edge = if response.hovered() || response.has_focus() {
        ui.visuals().text_color()
    } else {
        ui.visuals().window_stroke.color
    };
    ui.painter()
        .rect_stroke(swatch, 2, Stroke::new(1_f32, edge), StrokeKind::Inside);

    let before = *color;
    Popup::from_toggle_button_response(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.strong(tr(name));
            let mut channels = vec![
                (&mut color.r, "Red"),
                (&mut color.g, "Green"),
                (&mut color.b, "Blue"),
            ];
            if !opaque {
                channels.push((&mut color.a, "Opacity"));
            }
            for (channel, label) in channels {
                ui.horizontal(|ui| {
                    let mut value = f64::from(*channel);
                    if crate::style::slider(ui, &mut value, 0. ..=255., 1.).changed() {
                        *channel = value as u8;
                    }
                    ui.add(DragValue::new(channel));
                    ui.label(tr(label));
                });
            }
            ui.horizontal(|ui| {
                ui.label(tr("Hex"));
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
    let response = small_button(ui, "info.circle", tooltip, 16.);
    let hover = response.id.with("info hovered");
    let entered = ui.data_mut(|data| {
        let was = data.get_temp::<bool>(hover).unwrap_or(false);
        data.insert_temp(hover, response.hovered());
        response.hovered() && !was
    });
    if (entered || response.clicked()) && !Popup::is_any_open(ui.ctx()) {
        Popup::open_id(ui.ctx(), Popup::default_response_id(&response));
    }
    Popup::from_response(&response)
        .open_memory(None)
        .align(RectAlign::TOP)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(520.);
            ui.strong(tr(title));
            hint(ui, tr(subtitle));
            ui.add_space(6.);
            Grid::new(title)
                .num_columns(2)
                .max_col_width(250.)
                .spacing([16., 4.])
                .show(ui, |ui| {
                    for (token, meaning) in items {
                        ui.add(
                            Label::new(RichText::new(*token).monospace().size(11.))
                                .selectable(true)
                                .wrap(),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(tr(meaning))
                                    .size(11.)
                                    .color(ui.visuals().weak_text_color()),
                            )
                            .wrap(),
                        );
                        ui.end_row();
                    }
                });
        });
}

/// Keep the drive and filename visible without splitting a Windows text element.
pub fn shorten(ui: &Ui, text: &str, width: f32, size: f32) -> String {
    truncate_middle(text, |candidate| {
        ui.painter()
            .layout_no_wrap(
                candidate.to_owned(),
                FontId::proportional(size),
                ui.visuals().text_color(),
            )
            .size()
            .x
            <= width
    })
}

pub(crate) fn truncate_middle(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.into();
    }
    let boundaries: Vec<_> = text
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect();
    let total = boundaries.len() - 1;
    let mut result = "…".to_owned();
    let (mut low, mut high) = (0, total.saturating_sub(1));
    while low < high {
        let count = (low + high).div_ceil(2);
        let head = &text[..boundaries[count.div_ceil(2)]];
        let tail = &text[boundaries[total - count / 2]..];
        let candidate = format!("{head}…{tail}");
        if fits(&candidate) {
            result = candidate;
            low = count;
        } else {
            high = count - 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_buttons_wrap_the_thumbnail_and_history_but_clamp_scroll_height() {
        assert_eq!(next_value(61, &(0..=60), true), 0);
        assert_eq!(next_value(-1, &(0..=50), true), 50);
        assert_eq!(next_value(105_000, &(0..=100_000), false), 100_000);
    }

    #[test]
    fn long_paths_keep_both_ends() {
        let shorten = |s: &str, max| truncate_middle(s, |text| text.graphemes(true).count() <= max);
        assert_eq!(shorten(r"C:\a", 10), r"C:\a");
        assert_eq!(shorten("0123456789", 6), "012…89");
        assert_eq!(shorten("äöüßäöüß", 5), "äö…üß");
        assert_eq!(shorten("abc", 1), "…");
        assert_eq!(shorten("e\u{301}2345", 3), "e\u{301}…5");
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
