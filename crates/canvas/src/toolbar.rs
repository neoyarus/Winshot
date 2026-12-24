//! The tool strip and, next to it, the row of options for the current tool or the selected annotation.

use egui::{
    Align2, Color32, Key, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2,
    vec2,
};

use crate::color::Color;
use crate::emoji;
use crate::icons::paint_icon;
use crate::model::*;
use crate::popovers::Target;
use crate::widgets::{CORNER, ROW_HEIGHT, Row, STRIP_PADDING, STRIP_SPACING, Segment, strip_button, strip_button_with};
use crate::{Canvas, CanvasEvent, RedactKind};

pub use crate::widgets::BUTTON_SIZE;

/// Height of the tool strip.
pub const STRIP_HEIGHT: f32 = BUTTON_SIZE + 2.0 * STRIP_PADDING;
/// Height of the options row.
pub const OPTIONS_HEIGHT: f32 = ROW_HEIGHT;
const GAP: f32 = 2.0;
const PADDING: f32 = 8.0;

/// Widths measured by the last layout.
#[derive(Default)]
pub(crate) struct ToolbarState {
    strip: f32,
    options: f32,
    pub(crate) custom_options: bool,
    pub(crate) selection_move: bool,
    auto_redact: bool,
}

fn tool_look(tool: Tool) -> (&'static str, &'static str) {
    match tool {
        Tool::Select => ("cursor", "Select & Move"),
        Tool::Pencil => ("scribble", "Pencil (Draw)"),
        Tool::Line => ("_line", "Line"),
        Tool::Arrow => ("arrow-up-right", "Arrow"),
        Tool::Rectangle => ("_rect", "Rectangle"),
        Tool::FilledRectangle => ("rectangle-fill", "Filled Rectangle"),
        Tool::Ellipse => ("_oval", "Ellipse"),
        Tool::Marker => ("highlighter", "Marker"),
        Tool::Text => ("text-aa", "Text"),
        Tool::Number => ("number-circle-one-fill", "Number"),
        Tool::Pixelate | Tool::Blur => ("checkerboard", "Censor (Pixelate / Blur / Solid)"),
        Tool::Measure => ("ruler", "Measure"),
        Tool::Loupe => ("magnifying-glass", "Magnify (Loupe)"),
        Tool::TranslateOverlay => ("translate", "Translate"),
        Tool::Crop => ("crop", "Crop"),
        Tool::ColorSampler => ("eyedropper", "Color Picker"),
        Tool::Stamp => ("smiley", "Stamp / Emoji"),
        Tool::Highlight => ("sun", "Highlight (Spotlight)"),
    }
}

fn px(value: f64) -> String {
    format!("{}px", value as i64)
}

impl Canvas {
    /// Shows the tool strip and the options row.
    pub fn toolbar(&mut self, ui: &mut Ui) -> Response {
        self.toolbar_with(ui, |_, _| {})
    }

    /// Shows the toolbar with more buttons at the end of the strip.
    ///
    /// Use [`crate::strip_button`] for them, so they match. The closure also gets the canvas.
    pub fn toolbar_with(&mut self, ui: &mut Ui, extra: impl FnOnce(&mut Canvas, &mut Ui)) -> Response {
        self.show_toolbar(ui, extra, None::<(f32, fn(&mut Ui))>)
    }

    /// Replace the current tool's options with a host-supplied row (for example,
    /// Beautify). The row is laid out left to right, with the normal background,
    /// padding and height. Pass zero for a content-sized minimum width.
    pub fn toolbar_with_options(
        &mut self,
        ui: &mut Ui,
        extra: impl FnOnce(&mut Canvas, &mut Ui),
        width: f32,
        row: impl FnOnce(&mut Ui),
    ) -> Response {
        self.show_toolbar(ui, extra, Some((width, row)))
    }

    fn show_toolbar(
        &mut self,
        ui: &mut Ui,
        extra: impl FnOnce(&mut Canvas, &mut Ui),
        custom: Option<(f32, impl FnOnce(&mut Ui))>,
    ) -> Response {
        self.track_press(ui.ctx());
        let before = (self.toolbar.strip, self.toolbar.options, self.toolbar.custom_options);
        self.toolbar.custom_options = custom.is_some();
        let options = self.toolbar.custom_options || self.has_options();
        let mut size = self.toolbar_size();
        if let Some((width, _)) = &custom {
            size.x = size.x.max(*width);
        }
        let (area, response) = ui.allocate_exact_size(size, Sense::hover());
        let width = area.width();
        let above = self.config.options_above && options;
        let strip_top = area.top() + if above { OPTIONS_HEIGHT + GAP } else { 0.0 };
        let options_top = if above { area.top() } else { area.top() + STRIP_HEIGHT + GAP };
        let strip_left = area.left() + (width - self.toolbar.strip) / 2.0;
        self.toolbar.strip = self.strip(ui, pos2(strip_left, strip_top), extra);
        self.toolbar.options = 0.0;
        if let Some((minimum, row)) = custom {
            let at = pos2(area.left(), options_top);
            let bounds = Rect::from_min_size(at, vec2(width, OPTIONS_HEIGHT));
            let background = self.background(ui, bounds, "options");
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            let room = bounds.shrink2(vec2(PADDING, 0.0));
            let mut child = ui.new_child(UiBuilder::new().id_salt("custom options").max_rect(room).layout(layout));
            row(&mut child);
            let used = (child.min_rect().width() + 2.0 * PADDING).ceil().max(minimum);
            self.toolbar.options = used;
            self.fill_background(ui, background, Rect::from_min_size(at, vec2(width.max(used), OPTIONS_HEIGHT)));
        } else if options {
            let wide = before.0.max(before.1);
            let left = area.left() + (width - wide) / 2.0;
            self.toolbar.options = self.options(ui, pos2(left, options_top), wide);
        }
        let auto_redact = options
            && !self.toolbar.custom_options
            && self.config.auto_redact
            && matches!(self.options_tool(), Tool::Pixelate | Tool::Blur);
        if auto_redact && !self.toolbar.auto_redact {
            self.events.push(CanvasEvent::PrepareRedaction);
        }
        self.toolbar.auto_redact = auto_redact;
        if before != (self.toolbar.strip, self.toolbar.options, self.toolbar.custom_options) {
            // The widths were from another set of buttons. Lay out again before anything is shown.
            ui.ctx().request_discard("the toolbar changed its width");
        }
        response
    }

    /// Selecting a drawing tool dismisses the custom row, including when
    /// the user clicks the same tool that was active before.
    pub fn custom_options_active(&self) -> bool {
        self.toolbar.custom_options
    }

    pub fn set_selection_move_mode(&mut self, moving: bool) {
        self.toolbar.selection_move = moving;
    }

    pub fn selection_move_mode(&self) -> bool {
        self.toolbar.selection_move
    }

    /// The size [`Canvas::toolbar`] takes, as of its last layout.
    pub fn toolbar_size(&self) -> Vec2 {
        let count = self.config.tools.len() as f32 + 3.0;
        let strip = count * BUTTON_SIZE + (count - 1.0) * STRIP_SPACING + 2.0 * STRIP_PADDING;
        let strip = if self.toolbar.strip > 0.0 { self.toolbar.strip } else { strip };
        let options = if self.toolbar.custom_options || self.has_options() { OPTIONS_HEIGHT + GAP } else { 0.0 };
        let row_width = if options > 0.0 { self.toolbar.options } else { 0.0 };
        vec2(strip.max(row_width), STRIP_HEIGHT + options)
    }

    /// The tool whose options are shown: the selected annotation's, or the current one.
    fn options_tool(&self) -> Tool {
        match self.selected() {
            Some(a) if self.text_edit.is_none() => a.tool,
            _ if self.text_edit.is_some() => Tool::Text,
            _ => self.tool,
        }
    }

    fn has_options(&self) -> bool {
        !self.toolbar.selection_move
            && !matches!(
                self.options_tool(),
                Tool::Select | Tool::Crop | Tool::ColorSampler | Tool::TranslateOverlay | Tool::FilledRectangle
            )
    }

    fn background(&self, ui: &Ui, rect: Rect, id: &str) -> egui::layers::ShapeIdx {
        // Catches clicks between the buttons.
        ui.interact(rect, ui.id().with(id), Sense::click_and_drag());
        ui.painter().add(Shape::Noop)
    }

    fn fill_background(&self, ui: &Ui, shape: egui::layers::ShapeIdx, rect: Rect) {
        let fill: Color32 = self.config.theme.background.into();
        ui.painter().set(shape, Shape::rect_filled(rect, CORNER, fill));
    }

    fn strip(&mut self, ui: &mut Ui, at: Pos2, extra: impl FnOnce(&mut Canvas, &mut Ui)) -> f32 {
        let theme = self.config.theme;
        let known = Rect::from_min_size(at, vec2(self.toolbar.strip, STRIP_HEIGHT));
        let background = self.background(ui, known, "strip");
        let room = Rect::from_min_size(at + Vec2::splat(STRIP_PADDING), vec2(4096.0, BUTTON_SIZE));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(room).layout(layout));
        ui.spacing_mut().item_spacing = vec2(STRIP_SPACING, 0.0);

        for tool in self.config.tools.clone() {
            let (icon, name) = tool_look(tool);
            let mut tip = self.translate(name);
            if self.config.show_tool_shortcuts
                && let Some((key, _)) = self.config.shortcuts.tools.iter().find(|(_, t)| *t == tool)
            {
                tip += &format!(" ({})", key.name());
            }
            let on = tool == self.tool && !self.toolbar.custom_options && !self.toolbar.selection_move;
            let button = if tool.is_censor() {
                strip_button_with(&mut ui, &theme, &tip, on, paint_checkerboard)
            } else {
                strip_button(&mut ui, &theme, icon, &tip, on, None)
            };
            if button.clicked() {
                self.set_tool(tool);
            }
        }
        let color = self.settings.color.with_alpha(self.settings.opacity);
        let button = strip_button_with(&mut ui, &theme, &self.translate("Color"), false, |p, r, _| {
            let r = r.shrink(6.0);
            if color.a < 255 {
                crate::widgets::paint_checkers(p, r.shrink(1.0), 5.0);
            }
            p.rect(r, 4.0, color, Stroke::new(0.5_f32, Color32::from(theme.icon.with_alpha(0.4))), StrokeKind::Inside);
        });
        self.color_popover(&button, Target::Ink);
        let first = |list: &[egui::KeyboardShortcut]| {
            list.first().map_or(String::new(), |s| format!(" ({})", s.format(&egui::ModifierNames::NAMES, false)))
        };
        let undo = self.translate("Undo") + &first(&self.config.shortcuts.undo);
        let redo = self.translate("Redo") + &first(&self.config.shortcuts.redo);
        ui.add_enabled_ui(self.can_undo(), |ui| {
            if strip_button(ui, &theme, "arrow-u-up-left", &undo, false, None).clicked() {
                self.undo();
            }
        });
        ui.add_enabled_ui(self.can_redo(), |ui| {
            if strip_button(ui, &theme, "arrow-u-up-right", &redo, false, None).clicked() {
                self.redo();
            }
        });
        extra(self, &mut ui);

        let right = ui.min_rect().right() + STRIP_PADDING;
        let rect = Rect::from_min_max(at, pos2(right, at.y + STRIP_HEIGHT));
        self.fill_background(&ui, background, rect);
        rect.width()
    }

    fn options(&mut self, ui: &mut Ui, at: Pos2, width: f32) -> f32 {
        let theme = self.config.theme;
        let known = Rect::from_min_size(at, vec2(width, OPTIONS_HEIGHT));
        let background = self.background(ui, known, "options");
        let mut ui = ui.new_child(UiBuilder::new().id_salt(self.options_tool()).max_rect(known));
        let mut row = Row::new(&mut ui, theme, at.x + PADDING, at.y);
        self.tool_options(&mut row);
        let used = row.x + PADDING - at.x;
        self.fill_background(&ui, background, Rect::from_min_size(at, vec2(used.max(width), OPTIONS_HEIGHT)));
        used
    }

    fn tool_options(&mut self, row: &mut Row<'_>) {
        let tool = self.options_tool();
        let selected = self.selected().filter(|_| self.text_edit.is_none()).cloned();
        let selected = selected.as_deref();
        match tool {
            Tool::Pencil => {
                self.stroke_option(row, tool, selected);
                row.separator();
                self.line_style_option(row, selected, false);
                row.separator();
                let names = ["None", "Smooth", "Refined"].map(|n| self.translate(n));
                let modes = names.each_ref().map(|n| Segment::Text(n));
                if let Some(i) = row.segments(&modes, Some(self.settings.pencil_smooth_mode as usize), 3) {
                    self.settings.pencil_smooth_mode = i as u8;
                }
                row.separator();
                let tip = self.translate("Strokes follow the pressure of a pen");
                let on = self.settings.pencil_pressure_enabled;
                if let Some(on) = row.checkbox(&self.translate("Pressure"), on, Some(&tip)) {
                    self.settings.pencil_pressure_enabled = on;
                }
            }
            Tool::Line => {
                self.stroke_option(row, tool, selected);
                row.separator();
                self.line_style_option(row, selected, false);
                row.separator();
                self.outline_option(row, selected);
            }
            Tool::Arrow => {
                self.stroke_option(row, tool, selected);
                row.separator();
                self.line_style_option(row, selected, false);
                row.separator();
                let current = selected.map_or(self.settings.arrow_style, |a| a.arrow_style);
                let samples =
                    ArrowStyle::ALL.iter().map(|s| move |p: &Painter, r: Rect, c: Color32| arrow_sample(p, r, c, *s));
                if let Some(i) = self.samples(
                    row,
                    vec2(24.0, 16.0),
                    samples.collect(),
                    current as usize,
                    6,
                    &["Single", "Thick", "Double", "Open", "Tail", "Sketchy"],
                ) {
                    let style = ArrowStyle::ALL[i];
                    self.settings.arrow_style = style;
                    self.style_selected("arrow style", |a| a.arrow_style = style);
                }
                row.separator();
                self.outline_option(row, selected);
                row.separator();
                let flipped = selected.map_or(self.settings.arrow_reversed, |a| a.arrow_reversed);
                if let Some(on) = row.checkbox(&self.translate("Flip"), flipped, None) {
                    self.settings.arrow_reversed = on;
                    self.style_selected("flip", |a| a.arrow_reversed = on);
                }
            }
            Tool::Rectangle | Tool::Ellipse => {
                self.stroke_option(row, tool, selected);
                row.separator();
                let outlined = self.settings.outline_enabled || selected.is_some_and(|a| a.outline_color.is_some());
                self.line_style_option(row, selected, outlined);
                row.separator();
                let current = selected.map_or(self.settings.fill, |a| a.fill);
                let oval = tool == Tool::Ellipse;
                let samples = RectFill::ALL
                    .iter()
                    .map(|f| move |p: &Painter, r: Rect, c: Color32| fill_sample(p, r, c, *f, oval));
                let names = ["Outline", "Outline and fill", "Fill"];
                if let Some(i) = self.samples(row, vec2(22.0, 16.0), samples.collect(), current as usize, 3, &names) {
                    let fill = RectFill::ALL[i];
                    self.settings.fill = fill;
                    self.style_selected("fill", |a| a.fill = fill);
                }
                if !oval {
                    row.separator();
                    let radius = selected.map_or(self.settings.corner_radius, |a| a.corner_radius);
                    let name = self.translate("Radius");
                    if let Some(v) = row.slider(&name, radius, (0.0, 30.0), (80.0, 28.0), true, px) {
                        self.settings.corner_radius = v;
                        self.style_selected("radius", |a| a.corner_radius = v);
                    }
                }
                row.separator();
                self.outline_option(row, selected);
            }
            Tool::Marker => {
                self.stroke_option(row, tool, selected);
                row.separator();
                let tip =
                    self.translate("Smart snaps the highlighter to lines of text. Hold Shift for a straight line.");
                if let Some(on) = row.checkbox(&self.translate("Smart"), self.settings.smart_marker_enabled, Some(&tip))
                {
                    self.settings.smart_marker_enabled = on;
                    if on {
                        self.ask_for_text();
                    }
                }
            }
            Tool::Number => {
                self.stroke_option(row, tool, selected);
                row.separator();
                self.number_options(row);
                row.separator();
                self.outline_option(row, selected);
            }
            Tool::Text => self.text_options(row),
            Tool::Measure => self.measure_options(row),
            Tool::Stamp => self.stamp_options(row, selected),
            Tool::Pixelate | Tool::Blur => self.censor_options(row, selected),
            Tool::Highlight => self.spotlight_options(row, selected),
            Tool::Loupe => {
                self.stroke_option(row, tool, selected);
                row.separator();
                let zoom = selected.map_or(self.settings.loupe_magnification, |a| a.loupe_magnification);
                let name = self.translate("Zoom");
                if let Some(v) = row.slider(&name, zoom, (1.1, 6.0), (84.0, 32.0), true, |v| format!("{v:.1}x")) {
                    self.settings.loupe_magnification = v;
                    self.style_selected("zoom", |a| {
                        a.loupe_magnification = v;
                        a.sync_loupe_source();
                    });
                }
                row.separator();
                self.outline_option(row, selected);
            }
            _ => {}
        }
    }

    /// Segments that show small drawings.
    fn samples<F: Fn(&Painter, Rect, Color32)>(
        &self,
        row: &mut Row<'_>,
        size: Vec2,
        draw: Vec<F>,
        current: usize,
        enabled: usize,
        names: &[&str],
    ) -> Option<usize> {
        let names: Vec<String> = names.iter().map(|n| self.translate(n)).collect();
        let items: Vec<Segment<'_>> = draw.iter().zip(&names).map(|(d, n)| Segment::Sample(size, n, d)).collect();
        row.segments(&items, Some(current), enabled)
    }

    fn stroke_option(&mut self, row: &mut Row<'_>, tool: Tool, selected: Option<&Annotation>) {
        let loupe = tool == Tool::Loupe;
        let s = &self.settings;
        let current = match tool {
            Tool::Marker => s.marker_width,
            Tool::Number => s.number_size,
            Tool::Loupe => s.loupe_size,
            _ => s.stroke_width,
        };
        let current = selected.map_or(current, |a| if loupe { a.loupe_lens().w } else { a.stroke_width });
        // The smart marker is as wide as the line of text.
        let enabled = tool != Tool::Marker || !s.smart_marker_enabled;
        let name = self.translate(if loupe { "Size" } else { "Stroke" });
        let range = if loupe { (40.0, 320.0) } else { (1.0, 30.0) };
        let format = |v: f64| if loupe { (v as i64).to_string() } else { px(v) };
        let Some(v) = row.slider(&name, current, range, (100.0, if loupe { 32.0 } else { 28.0 }), enabled, format)
        else {
            return;
        };
        let s = &mut self.settings;
        *match tool {
            Tool::Marker => &mut s.marker_width,
            Tool::Number => &mut s.number_size,
            Tool::Loupe => &mut s.loupe_size,
            _ => &mut s.stroke_width,
        } = v;
        self.style_selected("stroke", |a| {
            a.stroke_width = v;
            if loupe {
                let r = crate::Rect::around(a.loupe_lens().center(), v / 2.0);
                (a.start, a.end) = (r.min(), r.max());
                a.sync_loupe_source();
            }
        });
    }

    fn line_style_option(&mut self, row: &mut Row<'_>, selected: Option<&Annotation>, solid_only: bool) {
        let current = selected.map_or(self.settings.line_style, |a| a.line_style);
        let current = if solid_only { LineStyle::Solid } else { current };
        let samples = LineStyle::ALL.iter().map(|s| move |p: &Painter, r: Rect, c: Color32| line_sample(p, r, c, *s));
        let enabled = if solid_only { 1 } else { 3 };
        let names = ["Solid", "Dashed", "Dotted"];
        if let Some(i) = self.samples(row, vec2(28.0, 16.0), samples.collect(), current as usize, enabled, &names) {
            let style = LineStyle::ALL[i];
            self.settings.line_style = style;
            self.style_selected("line style", |a| a.line_style = style);
        }
    }

    fn outline_option(&mut self, row: &mut Row<'_>, selected: Option<&Annotation>) {
        let loupe = self.options_tool() == Tool::Loupe;
        let s = &self.settings;
        let (on, color) = match (loupe, selected) {
            (true, Some(a)) => (a.loupe_outline, a.outline_color.unwrap_or(s.loupe_outline_color)),
            (true, None) => (s.loupe_outline_enabled, s.loupe_outline_color),
            (false, Some(a)) => (a.outline_color.is_some(), a.outline_color.unwrap_or(s.outline_color)),
            (false, None) => (s.outline_enabled, s.outline_color),
        };
        let name = self.translate("Outline");
        if row.toggle(&name, on) {
            let on = !on;
            if loupe {
                self.settings.loupe_outline_enabled = on;
                self.style_selected("outline", |a| {
                    a.loupe_outline = on;
                    a.outline_color = Some(color);
                });
            } else {
                self.settings.outline_enabled = on;
                if on && matches!(self.options_tool(), Tool::Rectangle | Tool::Ellipse) && selected.is_none() {
                    self.settings.line_style = LineStyle::Solid;
                }
                self.style_selected("outline", |a| {
                    a.outline_color = on.then_some(color);
                    if on && matches!(a.tool, Tool::Rectangle | Tool::Ellipse) {
                        a.line_style = LineStyle::Solid;
                    }
                });
            }
        }
        row.space(2.0);
        let swatch = row.swatch(color, on, &name);
        self.color_popover(&swatch, if loupe { Target::LoupeRing } else { Target::Outline });
    }

    fn number_options(&mut self, row: &mut Row<'_>) {
        // Both controls set the numbering sequence, even with a badge selected.
        let format = self.settings.number_format;
        let names = ["1", "I", "A", "a"].map(Segment::Text);
        if let Some(i) = row.segments_with_min_width(&names, Some(format as usize), 4, 25.0) {
            self.settings.number_format = NumberFormat::ALL[i];
        }
        row.separator();
        row.label(&self.translate("Start:"), 0.5);
        row.space(4.0);
        let center = pos2(row.x + 9.5, row.top + ROW_HEIGHT / 2.0);
        for step in [1, -1] {
            let middle = center - vec2(0., step as f32 * 5.5);
            let r = Rect::from_center_size(middle, vec2(19., 11.));
            let response = row.ui.interact(r, row.ui.id().with(("number start", step)), Sense::click());
            let ink = row.theme.icon;
            let alpha = if response.is_pointer_button_down_on() {
                0.28
            } else if response.hovered() {
                0.2
            } else {
                0.12
            };
            row.ui.painter().rect_filled(r, 4., ink.with_alpha(alpha));
            let triangle = vec![
                middle - vec2(0., 1.5 * step as f32),
                middle + vec2(-1.7, 1.2 * step as f32),
                middle + vec2(1.7, 1.2 * step as f32),
            ];
            row.ui.painter().add(Shape::convex_polygon(triangle, ink.with_alpha(0.85), Stroke::NONE));
            let name = if step > 0 { "+" } else { "−" };
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
            if repeat_step(&response) {
                self.settings.number_start_at = self.settings.number_start_at.saturating_add(step).clamp(1, 999);
            }
        }
        row.space(22.0);
        let shown = self.settings.number_format.format(self.settings.number_start_at);
        row.value(&shown, 28.0, Align2::LEFT_CENTER);
    }

    fn text_options(&mut self, row: &mut Row<'_>) {
        let family = self.settings.text_font_family.clone();
        let mut shown: String = family.chars().take(18).collect();
        if shown.len() < family.len() {
            shown.push('…');
        }
        let button = row.menu_button(&shown);
        self.font_popover(&button);
        row.space(6.0);
        let style = &self.text_style;
        let letters = [
            ("text-b", "Bold", style.bold),
            ("text-italic", "Italic", style.italic),
            ("text-underline", "Underline", style.underline),
            ("text-strikethrough", "Strikethrough", style.strikethrough),
        ];
        for (i, (icon, name, on)) in letters.into_iter().enumerate() {
            let name = self.translate(name);
            let draw = |p: &Painter, r: Rect, c: Color32| paint_icon(p, icon, r.shrink(4.5), c);
            if row.picture_button(vec2(26.0, 22.0), &name, on, None, draw).clicked() {
                match i {
                    0 => self.toggle_letters(|s| &mut s.bold),
                    1 => self.toggle_letters(|s| &mut s.italic),
                    2 => self.toggle_letters(|s| &mut s.underline),
                    _ => self.toggle_letters(|s| &mut s.strikethrough),
                }
            }
            row.space(2.0);
        }
        row.separator();
        for (align, icon, name) in [
            (TextAlign::Left, "text-align-left", "Left"),
            (TextAlign::Center, "text-align-center", "Center"),
            (TextAlign::Right, "text-align-right", "Right"),
        ] {
            let name = self.translate(name);
            let draw = |p: &Painter, r: Rect, c: Color32| paint_icon(p, icon, r.shrink(4.5), c);
            if row.picture_button(vec2(26.0, 22.0), &name, self.text_align == align, None, draw).clicked() {
                self.set_text_align(align);
            }
            row.space(2.0);
        }
        row.separator();
        let size = self.settings.text_font_size;
        if let Some(step) = stepper(row, &format!("{size:.0}"), 26.0) {
            self.set_text_size(size.round() + step as f64);
        }
        row.separator();
        let s = &self.settings;
        for (name, on, color, target) in [
            ("Fill", s.text_background_enabled, s.text_background, Target::TextBackground),
            ("Outline", s.text_outline_enabled, s.text_outline_color, Target::TextOutline),
            ("Stroke", s.text_stroke_enabled, s.text_stroke_color, Target::TextStroke),
        ] {
            let name = self.translate(name);
            if row.toggle(&name, on) {
                let s = &mut self.settings;
                *match target {
                    Target::TextBackground => &mut s.text_background_enabled,
                    Target::TextOutline => &mut s.text_outline_enabled,
                    _ => &mut s.text_stroke_enabled,
                } = !on;
                self.restyle_text_box();
            }
            row.space(2.0);
            let swatch = row.swatch(color, on, &name);
            self.color_popover(&swatch, target);
            row.space(6.0);
        }
        if self.text_edit.is_some() {
            row.separator();
            let icon =
                |name| move |p: &Painter, r: Rect, _: Color32| paint_icon(p, name, r.shrink(5.0), Color32::WHITE);
            let (cancel, confirm) = (self.translate("Cancel"), self.translate("Confirm"));
            let red = Some(Color::RED.with_alpha(0.8));
            if row.picture_button(vec2(28.0, 22.0), &cancel, false, red, icon("x")).clicked() {
                self.cancel_text();
            }
            row.space(4.0);
            let green = Some(Color::GREEN.with_alpha(0.8));
            if row.picture_button(vec2(28.0, 22.0), &confirm, false, green, icon("check")).clicked() {
                self.commit_text();
            }
        }
    }

    fn measure_options(&mut self, row: &mut Row<'_>) {
        if self.doc.calibration.is_none() {
            let units = ["px", "pt"].map(Segment::Text);
            if let Some(i) =
                row.segments_with_min_width(&units, Some(usize::from(self.settings.measure_in_points)), 2, 30.)
            {
                self.settings.measure_in_points = i == 1;
            }
            row.space(8.0);
        }
        let title = match self.doc.calibration {
            Some(c) => self.translate("Scale: %@").replace("%@", c.unit.symbol()),
            None => self.translate("Set Scale..."),
        };
        let tip = self.translate("Measure in mm, cm, m, inches or feet using something of known length in the image");
        let button = row.button(&title, Some("ruler")).on_hover_text(tip);
        self.scale_popover(&button);
        row.space(8.0);
        let clamp = self.settings.measure_clamp;
        if let Some(on) = row.checkbox(&self.translate("Limit to selection"), clamp, None) {
            self.settings.measure_clamp = on;
        }
        row.space(8.0);
        row.label(&self.translate("Hold 1 auto-vertical  ·  Hold 2 auto-horizontal"), 0.45);
    }

    fn stamp_options(&mut self, row: &mut Row<'_>, selected: Option<&Annotation>) {
        if selected.is_none_or(|a| !a.is_image_layer) {
            let size = selected.map_or(self.settings.stamp_size, |a| a.bounds().w.max(a.bounds().h));
            let name = self.translate("Size");
            if let Some(v) = row.slider(&name, size, (16.0, 256.0), (80.0, 34.0), true, px) {
                self.settings.stamp_size = v;
                self.style_selected("stamp size", |a| {
                    let r = a.bounds();
                    let k = v / r.w.max(r.h).max(1.0);
                    let half = crate::pt(r.w * k, r.h * k) / 2.0;
                    (a.start, a.end) = (r.center() - half, r.center() + half);
                });
            }
            row.separator();
        }
        for symbol in emoji::COMMON {
            let draw = |p: &Painter, r: Rect, _: Color32| emoji::paint(p, symbol, r.shrink(3.0), Color32::WHITE);
            if row.picture_button(vec2(26.0, 26.0), symbol, false, None, draw).clicked() {
                self.set_stamp_emoji(symbol);
            }
        }
        row.separator();
        let draw = |name| move |p: &Painter, r: Rect, c: Color32| paint_icon(p, name, r.shrink(5.0), c);
        let more = row.picture_button(vec2(28.0, 26.0), &self.translate("More Emojis"), false, None, draw("smiley"));
        self.emoji_popover(&more);
        row.space(2.0);
        if row.picture_button(vec2(28.0, 26.0), &self.translate("Load Image"), false, None, draw("image")).clicked() {
            self.events.push(CanvasEvent::PickStampImage);
        }
    }

    fn censor_options(&mut self, row: &mut Row<'_>, selected: Option<&Annotation>) {
        let mode = selected.map_or(self.settings.censor_mode, Annotation::effective_censor);
        let names = ["Pixelate", "Blur", "Solid", "Erase"].map(|n| self.translate(n));
        let modes = names.each_ref().map(|n| Segment::Text(n));
        if let Some(i) = row.segments(&modes, Some(mode as usize), 4) {
            let mode = CensorMode::ALL[i];
            self.settings.censor_mode = mode;
            self.style_selected("censor", |a| {
                a.tool = Tool::Pixelate;
                a.censor_mode = mode;
            });
        }
        row.separator();
        row.label(&self.translate("Draw:"), 0.5);
        row.space(4.0);
        let (all, text) = (self.translate("All"), self.translate("Text Only"));
        let scope = usize::from(self.settings.censor_text_only);
        if let Some(i) = row.segments(&[Segment::Text(&all), Segment::Text(&text)], Some(scope), 2) {
            self.settings.censor_text_only = i == 1;
            if i == 1 {
                self.ask_for_text();
            }
        }
        if !self.config.auto_redact {
            return;
        }
        row.separator();
        row.label(&self.translate("Auto:"), 0.5);
        row.space(4.0);
        for (name, kind) in [
            ("All Text", RedactKind::AllText),
            ("PII", RedactKind::SensitiveText),
            ("Faces", RedactKind::Faces),
            ("People", RedactKind::People),
        ] {
            if row.button(&self.translate(name), None).clicked() {
                self.events.push(CanvasEvent::Redact(kind));
            }
            if kind == RedactKind::SensitiveText {
                row.space(1.0);
                let caret = |p: &Painter, r: Rect, c: Color32| paint_icon(p, "caret-down", r.shrink(5.0), c);
                let types =
                    row.picture_button(vec2(18.0, 22.0), &self.translate("Redaction Types"), false, None, caret);
                self.redact_types_popover(&types);
            }
            row.space(4.0);
        }
    }

    fn spotlight_options(&mut self, row: &mut Row<'_>, selected: Option<&Annotation>) {
        // Without a selection these change every spotlight, because they dim the image together.
        let dim = selected.map_or(self.settings.dim_opacity, |a| a.dim_opacity);
        let percent = |v: f64| format!("{:.0}%", v * 100.0);
        if let Some(v) = row.slider(&self.translate("Dim"), dim, (0.1, 0.95), (84.0, 32.0), true, percent) {
            self.settings.dim_opacity = v;
            self.style_spotlights("dim", |a| a.dim_opacity = v);
        }
        row.separator();
        let style = selected.map_or(self.settings.spotlight_dashed, |a| a.line_style == LineStyle::Dashed);
        let samples =
            LineStyle::ALL[..2].iter().map(|s| move |p: &Painter, r: Rect, c: Color32| line_sample(p, r, c, *s));
        let names = ["Solid", "Dashed"];
        if let Some(i) = self.samples(row, vec2(28.0, 16.0), samples.collect(), usize::from(style), 2, &names) {
            self.settings.spotlight_dashed = i == 1;
            self.style_spotlights("spotlight border", |a| a.line_style = LineStyle::ALL[i]);
        }
    }

    fn style_spotlights(&mut self, key: &'static str, change: impl Fn(&mut Annotation)) {
        if self.selected().is_some() {
            return self.style_selected(key, change);
        }
        let all: Vec<u64> = self.annotations().filter(|a| a.tool == Tool::Highlight).map(|a| a.id()).collect();
        if !all.is_empty() {
            self.history.checkpoint_merged(&mut self.doc, key);
        }
        for id in all {
            if let Some(a) = self.doc.get_mut(id) {
                change(a);
            }
        }
    }
}

/// The censor tool's icon.
fn paint_checkerboard(p: &Painter, r: Rect, color: Color32) {
    let min = r.center() - Vec2::splat(8.0);
    for (i, alpha) in (0..16).map(|i| (i, if (i % 4 + i / 4) % 2 == 1 { 1.0 } else { 0.35 })) {
        let cell = min + vec2((i % 4) as f32, (i / 4) as f32) * 4.0;
        p.rect_filled(Rect::from_min_size(cell, Vec2::splat(4.0)), 0.0, color.gamma_multiply(alpha));
    }
}

/// − value +. Returns the step of a click, repeating while held.
fn stepper(row: &mut Row<'_>, value: &str, width: f32) -> Option<i32> {
    let mut step = None;
    for (sign, icon, name) in [(-1, "minus", "−"), (1, "plus", "+")] {
        let draw = |p: &Painter, r: Rect, c: Color32| paint_icon(p, icon, r.shrink(5.0), c);
        let button = row.picture_button(vec2(20.0, 22.0), name, false, None, draw);
        if repeat_step(&button) {
            step = Some(sign);
        }
        if sign < 0 {
            row.value(value, width, Align2::CENTER_CENTER);
        }
    }
    step
}

fn repeat_step(button: &Response) -> bool {
    let ctx = &button.ctx;
    let held = button.is_pointer_button_down_on();
    let repeats = held && {
        let (since, now, dt) =
            ctx.input(|i| (i.pointer.press_start_time().unwrap_or(i.time), i.time, i.stable_dt.min(0.1) as f64));
        ctx.request_repaint_after_secs(0.05);
        let steps = |t: f64| ((t - since - 0.3) / 0.05).floor().max(-1.0);
        steps(now) > steps(now - dt)
    };
    let pressed = held && ctx.input(|i| i.pointer.primary_pressed());
    let by_key = button.has_focus() && ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space));
    pressed || repeats || by_key
}

fn line_sample(p: &Painter, r: Rect, color: Color32, style: LineStyle) {
    let (from, to) = (r.left_center() + vec2(2.0, 0.0), r.right_center() - vec2(2.0, 0.0));
    match style {
        LineStyle::Solid => {
            p.line_segment([from, to], Stroke::new(2.0_f32, color));
        }
        LineStyle::Dashed => p.extend(Shape::dashed_line(&[from, to], Stroke::new(2.0_f32, color), 5.6, 3.6)),
        LineStyle::Dotted => {
            for i in 0..5 {
                p.circle_filled(from.lerp(to, i as f32 / 4.0), 1.2, color);
            }
        }
    }
}

fn fill_sample(p: &Painter, r: Rect, color: Color32, fill: RectFill, oval: bool) {
    let inside = match fill {
        RectFill::Stroke => Color32::TRANSPARENT,
        RectFill::StrokeAndFill => color.gamma_multiply(0.4),
        RectFill::Fill => color,
    };
    let stroke = Stroke::new(if fill == RectFill::Fill { 0.0_f32 } else { 1.5_f32 }, color);
    let r = Rect::from_center_size(r.center(), vec2(16.0, 12.0));
    if oval {
        let radius = r.size() / 2.0;
        p.add(egui::epaint::EllipseShape { center: r.center(), radius, fill: inside, stroke });
    } else {
        p.rect(r, 2.0, inside, stroke, StrokeKind::Middle);
    }
}

fn arrow_sample(p: &Painter, r: Rect, color: Color32, style: ArrowStyle) {
    let at = |x: f32, y: f32| r.min + vec2(x, y);
    let head = |a: Pos2, b: Pos2, c: Pos2| p.add(Shape::convex_polygon(vec![a, b, c], color, Stroke::NONE));
    let thin = Stroke::new(1.5_f32, color);
    match style {
        ArrowStyle::Sketchy => {
            let bezier = |points| {
                p.add(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, thin))
            };
            bezier([at(3.0, 8.5), at(8.0, 9.8), at(12.0, 6.2), at(20.0, 8.0)]);
            bezier([at(20.0, 8.0), at(17.5, 6.6), at(16.4, 5.8), at(14.5, 4.0)]);
            bezier([at(20.0, 8.0), at(17.5, 9.6), at(16.6, 10.4), at(14.5, 12.0)]);
        }
        ArrowStyle::Thick => {
            p.line_segment([at(3.0, 8.0), at(15.0, 8.0)], Stroke::new(3.0_f32, color));
            head(at(21.0, 8.0), at(13.5, 2.5), at(13.5, 13.5));
        }
        ArrowStyle::Open => {
            p.line_segment([at(3.0, 8.0), at(21.0, 8.0)], thin);
            p.line(vec![at(16.0, 4.0), at(21.0, 8.0), at(16.0, 12.0)], thin);
        }
        _ => {
            let start = if style == ArrowStyle::Double { 7.0 } else { 3.0 };
            p.line_segment([at(start, 8.0), at(17.0, 8.0)], thin);
            head(at(21.0, 8.0), at(15.5, 4.5), at(15.5, 11.5));
            if style == ArrowStyle::Double {
                head(at(3.0, 8.0), at(8.5, 11.5), at(8.5, 4.5));
            }
            if style == ArrowStyle::Tail {
                p.circle_filled(at(4.0, 8.0), 2.6, color);
            }
        }
    }
}
