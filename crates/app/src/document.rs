//! The same editable document backs the overlay, detached editor, history
//! and project files. Preview the adjustments under editable marks. For output,
//! composite the marks onto the original pixels, adjust once and frame last.
use crate::settings::{ToolAction, ToolbarAction, tool_action};
use crate::{
    host::Host,
    operations::Task,
    output::{Output, Source, image_dialog},
    platform::{clipboard, share},
    preferences::Prefs,
    settings::configure_canvas,
    style,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use egui::{self, Key, Rect, TextureHandle, Ui};
use image::RgbaImage;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use winshot_canvas::{Canvas, CanvasEvent, RedactKind};
use winshot_imaging::{Beautify, Effects};
use winshot_resources::tr;
use winshot_storage::{Export, Project, encode_image, load_image};
use winshot_vision as vision;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    Output(Output),
    Ocr,
    Translate,
    Retranslate,
    Share,
    Close,
    Detach,
    Move,
    Scroll,
    Record,
    Project,
    ProjectAs,
    Done,
    Crop,
    CropOptions,
    FlipH,
    FlipV,
    AddCapture,
    Paste,
    Adjust,
}

#[derive(Clone, Copy, Default)]
struct CopyGuard {
    down: bool,
    last_release: Option<f64>,
    blocked: bool,
    move_button: Option<Rect>,
}

fn copy_guard_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::new(("document copy guard", ctx.viewport_id()))
}

enum CopyInput {
    Primary(egui::Pos2, bool),
    Copy,
}

impl CopyGuard {
    fn track(&mut self, events: &[CopyInput], time: f64, accepts: impl Fn(egui::Pos2) -> bool) {
        self.blocked = events.iter().any(|event| matches!(event, CopyInput::Copy));
        for event in events {
            match *event {
                CopyInput::Primary(pos, true) => self.down = accepts(pos),
                CopyInput::Primary(_, false) if std::mem::take(&mut self.down) => {
                    self.last_release = Some(time);
                }
                CopyInput::Copy if self.last_release.is_none_or(|last| time - last >= 0.25) => {
                    self.blocked = false;
                }
                _ => {}
            }
        }
    }
}

fn control_key(event: &egui::Event, expected: Key) -> bool {
    matches!(
        event,
        egui::Event::Key { key, pressed: true, modifiers, .. }
            if *key == expected && modifiers.command_only()
    )
}

fn is_copy_key(event: &egui::Event, modifiers: egui::Modifiers) -> bool {
    match event {
        egui::Event::Copy => modifiers.is_none() || modifiers.command_only(),
        _ => control_key(event, Key::C),
    }
}
pub(crate) enum Completion {
    Background(Project),
    Ocr(Box<crate::ocr::Preview>),
}
enum Change {
    Text(Vec<[f32; 4]>),
    Redact(Vec<[f32; 4]>),
    Background(RgbaImage),
    Ocr(Box<crate::ocr::Preview>),
    Picture(RgbaImage, String),
    Translation(Vec<winshot_canvas::Annotation>),
}
struct Pending {
    key: usize,
    task: Task<Change>,
    message: &'static str,
}
const RECOGNIZING_TEXT: &str = "Recognizing text...";

use frame::Preview;

struct WindowImage {
    key: usize,
    pixels: RgbaImage,
    inverted: std::sync::OnceLock<RgbaImage>,
}

fn inverted(pixels: &RgbaImage) -> RgbaImage {
    Effects {
        invert: true,
        ..Default::default()
    }
    .adjust(pixels)
}

/// The exact edit revision that a pending save represents. Background pixels
/// are immutable and shared, so this stays small even for a large project.
#[derive(Clone, Default)]
pub(crate) struct SavedState {
    revision: u64,
    effects: Effects,
    inactive_frame: Option<Beautify>,
    picture: Option<Arc<RgbaImage>>,
}

impl PartialEq for SavedState {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.effects == other.effects
            && self.inactive_frame == other.inactive_frame
            && match (&self.picture, &other.picture) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

pub struct Document {
    pub canvas: Canvas,
    pub source: Source,
    pub effects: Effects,
    pub background: Option<Arc<RgbaImage>>,
    pub frame_options: bool,
    pub swatches: Vec<TextureHandle>,
    pub effect_swatches: Vec<TextureHandle>,
    pub appearance: appearance::Appearance,
    pub is_window: bool,
    pub fallback: bool,
    original: SavedState,
    extra_edit: serde_json::Map<String, Value>,
    window_image: Option<WindowImage>,
    adjusted: Option<(usize, Effects)>,
    preview: Option<Preview>,
    pending: Option<Pending>,
    removal_requested: bool,
    sharing: Option<share::Share>,
}

pub(crate) mod appearance;
pub mod buttons;
mod frame;
#[cfg(test)]
mod tests;

impl Document {
    pub fn from_project(project: Project, prefs: &Prefs, editor: bool) -> Result<Self> {
        let Project {
            image,
            scale,
            flattened,
            annotations,
            mut edit,
        } = project;
        let mut canvas = Canvas::with_scale(image, f64::from(scale));
        let mut effects = Effects::default();
        let mut extra_edit = serde_json::Map::new();
        let mut fallback = false;
        let mut background = None;
        // Extract a potentially large background before cloning the small
        // settings object. Keep the original PNG for lossless project saves.
        let background_png = match edit.get_mut("customBeautifyBackgroundPNG").map(Value::take) {
            Some(Value::String(png)) => Some(png),
            _ => None,
        };
        let restore = (|| -> Result<()> {
            if !edit.is_null() {
                ensure!(edit.is_object(), "Invalid edit settings");
                effects = serde_json::from_value::<Effects>(edit.clone())?.normalized();
                // Older Rust projects stored inversion in a Rust-only field.
                // WPF represents it in the image, like a flip or a crop.
                if std::mem::take(&mut effects.invert) {
                    canvas = Canvas::with_scale(inverted(canvas.base()), f64::from(scale));
                }
                // Forward-compatible metadata should survive a load/save round trip.
                let known = serde_json::to_value(&effects)?;
                for (key, value) in edit.as_object().unwrap() {
                    if known.get(key).is_none()
                        && !matches!(
                            key.as_str(),
                            "measureCalibration" | "customBeautifyBackgroundPNG"
                        )
                    {
                        extra_edit.insert(key.clone(), value.clone());
                    }
                }
            }
            if !annotations.is_null() {
                canvas.load_annotations(annotations)?;
            }
            if let Some(value) = edit.get("measureCalibration").filter(|v| !v.is_null()) {
                canvas.restore_calibration(serde_json::from_value(value.clone())?);
            }
            if let Some(raw) = &background_png {
                ensure!(
                    raw.len() <= 128 * 1024 * 1024,
                    "Background picture is too large"
                );
                let png = STANDARD.decode(raw)?;
                background = Some(Arc::new(winshot_storage::decode_png(&png)?.0));
            }
            Ok(())
        })();
        if let Err(cause) = restore {
            let pixels = flattened
                .with_context(|| format!("Could not restore the editable capture. {cause:#}"))?;
            canvas = Canvas::with_scale(pixels, scale as f64);
            effects = Effects::default();
            extra_edit.clear();
            background = None;
            fallback = true;
        }
        configure_canvas(&mut canvas, prefs);
        canvas.config.grow_to_fit = editor;
        let saved_frame = if fallback {
            None
        } else {
            Beautify::from_edit_state(&edit)
        };
        let is_window = saved_frame.as_ref().is_some_and(|b| b.is_window_snap);
        let appearance = appearance::Appearance::for_editor(
            prefs,
            saved_frame,
            background.as_ref(),
            background_png,
        );
        if effects.beautify.is_none() {
            background = None;
        }
        let mut document = Self {
            canvas,
            source: Source::default(),
            effects,
            original: SavedState::default(),
            extra_edit,
            background,
            window_image: None,
            frame_options: false,
            swatches: vec![],
            effect_swatches: vec![],
            appearance,
            adjusted: None,
            preview: None,
            pending: None,
            removal_requested: false,
            sharing: None,
            is_window,
            fallback,
        };
        document.saved();
        Ok(document)
    }
    pub fn capture(image: RgbaImage, scale: f32, source: Source, prefs: &Prefs) -> Result<Self> {
        let mut project = Project::new(image);
        project.scale = scale;
        let mut doc = Self::from_project(project, prefs, false)?;
        doc.restore_defaults(prefs);
        doc.source = source;
        Ok(doc)
    }
    /// A plain file or clipboard image starts with the current capture look.
    /// Loading a project or history entry uses its own saved edits instead.
    pub fn import(project: Project, prefs: &Prefs) -> Result<Self> {
        let mut doc = Self::from_project(project, prefs, true)?;
        doc.restore_defaults(prefs);
        doc.saved();
        Ok(doc)
    }
    pub fn dirty(&self) -> bool {
        self.canvas.is_editing_text() || self.save_state() != self.original
    }
    pub(crate) fn save_state(&self) -> SavedState {
        SavedState {
            revision: self.canvas.revision(),
            effects: self.effects.clone(),
            inactive_frame: self
                .effects
                .beautify
                .is_none()
                .then(|| self.inactive_frame()),
            picture: self.frame_picture().cloned(),
        }
    }
    pub(crate) fn mark_saved(&mut self, snapshot: SavedState) {
        self.original = snapshot;
    }
    pub fn saved(&mut self) {
        self.mark_saved(self.save_state());
    }
    fn inactive_frame(&self) -> Beautify {
        let mut frame = self.appearance.frame.clone();
        // A reselected area can cease to be a window while the controls are off.
        frame.is_window_snap = self.is_window;
        frame
    }
    fn frame_picture(&self) -> Option<&Arc<RgbaImage>> {
        if self.effects.beautify.is_some() {
            self.background.as_ref()
        } else if self.appearance.owns_frame && self.appearance.custom {
            self.appearance.picture.as_ref()
        } else {
            None
        }
    }
    pub fn size(&self) -> (u32, u32) {
        let size = self.canvas.base().dimensions();
        self.effects
            .beautify
            .as_ref()
            .map(|b| b.dimensions(size, self.canvas.scale() as f32))
            .unwrap_or(size)
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(crate) fn recognizing_text(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|work| work.message == RECOGNIZING_TEXT)
    }
    /// Keep active tools and undo history anchored to the frozen desktop.
    pub fn reselect(&mut self, image: RgbaImage, dx: i32, dy: i32) {
        self.cancel_pending();
        self.canvas.reselect(image, dx, dy);
        self.adjusted = None;
        self.preview = None;
        self.window_image = None;
    }
    pub fn set_window_image(&mut self, pixels: RgbaImage) {
        if self.canvas.base().dimensions() == pixels.dimensions() {
            self.window_image = Some(WindowImage {
                key: self.canvas.source_id(),
                pixels,
                inverted: Default::default(),
            });
            self.adjusted = None;
            self.preview = None;
        }
    }
    fn source_pixels(&self) -> &RgbaImage {
        if self.effects.beautify.is_some()
            && let Some(window) = &self.window_image
            && window.key == self.canvas.source_id()
        {
            return if self.canvas.is_inverted() {
                window.inverted.get_or_init(|| inverted(&window.pixels))
            } else {
                &window.pixels
            };
        }
        self.canvas.base()
    }
    pub fn detach(&mut self) {
        self.canvas.reset_view();
        self.preview = None;
        self.swatches.clear();
        self.effect_swatches.clear();
        self.sharing = None;
        if let Some(window) = self.window_image.take()
            && window.key == self.canvas.source_id()
            && self.effects.beautify.is_some()
        {
            let pixels = if self.canvas.is_inverted() {
                window
                    .inverted
                    .into_inner()
                    .unwrap_or_else(|| inverted(&window.pixels))
            } else {
                window.pixels
            };
            self.canvas.replace_base(pixels);
            self.adjusted = None;
        }
    }
    fn adjust(&mut self) -> Result<()> {
        let base = self.source_pixels().as_ptr() as usize;
        let mut colors = self.effects.clone();
        colors.beautify = None;
        if self
            .adjusted
            .as_ref()
            .is_some_and(|(key, e)| *key == base && *e == colors)
        {
            return Ok(());
        }
        if colors.has_adjustments() || base != self.canvas.base_id() {
            self.canvas
                .set_display_base(Some(colors.adjust(self.source_pixels())))?;
        } else if self
            .adjusted
            .as_ref()
            .is_some_and(|(key, e)| *key != base || e.has_adjustments())
        {
            self.canvas.set_display_base(None)?;
        }
        self.adjusted = Some((base, colors));
        Ok(())
    }
    fn snapped_source(&self) -> Option<&RgbaImage> {
        let source = self.source_pixels();
        (!std::ptr::eq(source, self.canvas.base())).then_some(source)
    }

    fn processed_image(&self) -> Result<RgbaImage> {
        let mut image = self.canvas.render_source(self.snapped_source());
        if self.effects.has_adjustments() {
            self.effects.adjust_in_place(&mut image);
        }
        if let Some(frame) = &self.effects.beautify {
            return Ok(frame.render(
                &image,
                self.background.as_deref(),
                self.canvas.scale() as f32,
            )?);
        }
        Ok(image)
    }

    pub fn project(&mut self) -> Result<Project> {
        self.canvas.commit_text();
        let scale = self.canvas.scale() as f32;
        let dormant = self.effects.beautify.is_none() && self.appearance.owns_frame;
        let mut edit = if dormant {
            let mut settings = self.effects.clone();
            settings.beautify = Some(self.inactive_frame());
            let mut saved = serde_json::to_value(settings)?;
            saved["beautifyEnabled"] = json!(false);
            saved
        } else {
            serde_json::to_value(&self.effects)?
        };
        if self.effects.beautify.is_none() && self.is_window {
            edit["beautifyIsWindowSnap"] = Value::Bool(true);
        }
        if let Some(fields) = edit.as_object_mut() {
            fields.extend(self.extra_edit.clone());
        }
        if let Some(calibration) = self.canvas.calibration() {
            edit["measureCalibration"] = json!(calibration);
        }
        if let Some(background) = self.frame_picture() {
            edit["beautifyStyleIndex"] = json!(-1);
            edit["customBeautifyBackgroundPNG"] =
                Value::String(self.appearance.encoded_picture(background)?);
        }
        if self.effects.is_identity()
            && !dormant
            && self.extra_edit.is_empty()
            && edit.get("measureCalibration").is_none()
        {
            edit = Value::Null;
        }
        let annotations = self
            .canvas
            .annotations_json_for_source(self.snapped_source())?;
        let rendered = if !edit.is_null() || annotations.as_array().is_some_and(|a| !a.is_empty()) {
            Some(self.processed_image()?)
        } else {
            None
        };
        Ok(Project {
            image: self.source_pixels().clone(),
            scale,
            annotations,
            edit,
            flattened: rendered,
        })
    }
    pub fn paste(&mut self) -> Result<()> {
        if !self.canvas.paste() {
            self.canvas.paste_image(clipboard::image(false)?);
        }
        Ok(())
    }
    pub fn share(&mut self, host: &Host, overlay: bool) -> Result<Project> {
        ensure!(!host.isolated, "Sharing is disabled during a self-test");
        let project = self.project()?;
        let options = if overlay {
            winshot_storage::Export {
                source_scale: project.scale,
                ..Default::default()
            }
        } else {
            host.prefs.export_options(project.scale)
        };
        self.sharing = Some(share::image(
            project.composite(),
            options,
            host.prefs
                .text("filenameTemplate", winshot_storage::DEFAULT_TEMPLATE),
            host.current_hwnd,
        )?);
        Ok(project)
    }
    pub fn begin_redaction(&mut self, kind: RedactKind, prefs: &Prefs) {
        self.cancel_pending();
        let mode = match kind {
            RedactKind::AllText => vision::Redaction::Text,
            RedactKind::SensitiveText => vision::Redaction::Pii,
            RedactKind::Faces => vision::Redaction::Faces,
            RedactKind::People => vision::Redaction::People,
        };
        let img = self.canvas.render();
        let enabled = prefs.get::<Vec<String>>("enabledRedactTypes");
        let locale = prefs.language().to_owned();
        let scale = self.canvas.scale();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Auto-Redact",
            task: Task::start(move || {
                let filter = enabled
                    .as_ref()
                    .map(|v| v.iter().map(String::as_str).collect::<Vec<_>>());
                let boxes = vision::redact_with_options_scaled(
                    &img,
                    mode,
                    filter.as_deref(),
                    &[&locale],
                    scale,
                )?;
                Ok(Change::Redact(
                    boxes.into_iter().map(|r| r.xywh()).collect(),
                ))
            }),
        });
    }
    pub fn raw_composite(&mut self) -> RgbaImage {
        self.canvas.commit_text();
        self.canvas.render_source(None)
    }

    pub fn recognize(&mut self, prefs: &Prefs) {
        self.cancel_pending();
        let image = self.raw_composite();
        let locale = prefs.language().to_owned();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: RECOGNIZING_TEXT,
            task: Task::start(move || {
                let scan = vision::scan_with_languages(&image, &[&locale])
                    .with_context(|| tr("Text Recognition"))?;
                Ok(Change::Ocr(Box::new(crate::ocr::Preview::new(image, scan))))
            }),
        });
    }

    fn removal_input(&mut self, overlay: bool) -> Result<RgbaImage> {
        if overlay {
            self.canvas.commit_text();
            self.processed_image()
        } else {
            Ok(self.raw_composite())
        }
    }

    fn remove_background(&mut self, overlay: bool) -> Result<()> {
        self.cancel_pending();
        let img = self.removal_input(overlay)?;
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Remove Background",
            task: Task::start(move || Ok(Change::Background(vision::remove_background(&img)?))),
        });
        Ok(())
    }
    fn cancel_pending(&mut self) -> bool {
        if self.pending.take().is_none() {
            return false;
        }
        self.canvas.cancel_text_recognition();
        true
    }

    /// The Translate tool edits the image in place. The OCR tool has its own
    /// text window. Preserve censors when re-reading a translated selection.
    pub fn translate(&mut self, host: &Host, target: String, replace: bool) -> Result<()> {
        self.cancel_pending();
        if !replace && self.canvas.has_translation() {
            self.canvas.set_translation(vec![]);
            return Ok(());
        }
        ensure!(
            !host.isolated,
            "Online translation is disabled in isolated mode"
        );
        self.canvas.commit_text();
        self.adjust()?;
        let img = self.canvas.render_without_translation();
        let locale = host.prefs.language().to_owned();
        let scale = self.canvas.scale();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Translating...",
            task: Task::start(move || {
                let scan = vision::scan_with_languages(&img, &[&locale])?;
                ensure!(
                    !scan.text.trim().is_empty(),
                    "{}",
                    tr("(No text detected in the selected area)")
                );
                let text = vision::translate(&scan.text, &target)?;
                Ok(Change::Translation(crate::ocr::translation_annotations(
                    &img, &scan, &text, scale,
                )?))
            }),
        });
        Ok(())
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        app: &mut Host,
        overlay: bool,
    ) -> Result<Option<Completion>> {
        if std::mem::take(&mut self.removal_requested) {
            self.remove_background(overlay)?;
        }
        let mut completed = None;
        for event in self.canvas.take_events() {
            match event {
                CanvasEvent::RecognizeText => {
                    if self.pending.is_none() {
                        let img = self.canvas.base().clone();
                        let locale = winshot_resources::language();
                        self.pending = Some(Pending {
                            key: self.canvas.base_id(),
                            message: RECOGNIZING_TEXT,
                            task: Task::start(move || {
                                Ok(Change::Text(vision::text_boxes(&img, &[&locale])?))
                            }),
                        });
                    } else {
                        self.canvas.cancel_text_recognition();
                    }
                }
                CanvasEvent::PrepareRedaction => vision::prepare_redaction(),
                CanvasEvent::Redact(kind) => self.begin_redaction(kind, &app.prefs),
                CanvasEvent::PickStampImage => {
                    if let Some(path) = image_dialog().pick_file() {
                        self.canvas.set_stamp_image(load_image(&path)?);
                    }
                }
                CanvasEvent::SettingsChanged => app.prefs.merge(self.canvas.settings().to_json()),
                CanvasEvent::ColorPicked(_) => {}
            }
        }
        if let Some(work) = self.pending.as_ref() {
            if let Some(result) = work.task.poll() {
                let key = work.key;
                self.pending = None;
                if result.is_err() || key != self.canvas.base_id() {
                    self.canvas.cancel_text_recognition();
                }
                if key != self.canvas.base_id() {
                    return Ok(None);
                }
                match result? {
                    Change::Text(lines) => self.canvas.set_text_lines(&lines),
                    Change::Translation(lines) => self.canvas.set_translation(lines),
                    Change::Redact(boxes) => {
                        if boxes.is_empty() {
                            app.notice(tr("Nothing found"), false);
                        }
                        self.canvas.redact_all(&boxes);
                    }
                    Change::Background(pixels) => {
                        // A cutout is an independent output. Do not reattach the clear
                        // source or any of its editable layers to this new image.
                        let mut project = Project::new(pixels);
                        project.scale = self.canvas.scale() as f32;
                        completed = Some(Completion::Background(project));
                    }
                    Change::Ocr(preview) => completed = Some(Completion::Ocr(preview)),
                    Change::Picture(pixels, png) => self.apply_picture(app, pixels, png),
                }
                ctx.request_repaint();
            } else {
                egui::Area::new(egui::Id::new(("processing", ctx.viewport_id())))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .show(ctx, |ui| {
                        style::surface().inner_margin(12).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(tr(work.message));
                            });
                        });
                    });
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        self.appearance.remember(&mut app.prefs, &self.effects);
        self.appearance.adjustments_changed = false;
        self.appearance.frame_changed = false;
        Ok(completed)
    }
    pub fn invalidate_preview(&mut self) {
        self.preview = None;
    }
    pub fn remember(&self, app: &mut Host) {
        self.appearance.remember(&mut app.prefs, &self.effects);
        if app.prefs.flag("rememberLastTool", true) {
            app.prefs.merge(self.canvas.settings().to_json());
        }
    }
    pub fn track_copy_guard(ui: &egui::Ui, bounds: Rect, blocked: bool) {
        let ctx = ui.ctx();
        let id = copy_guard_id(ctx);
        let mut guard = ctx.data_mut(|data| data.get_temp::<CopyGuard>(id).unwrap_or_default());
        let (events, time) = ui.input(|input| {
            let events: Vec<_> = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pos,
                        pressed,
                        ..
                    } => Some(CopyInput::Primary(*pos, *pressed)),
                    _ if is_copy_key(event, input.modifiers) => Some(CopyInput::Copy),
                    _ => None,
                })
                .collect();
            (events, input.time)
        });
        let move_button = guard.move_button.take();
        guard.track(&events, time, |pos| {
            !blocked
                && bounds.contains(pos)
                && (move_button.is_some_and(|button| button.contains(pos))
                    || ctx
                        .layer_id_at(pos)
                        .is_none_or(|layer| layer == ui.layer_id()))
        });
        ctx.data_mut(|data| data.insert_temp(id, guard));
    }

    pub fn keys(&mut self, ctx: &egui::Context, overlay: bool, prefs: &Prefs) -> Option<Edit> {
        if self.canvas.is_editing_text()
            || ctx.wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
        {
            return None;
        }
        let pressed = |key: Key| ctx.input(|i| i.key_pressed(key));
        if pressed(Key::Escape) {
            if !overlay && (self.cancel_pending() || std::mem::take(&mut self.frame_options)) {
                return None;
            }
            return Some(Edit::Close);
        }
        if self.busy() {
            return None;
        }
        let (cmd, alt, shift) =
            ctx.input(|i| (i.modifiers.command, i.modifiers.alt, i.modifiers.shift));
        let copy = ctx.input(|i| i.events.iter().any(|event| is_copy_key(event, i.modifiers)));
        if copy && self.canvas.selection().is_empty() {
            let id = copy_guard_id(ctx);
            let blocked = ctx
                .data(|data| data.get_temp::<CopyGuard>(id))
                .is_some_and(|guard| guard.blocked);
            if !blocked {
                return Some(Edit::Output(Output::Copy));
            }
        }
        if ctx.input(|i| {
            i.events.iter().any(|event| match event {
                egui::Event::Paste(_) => i.modifiers.is_none() || i.modifiers.command_only(),
                _ => control_key(event, Key::V),
            })
        }) {
            return Some(Edit::Paste);
        }
        if cmd && pressed(Key::S) {
            return Some(if shift && !overlay {
                if alt { Edit::ProjectAs } else { Edit::Project }
            } else if shift {
                Edit::Output(Output::SaveAs)
            } else {
                Edit::Output(Output::Save)
            });
        }
        if cmd && !overlay && !shift && !alt && pressed(Key::Q) {
            return Some(Edit::Close);
        }
        if cmd && pressed(Key::P) {
            return Some(if shift {
                Edit::ProjectAs
            } else {
                Edit::Project
            });
        }
        if cmd || alt {
            return None;
        }
        if !shift && pressed(Key::Enter) {
            return Some(Edit::Output(Output::Confirm));
        }
        let key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat: false,
                    ..
                } if !modifiers.command && !modifiers.alt => Some(*key),
                _ => None,
            })
        });
        if let Some(action) = key.and_then(|key| tool_action(prefs, key)) {
            return match action {
                ToolAction::OpenInEditor if overlay => Some(Edit::Detach),
                ToolAction::AdjustSelection if overlay => Some(Edit::Adjust),
                ToolAction::Pin => Some(Edit::Output(Output::Pin)),
                ToolAction::Upload => Some(Edit::Output(Output::Upload)),
                ToolAction::Copy => Some(Edit::Output(Output::Copy)),
                ToolAction::Save => Some(Edit::Output(Output::Save)),
                ToolAction::Ocr => Some(Edit::Ocr),
                ToolAction::ScrollCapture if overlay => Some(Edit::Scroll),
                ToolAction::Translate => Some(Edit::Translate),
                ToolAction::Beautify => {
                    self.canvas.commit_text();
                    self.frame_options = true;
                    None
                }
                ToolAction::InvertColors => {
                    self.canvas.invert_colors();
                    None
                }
                ToolAction::RemoveBackground => {
                    self.removal_requested = true;
                    ctx.request_repaint();
                    None
                }
                _ => None,
            };
        }
        None
    }

    pub fn toolbar(&mut self, ui: &mut Ui, prefs: &Prefs) -> egui::Response {
        let theme = self.canvas.config.theme;
        let framed = self.effects.beautify.is_some();
        let frame_options = self.frame_options;
        let mut selected = None;
        let mut adjustment_button = None;
        let adjusted = self.effects.has_adjustments();
        let extra = |canvas: &mut Canvas, ui: &mut Ui| {
            use ToolbarAction::*;
            for (tag, icon, label, on, highlight) in [
                (
                    InvertColors,
                    "circle-half",
                    "Invert Colors",
                    false,
                    canvas.is_inverted(),
                ),
                (
                    Effects,
                    "sliders-horizontal",
                    "Adjust (Image Effects)",
                    false,
                    adjusted,
                ),
                (Beautify, "sparkle", "Beautify", frame_options, framed),
                (
                    RemoveBackground,
                    "user-circle-dashed",
                    "Remove Background",
                    false,
                    false,
                ),
            ] {
                if !tag.enabled(prefs) {
                    continue;
                }
                let tint = highlight.then_some(winshot_canvas::Color::rgb(255, 204, 51));
                let response = winshot_canvas::strip_button(ui, &theme, icon, &tr(label), on, tint);
                if response.clicked() {
                    selected = Some(tag);
                }
                if tag == Effects {
                    adjustment_button = Some(response);
                }
            }
        };
        let mut pick = false;
        let response = if frame_options {
            self.canvas.toolbar_with_options(ui, extra, 0., |ui| {
                pick = self.appearance.controls(
                    ui,
                    prefs,
                    &mut self.effects,
                    &mut self.background,
                    &mut self.swatches,
                    self.is_window,
                );
            })
        } else {
            self.canvas.toolbar_with(ui, extra)
        };
        self.frame_options = self.canvas.custom_options_active();
        if let Some(button) = adjustment_button
            && crate::palette::adjustments(
                &button,
                theme,
                &mut self.effects,
                &mut self.effect_swatches,
            )
        {
            self.appearance.adjustments_changed = true;
        }
        if pick && let Some(path) = image_dialog().pick_file() {
            self.pick_frame_picture(path);
        }
        match selected {
            Some(ToolbarAction::InvertColors) => self.canvas.invert_colors(),
            Some(ToolbarAction::Beautify) => {
                self.canvas.commit_text();
                self.frame_options = true;
            }
            Some(ToolbarAction::RemoveBackground) => self.removal_requested = true,
            _ => {}
        }
        response
    }
}
