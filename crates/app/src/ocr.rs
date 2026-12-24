//! OCR and QR results. Reading the image is local. Only the translation
//! command or an explicit search/link action can contact a remote service.
mod document;
mod preview;
pub(crate) use preview::annotations as translation_annotations;
#[cfg(test)]
mod tests;

use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform::{self, clipboard, desktop},
    preferences::Prefs,
    settings,
};
use anyhow::{Context as _, Result};
use document::Document;
use egui::{
    self, Align, Button, Color32, Context, Event, FontId, Frame, Id, Key, Label, Margin, Modifiers,
    RichText, ScrollArea, TextEdit, TextStyle, TopBottomPanel, Ui,
    text::{CCursor, CCursorRange},
};
use image::RgbaImage;
pub(crate) use preview::Preview;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;
use winshot_resources::{icon_button, tr, tr_format};
use winshot_vision::{self as vision, LANGUAGES};

const EMPTY: &str = "(No text detected in the selected area)";
const TARGET: &str = "translateTargetLang";
const WINDOW: [f32; 2] = [720., 460.];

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
        let locale = self.prefs.language().to_owned();
        self.job(
            move || {
                let scan = vision::scan_with_languages(&image, &[&locale])
                    .with_context(|| tr("Text Recognition"))?;
                Ok(Preview::new(image, scan))
            },
            move |app, preview| {
                app.deliver_ocr(preview, target);
                Ok(())
            },
        );
    }

    pub(crate) fn deliver_ocr(&mut self, preview: Preview, target: Option<String>) {
        if self.is_quitting() {
            return;
        }
        let delivery = Delivery::from_prefs(&self.prefs, target.is_some());
        let mut error = None;
        if delivery.copy && !self.isolated {
            let value = preview.scan.copy_text();
            if value.is_empty() && !delivery.show {
                self.notice(tr(EMPTY), false);
            } else if !value.is_empty()
                && let Err(err) = clipboard::copy_text(&value)
            {
                // Keep the result available if another app owns the clipboard.
                error = Some(format!("{err:#}"));
            }
        }
        if delivery.show || error.is_some() {
            let mut view = Results::new(preview, self, target);
            view.error = error;
            self.dismiss(Role::OcrResult);
            self.open(view);
        }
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
    translation: Option<Translation>,
    appearance: Option<egui::Theme>,
    bindings: winshot_canvas::Shortcuts,
    error: Option<String>,
    copied: Option<(usize, Instant)>,
    hovered_code: Option<usize>,
    position: Option<egui::Pos2>,
}

struct Translation {
    task: Task<String>,
    // Dropping this handle cancels future batches and retries, including
    // when the window closes or the user changes their mind mid-request.
    _lifetime: Arc<()>,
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
            appearance: None,
            bindings: settings::canvas_shortcuts(&host.prefs),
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
        let lifetime = Arc::new(());
        let weak = Arc::downgrade(&lifetime);
        self.translation = Some(Translation {
            task: Task::start(move || {
                vision::translate_while(&source, target, || weak.strong_count() > 0)
            }),
            _lifetime: lifetime,
        });
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(task) = &self.translation {
            if let Some(value) = task.task.poll() {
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
            // Leave extra modifiers available to user-defined editor shortcuts.
            let mut consume = |held: Modifiers, wanted: Key| {
                let before = input.events.len();
                input.events.retain(|event| {
                    !matches!(event, Event::Key {
                    pressed: true, key, modifiers, ..
                } if *key == wanted && modifiers.matches_exact(held))
                });
                before != input.events.len()
            };
            if consume(ctrl, Key::W) {
                return Flow::Close;
            }
            if !popup && self.doc.find.visible && consume(Modifiers::NONE, Key::Escape) {
                self.toggle_find(false);
            }
            if consume(ctrl, Key::Enter) {
                *command = Some(Command::Copy);
            } else if consume(ctrl, Key::F) {
                self.toggle_find(true);
            } else if consume(shift, Key::F3)
                || consume(ctrl | shift, Key::G)
                || (finding && consume(shift, Key::Enter))
            {
                self.doc.find(true);
            } else if consume(Modifiers::NONE, Key::F3)
                || consume(ctrl, Key::G)
                || (finding && consume(Modifiers::NONE, Key::Enter))
            {
                self.doc.find(false);
            } else if editing {
                let held = input.modifiers;
                input.events.retain(|event| {
                    let (key, modifiers) = match event {
                        Event::Key {
                            key,
                            modifiers,
                            pressed: true,
                            ..
                        } => (*key, *modifiers),
                        // egui-winit converts these keys to clipboard events.
                        Event::Copy => (Key::C, held),
                        Event::Cut => (Key::X, held),
                        Event::Paste(_) => (Key::V, held),
                        _ => return true,
                    };
                    let matches = |binding: &egui::KeyboardShortcut| {
                        key == binding.logical_key && modifiers.matches_exact(binding.modifiers)
                    };
                    let undo = self.bindings.undo.iter().any(matches);
                    if undo || self.bindings.redo.iter().any(matches) {
                        if self.doc.undo(!undo) {
                            self.translation = None;
                            self.error = None;
                            self.preview.invalidate(&self.doc, false);
                        }
                        return false;
                    }
                    // Suppress TextEdit's separate undo stack when the default
                    // command was removed or rebound. It loses translated state.
                    !(key == Key::Z
                        && (modifiers.matches_exact(ctrl) || modifiers.matches_exact(ctrl | shift))
                        || key == Key::Y && modifiers.matches_exact(ctrl))
                });
            }
            Flow::Keep
        })
    }

    fn toolbar(&mut self, ui: &mut Ui, host: &mut Host) {
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let label = tr("Translate to:");
            let secondary = ui.visuals().weak_text_color();
            let label_width = ui
                .painter()
                .layout_no_wrap(label.clone(), FontId::proportional(12.), secondary)
                .size()
                .x;
            if width > 314. + label_width {
                ui.label(RichText::new(&label).size(12.).color(secondary));
            }
            let last = self.target;
            egui::ComboBox::from_id_salt("translation-language")
                .selected_text(tr(language(self.target).1))
                .width((ui.available_width() - 218.).clamp(92., 150.))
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
            if ui
                .add_enabled_ui(enabled, |ui| {
                    ui.add_sized([100., 24.], Button::new(tr(label)).truncate())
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
                ui.add(egui::Spinner::new().size(16.));
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let [chars, words] = self.doc.counts;
                let counts = tr_format("%d chars · %d words", &[chars.into(), words.into()]);
                let gray = if ui.visuals().dark_mode { 115 } else { 114 };
                ui.add(
                    Label::new(
                        RichText::new(&counts)
                            .size(11.)
                            .color(Color32::from_gray(gray)),
                    )
                    .truncate(),
                )
                .on_hover_text(counts);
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
            let width = (ui.available_width() - 188.).clamp(78., 180.);
            let query = ui.add(
                TextEdit::singleline(&mut self.doc.find.query)
                    .id(id)
                    .font(FontId::proportional(12.))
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
                        .color(ui.visuals().weak_text_color()),
                );
            }
            if ui
                .add_sized([24., 24.], Button::new("‹"))
                .on_hover_text("Shift+F3")
                .clicked()
            {
                self.doc.find(true);
            }
            if ui
                .add_sized([24., 24.], Button::new("›"))
                .on_hover_text("F3")
                .clicked()
            {
                self.doc.find(false);
            }
            if ui
                .add_sized([50., 24.], Button::new(tr("Done")).truncate())
                .clicked()
            {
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
        ui.label(
            RichText::new(tr(label))
                .strong()
                .size(12.)
                .color(ui.visuals().weak_text_color()),
        );
        let mut hovered = None;
        ScrollArea::vertical()
            .id_salt("qr")
            .max_height(102.)
            .show(ui, |ui| {
                for (index, value) in codes.iter().enumerate() {
                    let row = ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_min_height(30.);
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                let copied = self.copied.is_some_and(|(i, _)| i == index);
                                if ui
                                    .add_sized(
                                        [56., 24.],
                                        Button::new(tr(if copied { "Copied!" } else { "Copy" }))
                                            .truncate(),
                                    )
                                    .clicked()
                                {
                                    *command = Some(Command::CopyCode(index));
                                }
                                if let Some(url) = vision::web_url(value)
                                    && ui
                                        .add_sized(
                                            [86., 24.],
                                            Button::new(tr("Open Link")).truncate(),
                                        )
                                        .on_hover_text(url.as_str())
                                        .clicked()
                                {
                                    *command = Some(Command::OpenCode(index));
                                }
                                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                    let id = ui.make_persistent_id("code");
                                    let font = FontId::monospace(12.);
                                    let width = (ui.available_width() - 6.).max(1.);
                                    let short;
                                    let mut shown: &str = if ui.memory(|m| m.has_focus(id)) {
                                        value
                                    } else {
                                        short = settings::truncate_middle(value, |text| {
                                            ui.painter()
                                                .layout_no_wrap(
                                                    text.into(),
                                                    font.clone(),
                                                    ui.visuals().text_color(),
                                                )
                                                .size()
                                                .x
                                                <= width - 4.
                                        });
                                        &short
                                    };
                                    let field = ui
                                        .add(
                                            TextEdit::singleline(&mut shown)
                                                .id(id)
                                                .font(font)
                                                .frame(false)
                                                .desired_width(width)
                                                .margin(egui::Margin::symmetric(2, 0)),
                                        )
                                        .on_hover_text(value);
                                    if field.gained_focus() || field.lost_focus() {
                                        ui.ctx().request_repaint();
                                    }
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

    fn footer(&mut self, ui: &mut Ui, command: &mut Option<Command>) {
        let has_text = !self.doc.text().trim().is_empty();
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            let copy = tr("Copy  ⌘↩");
            let copy_width = ui
                .painter()
                .layout_no_wrap(copy.clone(), FontId::proportional(12.), Color32::WHITE)
                .size()
                .x;
            let button_width =
                (copy_width + 16.).clamp(100., ui.available_width().max(246.) - 146.);
            let label = RichText::new(&copy).size(12.);
            let button = if ui.input(|i| i.focused) {
                Button::new(label.color(Color32::WHITE)).fill(ui.visuals().selection.bg_fill)
            } else {
                Button::new(label)
            };
            if ui
                .add_enabled_ui(has_text || !self.preview.scan.codes.is_empty(), |ui| {
                    ui.add_sized([button_width, 24.], button.truncate())
                        .on_hover_text(copy)
                })
                .inner
                .clicked()
            {
                *command = Some(Command::Copy);
            }
            if ui
                .add_enabled_ui(has_text, |ui| {
                    ui.add_sized([100., 24.], Button::new(tr("AI Search")).truncate())
                })
                .inner
                .on_hover_text("Google")
                .clicked()
            {
                *command = Some(Command::Search);
            }
            if icon_button(ui, "magnifyingglass", "Ctrl+F", self.doc.find.visible).clicked() {
                // Keyboard and mouse both reach Find, including on touch screens.
                self.toggle_find(!self.doc.find.visible);
            }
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
    fn preferences_changed(&mut self, prefs: &Prefs) {
        self.bindings = settings::canvas_shortcuts(prefs);
    }

    fn layout(&self) -> Layout {
        let title = if self.preview.scan.codes.is_empty() {
            "Text Recognition"
        } else {
            "Text & QR Recognition"
        };
        let mut layout = Layout::window(Role::OcrResult, tr(title), WINDOW[0], WINDOW[1]);
        layout.builder = layout
            .builder
            .with_always_on_top()
            .with_taskbar(false)
            .with_min_inner_size([480., 300.]);
        if let Some(position) = self.position {
            layout.builder = layout.builder.with_position(position);
        }
        layout
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        let first = self.appearance.is_none();
        let theme = ctx.system_theme().unwrap_or(egui::Theme::Dark);
        let dark = theme == egui::Theme::Dark;
        let gray = |d, l| Color32::from_gray(if dark { d } else { l });
        let surface = gray(38, 246);
        if self.appearance != Some(theme) {
            self.appearance = Some(theme);
            settings::apply_windows_theme(ctx, theme, host.current_hwnd);
            ctx.style_mut(|style| {
                style
                    .text_styles
                    .insert(TextStyle::Monospace, FontId::monospace(13.));
                style.spacing.interact_size.y = 24.;
                let v = &mut style.visuals;
                v.panel_fill = surface;
                v.weak_text_color = Some(gray(160, 94));
                v.widgets.noninteractive.bg_stroke.color = gray(59, 218);
                v.widgets.noninteractive.fg_stroke.color = gray(223, 30);
                v.widgets.inactive.fg_stroke.color = gray(223, 30);
                v.widgets.inactive.weak_bg_fill = gray(55, 255);
                v.widgets.inactive.bg_fill = gray(55, 255);
            });
        }
        self.poll(ctx);
        if std::mem::take(&mut self.doc.fonts_dirty) {
            if first && !self.preview.scan.codes.is_empty() {
                let mut sample = self.doc.text().to_owned();
                for code in &self.preview.scan.codes {
                    sample.push_str(code);
                }
                crate::style::ensure_script_fonts(ctx, &sample);
            } else {
                crate::style::ensure_script_fonts(ctx, self.doc.text());
            }
        }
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
            .default_width(240.)
            .frame(Frame::new().fill(gray(28, 184)).inner_margin(12))
            .show(ctx, |ui| {
                if self.preview.show(ui, &mut self.doc, self.hovered_code) {
                    command = Some(Command::Edit);
                }
            });
        let bar = |padding| {
            Frame::new()
                .fill(surface)
                .inner_margin(Margin::symmetric(12, padding))
        };
        TopBottomPanel::top(id.with("toolbar"))
            .frame(bar(14))
            .exact_height(52.)
            .show(ctx, |ui| self.toolbar(ui, host));
        if self.doc.find.visible {
            TopBottomPanel::top(id.with("find"))
                .frame(bar(4))
                .exact_height(32.)
                .show(ctx, |ui| self.find_bar(ui, query));
        }
        if self.error.is_some() {
            TopBottomPanel::top(id.with("error"))
                .frame(bar(4))
                .show(ctx, |ui| {
                    if let Some(error) = &self.error {
                        let mut dismiss = false;
                        ui.horizontal(|ui| {
                            dismiss = icon_button(ui, "xmark", "Close", false).clicked();
                            ui.add(
                                Label::new(RichText::new(error).color(ui.visuals().error_fg_color))
                                    .truncate(),
                            )
                            .on_hover_text(error);
                        });
                        if dismiss {
                            self.error = None;
                        }
                    }
                });
        }
        TopBottomPanel::bottom(id.with("actions"))
            .frame(bar(12))
            .exact_height(52.)
            .show(ctx, |ui| self.footer(ui, &mut command));
        if !self.preview.scan.codes.is_empty() {
            // Keep the editor usable at the minimum window height.
            let limit = (ctx.available_rect().height() - 72.).clamp(72., 168.);
            let height = 46. + self.preview.scan.codes.len() as f32 * 36.;
            TopBottomPanel::bottom(id.with("codes"))
                .frame(bar(9))
                .exact_height(height.min(limit))
                .show(ctx, |ui| self.codes(ui, &mut command));
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(surface).inner_margin(14))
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
