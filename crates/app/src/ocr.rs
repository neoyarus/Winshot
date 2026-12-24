//! OCR and QR results. Reading the image is local. Only the translation
//! command or an explicit search/link action can contact a remote service.
mod document;
mod preview;
#[cfg(test)]
mod tests;

use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform::{self, clipboard, desktop},
    preferences::Prefs,
    style,
};
use anyhow::{Context as _, Result};
use document::Document;
use egui::{
    self, Align, Button, Color32, Context, Frame, Id, Key, Label, Margin, Modifiers, RichText,
    ScrollArea, TextEdit, TextStyle, TopBottomPanel, Ui,
    text::{CCursor, CCursorRange},
    vec2,
};
use image::RgbaImage;
use preview::Preview;
use std::time::{Duration, Instant};
use url::Url;
use winshot_resources::{icon_button, tr, tr_format};
use winshot_vision::{self as vision, LANGUAGES};

const EMPTY: &str = "(No text detected in the selected area)";
const TARGET: &str = "translateTargetLang";
const WINDOW: [f32; 2] = [780., 492.];

#[derive(Debug, PartialEq)]
struct Delivery {
    copy: bool,
    show: bool,
}

impl Delivery {
    fn from_prefs(prefs: &Prefs, translate: bool) -> Self {
        let fallback = i32::from(!prefs.flag("autoCopyOCRText", true));
        let action = prefs.int("ocrAction", fallback);
        Self {
            copy: !translate && matches!(action, 0 | 2),
            show: translate || action != 2,
        }
    }
}

impl Host {
    pub fn ocr(&mut self, image: RgbaImage, target: Option<String>) {
        let delivery = Delivery::from_prefs(&self.prefs, target.is_some());
        self.job(
            move || {
                let scan = vision::scan(&image).with_context(|| tr("Text Recognition"))?;
                Ok(Preview::new(image, scan))
            },
            move |app, preview| {
                if app.is_quitting() {
                    return Ok(());
                }
                let mut error = None;
                if delivery.copy && !app.isolated {
                    let value = preview.scan.copy_text();
                    if value.is_empty() && !delivery.show {
                        app.notice(tr(EMPTY), false);
                    } else if !value.is_empty()
                        && let Err(err) = clipboard::copy_text(&value)
                    {
                        // Keep the result available if another app owns the clipboard.
                        error = Some(format!("{err:#}"));
                    }
                }
                if delivery.show || error.is_some() {
                    let mut view = Results::new(preview, app, target);
                    view.error = error;
                    app.open(view);
                }
                Ok(())
            },
        );
    }
}

fn language(code: &str) -> (&'static str, &'static str) {
    LANGUAGES
        .iter()
        .copied()
        .find(|(id, _)| id.eq_ignore_ascii_case(code))
        .unwrap_or(LANGUAGES[0])
}

fn search_url(text: &str) -> Result<Url> {
    let mut url = Url::parse("https://www.google.com/search")?;
    url.query_pairs_mut()
        .append_pair("q", text)
        .append_pair("csuir", "1")
        .append_pair("udm", "50");
    Ok(url)
}

enum Command {
    Copy,
    CopyCode(usize),
    OpenCode(usize),
    Search,
    Edit,
}

struct Results {
    preview: Preview,
    doc: Document,
    target: &'static str,
    translation: Option<Task<String>>,
    error: Option<String>,
    copied: Option<(usize, Instant)>,
    hovered_code: Option<usize>,
    position: Option<egui::Pos2>,
}

impl Results {
    fn new(preview: Preview, host: &Host, target: Option<String>) -> Self {
        let position = (!host.isolated).then(|| {
            let monitor = desktop::monitor(desktop::cursor());
            let [w, h] = WINDOW.map(|n| (n * monitor.scale) as u32);
            let area = monitor.work.centered(w, h);
            egui::pos2(area.x as f32 / monitor.scale, area.y as f32 / monitor.scale)
        });
        let requested = target
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| host.prefs.text(TARGET, "en"));
        let mut view = Self {
            doc: Document::new(&preview.scan.text),
            preview,
            target: language(requested).0,
            translation: None,
            error: None,
            copied: None,
            hovered_code: None,
            position,
        };
        if target.is_some() {
            view.translate(host);
        }
        view
    }

    fn translate(&mut self, host: &Host) {
        if host.isolated {
            return;
        }
        let text = if self.doc.translated() {
            &self.preview.scan.text
        } else {
            self.doc.text()
        };
        if text.trim().is_empty() {
            return;
        }
        self.error = None;
        let source = text.to_owned();
        let target = self.target;
        // Replacing the receiver discards stale results when switching languages.
        self.translation = Some(Task::start(move || vision::translate(&source, target)));
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(task) = &self.translation {
            if let Some(value) = task.poll() {
                self.translation = None;
                match value {
                    Ok(text) => {
                        self.doc.replace(text, true);
                        self.preview.invalidate(&self.doc, false);
                    }
                    Err(error) => {
                        self.error = Some(format!("{} · {error:#}", tr("Translation Failed")))
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
        if let Err(err) = self.preview.poll(ctx, &self.doc) {
            self.error = Some(format!("{err:#}"));
        }
        if let Some((_, expires)) = self.copied {
            if Instant::now() >= expires {
                self.copied = None;
            } else {
                ctx.request_repaint_after(expires.saturating_duration_since(Instant::now()));
            }
        }
    }

    fn execute(&mut self, command: Command, host: &mut Host) -> Result<Flow> {
        match command {
            Command::Copy => {
                let value = self.doc.copy_value(&self.preview.scan.codes);
                if value.is_empty() {
                    return Ok(Flow::Keep);
                }
                if !host.isolated {
                    clipboard::copy_text(&value)?;
                }
                return Ok(Flow::Close);
            }
            Command::CopyCode(index) => {
                if let Some(value) = self.preview.scan.codes.get(index) {
                    if !host.isolated {
                        clipboard::copy_text(value)?;
                    }
                    self.copied = Some((index, Instant::now() + Duration::from_millis(1300)));
                }
            }
            Command::OpenCode(index) => {
                if let Some(url) = self
                    .preview
                    .scan
                    .codes
                    .get(index)
                    .and_then(|s| vision::web_url(s))
                    && !host.isolated
                {
                    platform::open_web(url.as_str())?;
                }
            }
            Command::Search => {
                if !self.doc.text().trim().is_empty() {
                    if !host.isolated {
                        platform::open_web(search_url(self.doc.text())?.as_str())?;
                    }
                    return Ok(Flow::Close);
                }
            }
            Command::Edit => {
                host.edit_project(self.preview.project(), None, None)?;
                return Ok(Flow::Close);
            }
        }
        Ok(Flow::Keep)
    }

    fn toggle_find(&mut self, visible: bool) {
        self.doc.find.visible = visible;
        self.doc.find.focus = visible;
        self.doc.focus = !visible;
    }

    fn shortcuts(
        &mut self,
        ctx: &Context,
        text_id: Id,
        query_id: Id,
        command: &mut Option<Command>,
    ) -> Flow {
        let (editing, finding) =
            ctx.memory(|mem| (mem.has_focus(text_id), mem.has_focus(query_id)));
        let popup = egui::Popup::is_any_open(ctx);
        ctx.input_mut(|input| {
            let ctrl = Modifiers::COMMAND;
            let shift = Modifiers::SHIFT;
            if input.consume_key(ctrl, Key::W) {
                return Flow::Close;
            }
            if !popup && input.consume_key(Modifiers::NONE, Key::Escape) {
                if self.doc.find.visible {
                    self.toggle_find(false);
                } else {
                    return Flow::Close;
                }
            }
            if input.consume_key(ctrl, Key::Enter) {
                *command = Some(Command::Copy);
            } else if input.consume_key(ctrl, Key::F) {
                self.toggle_find(true);
            } else if input.consume_key(shift, Key::F3)
                || input.consume_key(ctrl | shift, Key::G)
                || (finding && input.consume_key(shift, Key::Enter))
            {
                self.doc.find(true);
            } else if input.consume_key(Modifiers::NONE, Key::F3)
                || input.consume_key(ctrl, Key::G)
                || (finding && input.consume_key(Modifiers::NONE, Key::Enter))
            {
                self.doc.find(false);
            } else if editing {
                let redo =
                    input.consume_key(ctrl | shift, Key::Z) || input.consume_key(ctrl, Key::Y);
                if (redo || input.consume_key(ctrl, Key::Z)) && self.doc.undo(redo) {
                    self.translation = None;
                    self.error = None;
                    self.preview.invalidate(&self.doc, false);
                }
            }
            Flow::Keep
        })
    }

    fn toolbar(&mut self, ui: &mut Ui, host: &mut Host) {
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let label = tr("Translate to:");
            let label_width = ui
                .painter()
                .layout_no_wrap(label.clone(), egui::FontId::proportional(13.), style::SOFT)
                .size()
                .x;
            if width > 372. + label_width {
                ui.label(RichText::new(&label).size(13.).color(style::SOFT));
            }
            let last = self.target;
            egui::ComboBox::from_id_salt("translation-language")
                .selected_text(tr(language(self.target).1))
                .width((width * 0.34).clamp(104., 168.))
                .truncate()
                .show_ui(ui, |ui| {
                    for &(tag, key) in LANGUAGES {
                        ui.selectable_value(&mut self.target, tag, tr(key));
                    }
                })
                .response
                .on_hover_text(label);
            if self.target != last {
                host.prefs.set(TARGET, self.target);
                host.preferences_changed();
                if self.doc.translated() || self.translation.is_some() {
                    self.translate(host);
                }
            }
            let translating = self.translation.is_some();
            let enabled =
                !translating && (self.doc.translated() || !self.doc.text().trim().is_empty());
            let label = if self.doc.translated() {
                "Show Original"
            } else {
                "Translate"
            };
            let room = (ui.available_width() - 76.).clamp(76., 168.);
            if ui
                .add_enabled_ui(enabled, |ui| {
                    ui.add_sized([room, 28.], Button::new(tr(label)).truncate())
                })
                .inner
                .on_hover_text(tr(if self.doc.translated() {
                    "Show Original"
                } else {
                    "Google Translate"
                }))
                .clicked()
            {
                if self.doc.translated() {
                    self.doc.replace(self.preview.scan.text.clone(), false);
                    self.preview.invalidate(&self.doc, false);
                    self.error = None;
                } else {
                    self.translate(host);
                }
            }
            if translating {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "magnifyingglass", "Ctrl+F", self.doc.find.visible).clicked() {
                    self.toggle_find(!self.doc.find.visible);
                }
            });
        });
    }

    fn find_bar(&mut self, ui: &mut Ui, id: Id) {
        ui.horizontal(|ui| {
            if std::mem::take(&mut self.doc.find.focus) {
                select(
                    ui,
                    id,
                    CCursorRange::two(
                        CCursor::new(0),
                        CCursor::new(self.doc.find.query.chars().count()),
                    ),
                );
            }
            let width = (ui.available_width() - 204.).max(88.);
            let query = ui.add(
                TextEdit::singleline(&mut self.doc.find.query)
                    .id(id)
                    .desired_width(width)
                    .hint_text(tr("Find")),
            );
            if query.changed() {
                self.doc.changed();
            }
            let find = &self.doc.find;
            if !find.query.is_empty() {
                let current = find
                    .ranges
                    .iter()
                    .position(|r| *r == self.doc.selection)
                    .map_or(0, |i| i + 1);
                ui.label(
                    RichText::new(format!("{current}/{}", find.ranges.len()))
                        .small()
                        .color(style::SOFT),
                );
            }
            if icon_button(ui, "chevron.left", "Shift+F3", false).clicked() {
                self.doc.find(true);
            }
            if icon_button(ui, "chevron.right", "F3", false).clicked() {
                self.doc.find(false);
            }
            if ui.add(Button::new(tr("Done")).truncate()).clicked() {
                self.toggle_find(false);
            }
        });
    }

    fn text(&mut self, ui: &mut Ui, id: Id) {
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                let focus = std::mem::take(&mut self.doc.focus);
                if focus {
                    select(ui, id, self.doc.cursor());
                }
                let rows = (ui.available_height() / ui.text_style_height(&TextStyle::Monospace))
                    .floor() as usize;
                let output = TextEdit::multiline(self.doc.buffer())
                    .id(id)
                    .font(TextStyle::Monospace)
                    .desired_rows(rows.max(1))
                    .desired_width(f32::INFINITY)
                    .hint_text(tr(EMPTY))
                    .frame(false)
                    .show(ui);
                if let Some(range) = output.cursor_range {
                    if self.doc.selection != range.as_sorted_char_range() {
                        self.doc.selection = range.as_sorted_char_range();
                        ui.ctx().request_repaint();
                    }
                    if focus {
                        let caret = output
                            .galley
                            .pos_from_cursor(range.primary)
                            .translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(caret, Some(Align::Center));
                    }
                }
                if output.response.changed() {
                    // A late network response must never replace intervening edits.
                    self.translation = None;
                    self.error = None;
                    self.doc.changed();
                    self.preview.invalidate(&self.doc, true);
                    ui.ctx().request_repaint();
                }
                self.doc.checkpoint(ui.input(|input| input.time));
            });
    }

    fn codes(&mut self, ui: &mut Ui, command: &mut Option<Command>) {
        let codes = &self.preview.scan.codes;
        let label = if codes.len() == 1 {
            "QR Code"
        } else {
            "QR Codes"
        };
        ui.label(RichText::new(tr(label)).strong().small().color(style::SOFT));
        let mut hovered = None;
        ScrollArea::vertical().id_salt("qr").show(ui, |ui| {
            for (index, value) in codes.iter().enumerate() {
                let row = ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let copied = self.copied.is_some_and(|(i, _)| i == index);
                            if ui
                                .button(tr(if copied { "Copied!" } else { "Copy" }))
                                .clicked()
                            {
                                *command = Some(Command::CopyCode(index));
                            }
                            if let Some(url) = vision::web_url(value)
                                && ui
                                    .button(tr("Open Link"))
                                    .on_hover_text(url.as_str())
                                    .clicked()
                            {
                                *command = Some(Command::OpenCode(index));
                            }
                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    Label::new(RichText::new(value).monospace())
                                        .selectable(true)
                                        .truncate(),
                                )
                                .on_hover_text(value);
                            });
                        });
                    });
                });
                if row.response.contains_pointer() {
                    hovered = Some(index);
                }
            }
        });
        if hovered != self.hovered_code {
            self.hovered_code = hovered;
            ui.ctx().request_repaint();
        }
    }

    fn footer(&self, ui: &mut Ui, command: &mut Option<Command>) {
        let has_text = !self.doc.text().trim().is_empty();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(has_text || !self.preview.scan.codes.is_empty(), |ui| {
                    if style::primary(ui, "Copy  ⌘↩").clicked() {
                        *command = Some(Command::Copy);
                    }
                });
                if ui
                    .add_enabled(
                        has_text,
                        Button::new(tr("AI Search")).min_size(vec2(72., 28.)),
                    )
                    .on_hover_text("Google")
                    .clicked()
                {
                    *command = Some(Command::Search);
                }
                let [chars, words] = self.doc.counts;
                let counts = tr_format("%d chars · %d words", &[chars.into(), words.into()]);
                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(RichText::new(&counts).small().color(style::SOFT)).truncate(),
                    )
                    .on_hover_text(counts);
                });
            });
        });
    }
}

fn select(ui: &Ui, id: Id, cursor: CCursorRange) {
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(cursor));
    state.store(ui.ctx(), id);
    ui.memory_mut(|mem| mem.request_focus(id));
}

impl View for Results {
    fn layout(&self) -> Layout {
        let title = if self.preview.scan.codes.is_empty() {
            "Text Recognition"
        } else {
            "Text & QR Recognition"
        };
        let mut layout = Layout::window(Role::Result, tr(title), WINDOW[0], WINDOW[1]);
        layout.builder = layout.builder.with_always_on_top().with_taskbar(false);
        if let Some(position) = self.position {
            layout.builder = layout.builder.with_position(position);
        }
        layout
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        self.poll(ctx);
        let id = Id::new(("ocr", ctx.viewport_id()));
        let text = id.with("text");
        let query = id.with("query");
        let mut command = None;
        if self.shortcuts(ctx, text, query, &mut command) == Flow::Close {
            return Ok(Flow::Close);
        }
        let width = ctx.content_rect().width();
        egui::SidePanel::left(id.with("source"))
            .width_range(152.0..=(width - 348.).max(152.))
            .default_width((width * 0.34).min(380.))
            .frame(Frame::new().fill(style::STAGE).inner_margin(12))
            .show(ctx, |ui| {
                if self.preview.show(ui, &mut self.doc, self.hovered_code) {
                    command = Some(Command::Edit);
                }
            });
        let bar = || {
            Frame::new()
                .fill(style::BAR)
                .inner_margin(Margin::symmetric(12, 10))
        };
        TopBottomPanel::top(id.with("toolbar"))
            .frame(bar())
            .show(ctx, |ui| {
                self.toolbar(ui, host);
                if self.doc.find.visible {
                    self.find_bar(ui, query);
                }
                if let Some(error) = &self.error {
                    let mut dismiss = false;
                    ui.horizontal(|ui| {
                        dismiss = icon_button(ui, "xmark", "Close", false).clicked();
                        ui.add(
                            Label::new(RichText::new(error).color(Color32::LIGHT_RED)).truncate(),
                        )
                        .on_hover_text(error);
                    });
                    if dismiss {
                        self.error = None;
                    }
                }
            });
        TopBottomPanel::bottom(id.with("actions"))
            .frame(bar())
            .show(ctx, |ui| self.footer(ui, &mut command));
        if !self.preview.scan.codes.is_empty() {
            let limit = if ctx.content_rect().height() < 420. {
                2
            } else {
                3
            };
            let rows = self.preview.scan.codes.len().min(limit) as f32;
            TopBottomPanel::bottom(id.with("codes"))
                .frame(bar())
                .exact_height(40. + rows * 34.)
                .show(ctx, |ui| self.codes(ui, &mut command));
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(style::PANEL).inner_margin(14))
            .show(ctx, |ui| self.text(ui, text));
        if let Some(command) = command {
            match self.execute(command, host) {
                Ok(flow) => return Ok(flow),
                Err(error) => self.error = Some(format!("{error:#}")),
            }
            ctx.request_repaint();
        }
        Ok(Flow::Keep)
    }
}
