//! The color, font, emoji, scale and redaction pickers that open from the toolbar.

use egui::text::{CCursor, CCursorRange};
use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Id, Key, Mesh, Popup, PopupCloseBehavior, Rect, RectAlign, Response,
    RichText as Label, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};

use crate::Canvas;
use crate::color::Color;
use crate::emoji;
use crate::icons::{cached_texture, paint_icon};
use crate::measure::{MeasureCalibration, MeasureUnit, parse_length};
use crate::model::Tool;
use crate::settings::{Settings, Theme};
use crate::text::{font_families, font_sample};
use crate::widgets::paint_checkers;

/// What a color picker changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Ink,
    Outline,
    LoupeRing,
    TextBackground,
    TextOutline,
    TextStroke,
}

#[derive(Default)]
pub(crate) struct Popovers {
    /// Hue, saturation and value of the last picked color. Black and grey would forget the hue.
    hsv: [f64; 3],
    hsv_color: Option<Color>,
    hex: String,
    hex_target: Option<Target>,
    slot: usize,
    fonts: Option<Vec<String>>,
    emoji_tab: usize,
    emoji_query: String,
    length: String,
    length_error: bool,
    /// The next ruler line is the reference for the scale.
    pub awaiting_reference: bool,
    /// Open the scale popover as soon as its button is on screen.
    pub open_scale: bool,
}

const SLOTS: usize = 7;
const COLUMNS: usize = 6;
const PALETTE: [Color; 12] = [
    Color::RED,
    Color::ORANGE,
    Color::YELLOW,
    Color::GREEN,
    Color::BLUE,
    Color::PURPLE,
    Color::PINK,
    Color::WHITE,
    Color::rgb(170, 170, 170),
    Color::rgb(128, 128, 128),
    Color::rgb(85, 85, 85),
    Color::BLACK,
];

/// Open a host picker with the same position, theme and dismissal as the built-in pickers.
pub fn popover<R>(theme: Theme, button: &Response, padding: f32, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let frame = Frame::new()
        .fill(theme.background.into())
        .stroke(Stroke::new(1.0_f32, Color32::from(theme.icon.with_alpha(0.15))))
        .corner_radius(CornerRadius::same(8))
        .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(90) })
        .inner_margin(padding);
    let shown = Popup::from_toggle_button_response(button)
        .align(RectAlign::TOP)
        .align_alternatives(&[RectAlign::BOTTOM, RectAlign::TOP_START, RectAlign::TOP_END, RectAlign::BOTTOM_START])
        .gap(8.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .frame(frame)
        .show(|ui| {
            let light = theme.background.luma() > 0.5;
            let mut visuals = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
            visuals.override_text_color = Some(theme.icon.with_alpha(0.85).into());
            visuals.selection.bg_fill = theme.accent.with_alpha(0.6).into();
            ui.style_mut().visuals = visuals;
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            content(ui)
        });
    if shown.is_some() {
        // The host handles Escape after drawing the toolbar. Dismissing the
        // picker must not simultaneously dismiss the window beneath it.
        button.ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    }
    shown.map(|r| r.inner)
}

fn close(ui: &Ui) {
    Popup::close_all(ui.ctx());
}

impl Canvas {
    pub(crate) fn color_popover(&mut self, button: &Response, target: Target) {
        let theme = self.config.theme;
        let visible = popover(theme, button, 0.0, |ui| self.color_picker(ui, target)).is_some();
        if !visible && self.popovers.hex_target == Some(target) {
            // A click outside the popup can unload it before TextEdit reports a blur.
            self.commit_hex(target);
        }
    }

    fn target_color(&self, target: Target) -> Color {
        let s = &self.settings;
        let selected = self.selected().and_then(|a| a.outline_color);
        match target {
            Target::Ink => s.color,
            Target::Outline => selected.unwrap_or(s.outline_color),
            Target::LoupeRing => selected.unwrap_or(s.loupe_outline_color),
            Target::TextBackground => s.text_background,
            Target::TextOutline => s.text_outline_color,
            Target::TextStroke => s.text_stroke_color,
        }
    }

    fn pick(&mut self, target: Target, color: Color) {
        let s = &mut self.settings;
        let slots = &mut s.custom_colors;
        slots.resize(SLOTS, "#00FFFFFF".into());
        slots[self.popovers.slot] = color.with_alpha(1.0).hex_argb();
        match target {
            Target::Ink => {
                return self.apply_color(color, None);
            }
            Target::Outline => {
                s.outline_color = color;
                return self.style_selected("outline color", |a| {
                    a.outline_color = Some(color);
                    if matches!(a.tool, Tool::Rectangle | Tool::Ellipse) {
                        a.line_style = crate::LineStyle::Solid;
                    }
                });
            }
            Target::LoupeRing => {
                (s.loupe_outline_color, s.loupe_outline_enabled) = (color, true);
                return self.style_selected("outline color", |a| {
                    (a.outline_color, a.loupe_outline) = (Some(color), true);
                });
            }
            Target::TextBackground => s.text_background = color,
            Target::TextOutline => s.text_outline_color = color,
            Target::TextStroke => s.text_stroke_color = color,
        }
        self.restyle_text_box();
    }

    fn commit_hex(&mut self, target: Target) {
        let value = self.popovers.hex.trim();
        let digits = value.strip_prefix('#').unwrap_or(value);
        if digits.len() == 6
            && digits.bytes().all(|c| c.is_ascii_hexdigit())
            && let Some(color) = Color::parse_hex(digits)
            && color != self.target_color(target).with_alpha(1.0)
        {
            self.pick(target, color);
        }
        self.popovers.hex = self.target_color(target).hex();
        self.popovers.hex_target = None;
    }

    fn color_picker(&mut self, ui: &mut Ui, target: Target) {
        const SWATCH: f32 = 24.0;
        const PAD: f32 = 6.0;
        const SLOT: f32 = 20.0;
        let theme = self.config.theme;
        let icon = |alpha| Color32::from(theme.icon.with_alpha(alpha));
        let presets: Vec<Color> = self.settings.preset_colors.as_ref().map_or_else(
            || PALETTE.to_vec(),
            |list| list.iter().filter_map(|c| Color::parse_hex(c)).take(24).collect(),
        );
        let width = COLUMNS as f32 * (SWATCH + PAD) + PAD;
        let rows = presets.len().div_ceil(COLUMNS) as f32;
        let presets_height = if rows > 0.0 { PAD + rows * (SWATCH + PAD) } else { 0.0 };
        let height = PAD + presets_height + SLOT + PAD + 12.0 + PAD + 140.0 + PAD + 16.0 + PAD + 22.0 + PAD;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter().clone();

        let color = self.target_color(target);
        let opacity = self.settings.opacity;
        let solid = color.with_alpha(1.0);
        if self.popovers.hsv_color != Some(solid) {
            self.popovers.hsv = solid.hsv();
            self.popovers.hsv_color = Some(solid);
        }
        let mut picked = None;

        let mut y = area.top() + PAD;
        for (i, preset) in presets.iter().enumerate() {
            let min = pos2(
                area.left() + PAD + (i % COLUMNS) as f32 * (SWATCH + PAD),
                y + (i / COLUMNS) as f32 * (SWATCH + PAD),
            );
            let r = Rect::from_min_size(min, Vec2::splat(SWATCH));
            painter.rect_filled(r, 4.0, *preset);
            if preset.close_to(solid, 2) {
                painter.rect_stroke(r.expand(1.0), 5.0, Stroke::new(2.0_f32, icon(1.0)), StrokeKind::Middle);
            }
            if ui.interact(r, ui.id().with(("preset", i)), Sense::click()).on_hover_text(preset.hex()).clicked() {
                picked = Some(*preset);
            }
        }
        y += presets_height;

        let left = area.center().x - (SLOTS as f32 * (SLOT + PAD) - PAD) / 2.0;
        for i in 0..SLOTS {
            let center = pos2(left + i as f32 * (SLOT + PAD) + SLOT / 2.0, y + SLOT / 2.0);
            let saved = self.settings.custom_colors.get(i).and_then(|c| Color::parse_hex(c)).filter(|c| c.a > 0);
            let chosen = self.popovers.slot == i;
            match saved {
                Some(c) => {
                    painter.circle_filled(center, 10.0, c);
                    if chosen {
                        painter.circle_stroke(center, 12.0, Stroke::new(2.0_f32, icon(1.0)));
                    }
                }
                None if chosen => {
                    painter.circle_stroke(center, 9.0, Stroke::new(2.0_f32, icon(0.5)));
                }
                None => {
                    let dot = |i: i32| center + Vec2::angled(i as f32 * std::f32::consts::TAU / 40.0) * 9.0;
                    let ring: Vec<_> = (0..=40).map(dot).collect();
                    painter.extend(Shape::dashed_line(&ring, Stroke::new(1.0_f32, icon(0.3)), 3.0, 3.0));
                }
            }
            let r = Rect::from_center_size(center, Vec2::splat(SLOT));
            if ui.interact(r, ui.id().with(("slot", i)), Sense::click()).clicked() {
                self.popovers.slot = i;
                picked = saved.or(picked);
            }
        }
        y += SLOT + PAD;

        let row =
            |y: f32, height: f32| Rect::from_min_size(pos2(area.left() + PAD, y), vec2(width - 2.0 * PAD, height));
        let drag = |ui: &Ui, r: Rect, name: &str| {
            let response = ui.interact(r, ui.id().with(name), Sense::click_and_drag());
            let p = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on())?;
            let t = (p - r.min) / r.size();
            Some((t.x.clamp(0.0, 1.0) as f64, t.y.clamp(0.0, 1.0) as f64))
        };
        let thumb = |r: Rect, t: f64| {
            let r = Rect::from_center_size(
                pos2(r.left() + r.width() * t as f32, r.center().y),
                vec2(8.0, r.height() + 4.0),
            );
            painter.rect(r, 3.0, icon(1.0), Stroke::new(1.0_f32, Color32::from_black_alpha(77)), StrokeKind::Middle);
        };

        let r = row(y, 12.0);
        paint_checkers(&painter, r, 6.0);
        gradient(&painter, r, solid.with_alpha(0.0), solid);
        painter.rect_stroke(r, 0.0, Stroke::new(0.5_f32, icon(0.3)), StrokeKind::Middle);
        let percent = format!("{}%", (opacity * 100.0).round());
        let ink_on_bar = Color32::from(if opacity > 0.5 { solid.contrast(0.6) } else { Color::BLACK });
        painter.text(
            r.right_center() - vec2(10.0, 0.0),
            Align2::RIGHT_CENTER,
            percent,
            FontId::monospace(8.0),
            ink_on_bar,
        );
        thumb(r, opacity);
        if let Some((t, _)) = drag(ui, r, "opacity") {
            self.apply_color(self.settings.color, Some(t.max(0.05)));
        }
        y += 12.0 + PAD;

        let [h, s, v] = self.popovers.hsv;
        let r = row(y, 140.0);
        painter.add(hue_field(r, v));
        let at = pos2(r.left() + r.width() * h as f32, r.top() + r.height() * (1.0 - s) as f32);
        painter.circle_stroke(at, 5.0, Stroke::new(1.0_f32, Color32::from_black_alpha(153)));
        painter.circle_stroke(at, 4.0, Stroke::new(1.5_f32, Color32::WHITE));
        let mut hsv = [h, s, v];
        if let Some((x, y)) = drag(ui, r, "hue") {
            // The right edge is red again, which is hue 0; stay just before it so the marker does not jump.
            (hsv[0], hsv[1]) = (x.min(0.9999), 1.0 - y);
        }
        y += 140.0 + PAD;
        let r = row(y, 16.0);
        gradient(&painter, r, Color::BLACK, Color::from_hsv(h, s, 1.0));
        thumb(r, v);
        if let Some((x, _)) = drag(ui, r, "value") {
            hsv[2] = x;
        }
        if hsv != [h, s, v] {
            let color = Color::from_hsv(hsv[0], hsv[1], hsv[2]);
            (self.popovers.hsv, self.popovers.hsv_color) = (hsv, Some(color));
            picked = Some(color);
        }
        y += 16.0 + PAD;

        let r = row(y, 22.0);
        painter.circle(r.min + vec2(11.0, 11.0), 6.0, solid.with_alpha(opacity), Stroke::new(1.0_f32, icon(0.3)));
        let field = Rect::from_min_max(r.min + vec2(24.0, 0.0), r.max);
        painter.rect_filled(field, 4.0, icon(0.12));
        let id = ui.id().with("hex");
        let editing = ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
        let cancel = editing && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        if !editing || cancel {
            self.popovers.hex = solid.hex();
        }
        let edit = TextEdit::singleline(&mut self.popovers.hex).id(id).font(FontId::monospace(11.0)).frame(false);
        let response = ui.put(field.shrink2(vec2(6.0, 3.0)), edit.hint_text("#RRGGBB"));
        if (response.gained_focus() || response.clicked())
            && let Some(mut state) = TextEdit::load_state(ui.ctx(), id)
        {
            let end = CCursor::new(self.popovers.hex.chars().count());
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), end)));
            state.store(ui.ctx(), id);
        }
        if cancel {
            self.popovers.hex_target = None;
            response.surrender_focus();
        } else if response.lost_focus() {
            self.commit_hex(target);
        } else if response.has_focus() {
            self.popovers.hex_target = Some(target);
        }

        if let Some(color) = picked {
            self.pick(target, color);
        }
    }

    pub(crate) fn font_popover(&mut self, button: &Response) {
        let theme = self.config.theme;
        let system = self.translate("System (Segoe UI Variable)");
        let current = self.settings.text_font_family.clone();
        let mut picked = None;
        popover(theme, button, 4.0, |ui| {
            let fonts = self.popovers.fonts.get_or_insert_with(|| {
                const POPULAR: [&str; 10] = [
                    "Segoe UI",
                    "Arial",
                    "Calibri",
                    "Georgia",
                    "Times New Roman",
                    "Courier New",
                    "Consolas",
                    "Verdana",
                    "Trebuchet MS",
                    "Comic Sans MS",
                ];
                let all = font_families();
                let popular = POPULAR.iter().filter(|p| all.iter().any(|f| f == *p)).map(|p| p.to_string());
                let rest = all.iter().filter(|f| !POPULAR.contains(&f.as_str()) && !f.starts_with('@')).cloned();
                std::iter::once("System".to_owned()).chain(popular).chain(rest).collect()
            });
            const ROW: f32 = 26.0;
            ui.set_width(220.0);
            ScrollArea::vertical().max_height(350.0).auto_shrink([false, false]).show_rows(
                ui,
                ROW,
                fonts.len(),
                |ui, range| {
                    for name in &fonts[range] {
                        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                        let on = *name == current;
                        if on || response.hovered() {
                            let fill = if on { theme.accent.with_alpha(0.35) } else { theme.icon.with_alpha(0.1) };
                            ui.painter().rect_filled(r.shrink2(vec2(2.0, 1.0)), 4.0, fill);
                        }
                        let ppp = ui.ctx().pixels_per_point() as f64;
                        // Each name in its own font, drawn once.
                        let texture = cached_texture(ui.ctx(), &format!("font {name}"), (ppp * 16.0) as u32, || {
                            let (label, family) =
                                if name == "System" { (&system, None) } else { (name, Some(name.as_str())) };
                            let image = font_sample(label, family, 13.0, Color::WHITE, ppp);
                            egui::ColorImage::from_rgba_unmultiplied(
                                [image.width() as usize, image.height() as usize],
                                image.image(),
                            )
                        });
                        let size = texture.size_vec2() / ppp as f32;
                        let at = Rect::from_min_size(pos2(r.left() + 10.0, r.center().y - size.y / 2.0), size);
                        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        painter.image(texture.id(), at, uv, theme.icon.with_alpha(if on { 1.0 } else { 0.85 }).into());
                        if response.clicked() {
                            picked = Some(name.clone());
                            close(ui);
                        }
                    }
                },
            );
        });
        if let Some(name) = picked {
            self.set_text_family(&name);
        }
    }

    pub(crate) fn emoji_popover(&mut self, button: &Response) {
        const COLS: usize = 8;
        const CELL: f32 = 32.0;
        let theme = self.config.theme;
        let (hint, all) = (self.translate("Search emoji"), self.translate("All"));
        let mut picked: Option<String> = None;
        popover(theme, button, 8.0, |ui| {
            let state = &mut self.popovers;
            ui.set_width(COLS as f32 * CELL);
            let field = TextEdit::singleline(&mut state.emoji_query).hint_text(hint).desired_width(f32::INFINITY);
            let search = ui.add(field);
            let first = ui.memory(|m| m.focused().is_none());
            if first {
                search.request_focus();
            }
            ui.add_space(6.0);
            let searching = !state.emoji_query.trim().is_empty();
            let (tabs, _) = ui.allocate_exact_size(vec2(COLS as f32 * CELL, 30.0), Sense::hover());
            let count = emoji::CATEGORIES.len() + 1;
            let width = tabs.width() / count as f32;
            for i in 0..count {
                let r = Rect::from_min_size(tabs.min + vec2(i as f32 * width, 0.0), vec2(width, 30.0)).shrink(2.0);
                let response = ui.interact(r, ui.id().with(("tab", i)), Sense::click());
                if response.clicked() {
                    state.emoji_tab = i;
                    state.emoji_query.clear();
                }
                if !searching && state.emoji_tab == i {
                    ui.painter().rect_filled(r, 5.0, theme.accent.with_alpha(0.35));
                } else if response.hovered() {
                    ui.painter().rect_filled(r, 5.0, theme.icon.with_alpha(0.1));
                }
                match emoji::CATEGORIES.get(i) {
                    Some(list) => {
                        let at = Rect::from_center_size(r.center(), Vec2::splat(20.0));
                        emoji::paint(ui.painter(), list[0], at, Color32::WHITE);
                    }
                    None => {
                        let ink = Color32::from(theme.icon);
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, &all, FontId::proportional(12.0), ink);
                    }
                }
            }
            ui.add_space(4.0);
            let list: Vec<&str> = if searching {
                emoji::search(&state.emoji_query)
            } else {
                match emoji::CATEGORIES.get(state.emoji_tab) {
                    Some(list) => list.to_vec(),
                    None => emoji::all().iter().map(|e| e.text.as_str()).collect(),
                }
            };
            if searching && ui.input(|i| i.key_pressed(Key::Enter)) {
                picked = list.first().map(|e| e.to_string());
            }
            let rows = list.len().div_ceil(COLS).max(1);
            let scroll = ScrollArea::vertical().id_salt((state.emoji_tab, searching)).max_height(7.0 * CELL);
            scroll.auto_shrink([false, true]).show_rows(ui, CELL, rows, |ui, range| {
                for row in range {
                    let (line, _) = ui.allocate_exact_size(vec2(COLS as f32 * CELL, CELL), Sense::hover());
                    for (i, symbol) in list.iter().skip(row * COLS).take(COLS).enumerate() {
                        let r = Rect::from_min_size(line.min + vec2(i as f32 * CELL, 0.0), Vec2::splat(CELL));
                        let response = ui.interact(r, ui.id().with((row, i)), Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(r, 5.0, theme.icon.with_alpha(0.12));
                        }
                        emoji::paint(ui.painter(), symbol, r.shrink(3.0), Color32::WHITE);
                        if response.clicked() {
                            picked = Some(symbol.to_string());
                        }
                    }
                }
            });
            if picked.is_some() {
                close(ui);
            }
        });
        if let Some(symbol) = picked {
            self.set_stamp_emoji(&symbol);
        }
    }

    pub(crate) fn scale_popover(&mut self, button: &Response) {
        let id = Popup::default_response_id(button);
        if std::mem::take(&mut self.popovers.open_scale) {
            Popup::open_id(&button.ctx, id);
        }
        if button.clicked() || !Popup::is_id_open(&button.ctx, id) {
            let line = self.selected().filter(|a| a.tool == Tool::Measure).map(|a| (a.end - a.start).len());
            self.popovers.length = self.doc.calibration.zip(line).map_or(String::new(), |(c, l)| c.format(l));
            self.popovers.length_error = false;
        }
        let theme = self.config.theme;
        popover(theme, button, 14.0, |ui| {
            ui.set_width(302.0);
            ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
            self.scale_form(ui, id);
        });
    }

    fn scale_form(&mut self, ui: &mut Ui, id: Id) {
        let theme = self.config.theme;
        let small = |text: String| Label::new(text).size(11.5);
        let reference = self.selected().filter(|a| a.tool == Tool::Measure).map(|a| (a.end - a.start).len());
        let current = self.doc.calibration;
        let mut next: Option<Option<MeasureCalibration>> = None;
        ui.label(Label::new(self.translate("Measure Scale")).size(13.0).strong());
        if let Some(length) = reference.filter(|l| *l >= 1.0) {
            let pixels = (length * self.scale).round();
            let text = self.translate("This line is %d px long. How long is it in real life?");
            ui.label(small(text.replace("%d", &pixels.to_string())));
            let hint = self.translate("e.g. 90 mm or 3 1/2 in");
            let mut apply = false;
            ui.horizontal(|ui| {
                let field = TextEdit::singleline(&mut self.popovers.length).id(id.with("length")).hint_text(hint);
                let response = ui.add(field.desired_width(165.0));
                if ui.memory(|m| m.focused().is_none()) && self.popovers.length.is_empty() {
                    response.request_focus();
                }
                if response.changed() {
                    self.popovers.length_error = false;
                    if let Some((_, unit)) = parse_length(&self.popovers.length, self.settings.measure_scale_unit) {
                        self.settings.measure_scale_unit = unit;
                    }
                }
                apply = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                unit_menu(ui, "reference unit", &mut self.settings.measure_scale_unit, |t| {
                    self.config.translate.as_ref().map_or_else(|| t.to_owned(), |f| f(t))
                });
            });
            if self.popovers.length_error {
                let text = self.translate("Enter a length, like 90 mm, 3.5 in or 3 1/2 in.");
                ui.label(small(text).color(Color32::from(Color::RED)));
            }
            if ui.button(self.translate("Set Scale")).clicked() || apply {
                let parsed = parse_length(&self.popovers.length, self.settings.measure_scale_unit);
                match parsed.and_then(|l| MeasureCalibration::from_reference(length, l)) {
                    Some(c) => next = Some(Some(c)),
                    None => self.popovers.length_error = true,
                }
            }
        } else {
            let text = "Draw or select a measure line along something whose length you know, then enter that length.";
            ui.label(small(self.translate(text)));
            if ui.button(self.translate("Draw Reference Line")).clicked() {
                self.set_tool(Tool::Measure);
                self.select(&[]);
                self.popovers.awaiting_reference = true;
                close(ui);
            }
        }
        if let Some(c) = current {
            ui.separator();
            let per_unit = c.points_per_unit * self.scale;
            let digits = if per_unit >= 100.0 {
                0
            } else if per_unit >= 10.0 {
                1
            } else {
                2
            };
            let text = self.translate("Current scale: 1 %@ = %@ px");
            ui.label(small(text.replacen("%@", c.unit.symbol(), 1).replacen("%@", &format!("{per_unit:.digits$}"), 1)));
            let mut unit = c.unit;
            ui.horizontal(|ui| {
                ui.label(small(self.translate("Show lengths in")));
                unit_menu(ui, "shown unit", &mut unit, |t| self.translate(t));
            });
            if unit != c.unit {
                self.settings.measure_scale_unit = unit;
                next = Some(Some(c.converted(unit)));
            }
            if ui.button(self.translate("Remove Scale")).clicked() {
                next = Some(None);
            }
        }
        let note = "Real-world lengths are estimates. They are only reliable for things in the same plane as the reference line.";
        ui.label(Label::new(self.translate(note)).size(10.0).color(Color32::from(theme.icon.with_alpha(0.55))));
        if let Some(calibration) = next {
            self.set_calibration(calibration);
            close(ui);
        }
    }

    /// The scale of the ruler, or `None` for pixels.
    pub fn calibration(&self) -> Option<MeasureCalibration> {
        self.doc.calibration
    }

    /// Restores the document-wide scale when loading a project. Each saved
    /// ruler already carries its own calibration, so no undo step is needed.
    pub fn restore_calibration(&mut self, value: Option<MeasureCalibration>) {
        self.doc.calibration = value;
    }

    /// Gives every ruler line real-world lengths. One undo step.
    pub fn set_calibration(&mut self, calibration: Option<MeasureCalibration>) {
        if calibration == self.doc.calibration {
            return;
        }
        self.history.checkpoint(&mut self.doc);
        self.doc.calibration = calibration;
        for a in self.doc.annotations.iter_mut().filter(|a| a.tool == Tool::Measure) {
            std::sync::Arc::make_mut(a).calibration = calibration;
        }
    }

    pub(crate) fn redact_types_popover(&mut self, button: &Response) {
        let theme = self.config.theme;
        popover(theme, button, 6.0, |ui| {
            for (key, name) in Settings::REDACT_TYPES {
                let enabled = &self.settings.enabled_redact_types;
                let on = enabled.as_ref().is_none_or(|list| list.iter().any(|k| k == key));
                let (r, response) = ui.allocate_exact_size(vec2(180.0, 24.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(r, 4.0, theme.icon.with_alpha(0.1));
                }
                if on {
                    let at = Rect::from_center_size(r.left_center() + vec2(12.0, 0.0), Vec2::splat(11.0));
                    paint_icon(ui.painter(), "check", at, theme.accent.into());
                }
                let at = r.left_center() + vec2(26.0, 0.0);
                let name = self.translate(name);
                ui.painter().text(at, Align2::LEFT_CENTER, name, FontId::proportional(12.0), theme.icon.into());
                if response.clicked() {
                    let all = || Settings::REDACT_TYPES.iter().map(|(k, _)| k.to_string()).collect();
                    let list = self.settings.enabled_redact_types.get_or_insert_with(all);
                    if on { list.retain(|k| k != key) } else { list.push(key.to_owned()) }
                }
            }
        });
    }
}

fn unit_menu(ui: &mut Ui, id: &str, unit: &mut MeasureUnit, translate: impl Fn(&str) -> String) {
    egui::ComboBox::from_id_salt(id).selected_text(translate(unit.title())).show_ui(ui, |ui| {
        for choice in MeasureUnit::ALL {
            ui.selectable_value(unit, choice, translate(choice.title()));
        }
    });
}

fn gradient(painter: &egui::Painter, r: Rect, from: Color, to: Color) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(r.left_top(), from.into());
    mesh.colored_vertex(r.left_bottom(), from.into());
    mesh.colored_vertex(r.right_top(), to.into());
    mesh.colored_vertex(r.right_bottom(), to.into());
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

/// Hue across and saturation up, in a grid fine enough that its triangles do not show.
fn hue_field(r: Rect, value: f64) -> Mesh {
    const COLUMNS: u32 = 24;
    const ROWS: u32 = 14;
    let mut mesh = Mesh::default();
    for y in 0..=ROWS {
        for x in 0..=COLUMNS {
            let (u, v) = (x as f32 / COLUMNS as f32, y as f32 / ROWS as f32);
            let color = Color::from_hsv(u as f64, 1.0 - v as f64, value);
            mesh.colored_vertex(r.min + vec2(u, v) * r.size(), color.into());
            if x < COLUMNS && y < ROWS {
                let i = y * (COLUMNS + 1) + x;
                mesh.add_triangle(i, i + 1, i + COLUMNS + 1);
                mesh.add_triangle(i + 1, i + COLUMNS + 1, i + COLUMNS + 2);
            }
        }
    }
    mesh
}
