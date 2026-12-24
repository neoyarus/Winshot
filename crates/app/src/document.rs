//! The same editable document backs the overlay, detached editor, history
//! and project files. Keep an unmodified base for adjustable effects, render
//! censors against the adjusted base, and apply the surrounding frame last.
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
use winshot_resources::{icon_button, tr};
use winshot_storage::{Export, Project, encode_image, load_image};
use winshot_vision as vision;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    Output(Output),
    Ocr,
    Translate,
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
    FlipH,
    FlipV,
    AddCapture,
    Paste,
    Adjust,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Popover {
    Adjust,
    Frame,
    Redact,
}

enum Change {
    Text(Vec<[f32; 4]>),
    Redact(Vec<[f32; 4]>),
    Background(RgbaImage),
}
struct Pending {
    key: usize,
    task: Task<Change>,
    message: &'static str,
}

use frame::Preview;

pub struct Document {
    pub canvas: Canvas,
    pub source: Source,
    pub effects: Effects,
    pub background: Option<Arc<RgbaImage>>,
    pub panel: Option<Popover>,
    pub swatches: Vec<TextureHandle>,
    pub is_window: bool,
    pub fallback: bool,
    pub dirty_start: u64,
    original: Effects,
    extra_edit: serde_json::Map<String, Value>,
    original_bg: Option<Arc<RgbaImage>>,
    window_image: Option<(usize, RgbaImage)>,
    adjusted: Option<(usize, Effects)>,
    preview: Option<Preview>,
    pending: Option<Pending>,
    sharing: Option<share::Share>,
}

mod frame;

impl Document {
    pub fn from_project(project: Project, prefs: &Prefs, editor: bool) -> Result<Self> {
        let Project {
            image,
            scale,
            flattened,
            annotations,
            edit,
        } = project;
        let mut canvas = Canvas::with_scale(image, f64::from(scale));
        let mut effects = Effects::default();
        let mut extra_edit = serde_json::Map::new();
        let mut fallback = false;
        let mut background = None;
        let restore = (|| -> Result<()> {
            if !edit.is_null() {
                ensure!(edit.is_object(), "Invalid edit settings");
                effects = serde_json::from_value::<Effects>(edit.clone())?.normalized();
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
            if let Some(raw) = edit
                .get("customBeautifyBackgroundPNG")
                .and_then(Value::as_str)
            {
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
        let dirty_start = canvas.revision();
        let is_window = effects.beautify.as_ref().is_some_and(|b| b.is_window_snap);
        Ok(Self {
            canvas,
            source: Source::default(),
            effects: effects.clone(),
            original: effects,
            extra_edit,
            original_bg: background.clone(),
            background,
            window_image: None,
            panel: None,
            swatches: vec![],
            adjusted: None,
            preview: None,
            pending: None,
            sharing: None,
            dirty_start,
            is_window,
            fallback,
        })
    }
    pub fn capture(image: RgbaImage, scale: f32, source: Source, prefs: &Prefs) -> Result<Self> {
        let mut project = Project::new(image);
        project.scale = scale;
        let mut doc = Self::from_project(project, prefs, false)?;
        if prefs.flag("rememberLastTool", true) {
            if let Some(effects) = prefs.get("rustEffects") {
                doc.effects = effects;
            } else if prefs.flag("beautifyEnabled", false) {
                doc.effects = serde_json::from_value(prefs.json()).unwrap_or_default();
            }
        }
        doc.source = source;
        Ok(doc)
    }
    pub fn dirty(&self) -> bool {
        self.canvas.is_editing_text()
            || self.canvas.revision() != self.dirty_start
            || self.effects != self.original
            || !match (&self.original_bg, &self.background) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
    pub fn saved(&mut self) {
        self.dirty_start = self.canvas.revision();
        self.original = self.effects.clone();
        self.original_bg = self.background.clone();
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
    /// A resized or moved screen selection replaces the base pixels. Retain
    /// each annotation at the same position relative to the selected area.
    pub fn reselect(&mut self, image: RgbaImage, dx: i32, dy: i32) {
        self.canvas.commit_text();
        let scale = self.canvas.scale();
        let mut canvas = Canvas::with_scale(image, scale);
        canvas.restore_calibration(self.canvas.calibration());
        canvas.config = self.canvas.config.clone();
        canvas.set_settings(self.canvas.settings().clone());
        let delta = winshot_canvas::pt(dx as f64 / scale, dy as f64 / scale);
        for mut a in self.canvas.annotations().cloned() {
            a.translate(delta);
            a.baked = None;
            canvas.add(a);
        }
        self.canvas = canvas;
        self.adjusted = None;
        self.preview = None;
        self.pending = None;
        self.window_image = None;
    }
    pub fn set_window_image(&mut self, pixels: RgbaImage) {
        if self.canvas.base().dimensions() == pixels.dimensions() {
            self.window_image = Some((self.canvas.base_id(), pixels));
            self.adjusted = None;
            self.preview = None;
        }
    }
    fn source_pixels(&self) -> &RgbaImage {
        if self.effects.beautify.is_some()
            && let Some((key, pixels)) = &self.window_image
            && *key == self.canvas.base_id()
        {
            return pixels;
        }
        self.canvas.base()
    }
    pub fn detach(&mut self) {
        self.canvas.reset_view();
        self.preview = None;
        self.swatches.clear();
        self.sharing = None;
        if let Some((key, pixels)) = self.window_image.take()
            && key == self.canvas.base_id()
            && self.effects.beautify.is_some()
        {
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
    pub fn project(&mut self) -> Result<Project> {
        self.canvas.commit_text();
        self.adjust()?;
        let scale = self.canvas.scale() as f32;
        let mut edit = serde_json::to_value(&self.effects)?;
        if let Some(fields) = edit.as_object_mut() {
            fields.extend(self.extra_edit.clone());
        }
        if let Some(calibration) = self.canvas.calibration() {
            edit["measureCalibration"] = json!(calibration);
        }
        if let Some(background) = self.background.as_ref()
            && self.effects.beautify.is_some()
        {
            edit["customBeautifyBackgroundPNG"] =
                json!(STANDARD.encode(encode_image(background, &Export::default())?));
        }
        if self.effects.is_identity()
            && self.extra_edit.is_empty()
            && edit.get("measureCalibration").is_none()
        {
            edit = Value::Null;
        }
        let annotations = self.canvas.annotations_json()?;
        let rendered = if let Some(frame) = &self.effects.beautify {
            Some(frame.render(&self.canvas.render(), self.background.as_deref(), scale)?)
        } else if !edit.is_null() || annotations.as_array().is_some_and(|a| !a.is_empty()) {
            Some(self.canvas.render())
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
            self.canvas.add_image(clipboard::image(false)?);
        }
        Ok(())
    }
    pub fn share(&mut self, host: &Host) -> Result<()> {
        self.sharing = Some(share::image(
            self.project()?.composite(),
            host.current_hwnd,
        )?);
        Ok(())
    }
    pub fn begin_redaction(&mut self, kind: RedactKind, prefs: &Prefs) {
        let mode = match kind {
            RedactKind::AllText => vision::Redaction::Text,
            RedactKind::SensitiveText => vision::Redaction::Pii,
            RedactKind::Faces => vision::Redaction::Faces,
            RedactKind::People => vision::Redaction::People,
        };
        let img = self.canvas.render();
        let enabled = prefs.get::<Vec<String>>("enabledRedactTypes");
        let locale = winshot_resources::language();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Auto-Redact",
            task: Task::start(move || {
                let filter = enabled
                    .as_ref()
                    .map(|v| v.iter().map(String::as_str).collect::<Vec<_>>());
                let boxes = vision::redact_with_options(&img, mode, filter.as_deref(), &[&locale])?;
                Ok(Change::Redact(
                    boxes.into_iter().map(|r| r.xywh()).collect(),
                ))
            }),
        });
    }
    pub fn remove_background(&mut self) {
        let img = self.source_pixels().clone();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Remove Background",
            task: Task::start(move || Ok(Change::Background(vision::remove_background(&img)?))),
        });
    }
    pub fn update(&mut self, ctx: &egui::Context, app: &mut Host) -> Result<()> {
        for event in self.canvas.take_events() {
            match event {
                CanvasEvent::RecognizeText => {
                    if self.pending.is_none() {
                        let img = self.canvas.base().clone();
                        let locale = winshot_resources::language();
                        self.pending = Some(Pending {
                            key: self.canvas.base_id(),
                            message: "Recognizing text...",
                            task: Task::start(move || {
                                Ok(Change::Text(vision::text_boxes(&img, &[&locale])?))
                            }),
                        });
                    }
                }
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
                if key != self.canvas.base_id() {
                    return Ok(());
                }
                match result? {
                    Change::Text(lines) => self.canvas.set_text_lines(&lines),
                    Change::Redact(boxes) => {
                        if boxes.is_empty() {
                            app.notice(tr("Nothing found"), false);
                        }
                        self.canvas.redact_all(&boxes);
                    }
                    Change::Background(pixels) => self.canvas.replace_base(pixels),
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
        Ok(())
    }
    pub fn invalidate_preview(&mut self) {
        self.preview = None;
    }
    pub fn remember(&self, app: &mut Host) {
        if app.prefs.flag("rememberLastTool", true) {
            app.prefs.set("rustEffects", &self.effects);
            app.prefs.merge(self.canvas.settings().to_json());
        }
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
            if self.pending.take().is_some() || self.panel.take().is_some() {
                return None;
            }
            return Some(Edit::Close);
        }
        if self.busy() {
            return None;
        }
        let (cmd, alt, shift, copy, paste) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.modifiers.alt,
                i.modifiers.shift,
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
            )
        });
        if copy || (cmd && pressed(Key::C) && self.canvas.selection().is_empty()) {
            return Some(Edit::Output(Output::Copy));
        }
        if paste || cmd && pressed(Key::V) {
            return Some(Edit::Paste);
        }
        if cmd && pressed(Key::S) {
            return Some(if shift {
                Edit::Output(Output::SaveAs)
            } else {
                Edit::Output(Output::Save)
            });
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
        if pressed(Key::Enter) {
            return Some(Edit::Output(Output::Confirm));
        }
        let key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } => Some(*key),
                _ => None,
            })
        });
        if let Some(action) = key.and_then(|key| tool_action(prefs, key)) {
            return match action {
                ToolAction::OpenInEditor if overlay => Some(Edit::Detach),
                ToolAction::AdjustSelection if overlay => Some(Edit::Adjust),
                ToolAction::AdjustSelection if key == Some(Key::S) => Some(Edit::Crop),
                ToolAction::Pin => Some(Edit::Output(Output::Pin)),
                ToolAction::Upload => Some(Edit::Output(Output::Upload)),
                ToolAction::Copy => Some(Edit::Output(Output::Copy)),
                ToolAction::Save => Some(Edit::Output(Output::Save)),
                ToolAction::Ocr => Some(Edit::Ocr),
                ToolAction::ScrollCapture if overlay => Some(Edit::Scroll),
                ToolAction::Translate => Some(Edit::Translate),
                ToolAction::Beautify => {
                    self.effects.beautify = if self.effects.beautify.is_some() {
                        None
                    } else {
                        Some(Beautify {
                            is_window_snap: self.is_window,
                            ..Default::default()
                        })
                    };
                    self.panel = None;
                    None
                }
                ToolAction::InvertColors => {
                    self.effects.invert = !self.effects.invert;
                    None
                }
                ToolAction::RemoveBackground => {
                    self.remove_background();
                    None
                }
                _ => None,
            };
        }
        if !overlay && pressed(Key::S) {
            return Some(Edit::Crop);
        }
        None
    }

    pub fn toolbar(&mut self, ui: &mut Ui, prefs: &Prefs) -> egui::Response {
        let mut selected = None;
        let mut clear_frame = false;
        let response = self.canvas.toolbar_with(ui, |canvas, ui| {
            let theme = &canvas.config.theme;
            for (n, icon, label, on) in [
                (0, "circle-half", "Invert Colors", self.effects.invert),
                (
                    1,
                    "sliders-horizontal",
                    "Adjust (Image Effects)",
                    self.panel == Some(Popover::Adjust) || self.effects.has_adjustments(),
                ),
                (2, "sparkle", "Beautify", self.effects.beautify.is_some()),
                (3, "user-circle-dashed", "Remove Background", false),
                (
                    4,
                    "shield-check",
                    "Auto-Redact sensitive data",
                    self.panel == Some(Popover::Redact),
                ),
            ] {
                let tag = match n {
                    0 => ToolbarAction::InvertColors,
                    1 => ToolbarAction::Effects,
                    2 => ToolbarAction::Beautify,
                    3 => ToolbarAction::RemoveBackground,
                    _ => ToolbarAction::AutoRedact,
                };
                if !tag.enabled(prefs) {
                    continue;
                }
                let response = winshot_canvas::strip_button(ui, theme, icon, &tr(label), on, None);
                if response.clicked() {
                    selected = Some(n);
                }
                if n == 2 && response.secondary_clicked() {
                    clear_frame = true;
                }
            }
        });
        if clear_frame {
            self.effects.beautify = None;
            self.panel = None;
        }
        match selected {
            Some(0) => self.effects.invert = !self.effects.invert,
            Some(1) => self.toggle(Popover::Adjust),
            Some(2) => {
                if self.panel == Some(Popover::Frame) {
                    self.panel = None;
                } else {
                    self.effects.beautify.get_or_insert_with(|| Beautify {
                        is_window_snap: self.is_window,
                        ..Default::default()
                    });
                    self.panel = Some(Popover::Frame);
                }
            }
            Some(3) => self.remove_background(),
            Some(4) => self.toggle(Popover::Redact),
            _ => {}
        }
        response
    }
    fn toggle(&mut self, panel: Popover) {
        self.panel = if self.panel == Some(panel) {
            None
        } else {
            Some(panel)
        };
    }
    pub fn outputs(
        &mut self,
        ui: &mut Ui,
        overlay: bool,
        moving: bool,
        prefs: &Prefs,
    ) -> Option<Edit> {
        let mut action = None;
        for (cmd, icon, text) in [
            (Edit::Close, "xmark", "Cancel"),
            (
                Edit::Move,
                "arrow.up.and.down.and.arrow.left.and.right",
                "Move Selection",
            ),
            (Edit::Detach, "arrow.up.forward.app", "Open in Editor"),
            (Edit::Output(Output::Copy), "doc.on.doc", "Copy"),
            (
                Edit::Output(Output::Save),
                "square.and.arrow.down.fill",
                "Save",
            ),
            (Edit::Share, "square.and.arrow.up", "Share"),
            (
                Edit::Output(Output::Upload),
                "icloud.and.arrow.up",
                "Upload",
            ),
            (Edit::Output(Output::Pin), "pin.fill", "Pin"),
            (Edit::Ocr, "text.viewfinder", "OCR & QR"),
            (Edit::Translate, "translate", "Translate"),
            (Edit::Scroll, "scroll", "Scroll Capture"),
            (Edit::Record, "video.fill", "Record screen"),
        ] {
            if !overlay
                && matches!(
                    cmd,
                    Edit::Move | Edit::Detach | Edit::Close | Edit::Scroll | Edit::Record
                )
            {
                continue;
            }
            let tag = match cmd {
                Edit::Share => Some(ToolbarAction::Share),
                Edit::Output(Output::Pin) => Some(ToolbarAction::Pin),
                Edit::Output(Output::Upload) => Some(ToolbarAction::Upload),
                Edit::Ocr => Some(ToolbarAction::Ocr),
                Edit::Translate => Some(ToolbarAction::Translate),
                Edit::Scroll => Some(ToolbarAction::ScrollCapture),
                Edit::Record => Some(ToolbarAction::Record),
                _ => None,
            };
            if tag.is_some_and(|tag| !tag.enabled(prefs)) {
                continue;
            }
            let b = icon_button(ui, icon, text, cmd == Edit::Move && moving);
            if b.clicked() {
                action = Some(cmd);
            }
            if cmd == Edit::Output(Output::Save) {
                b.context_menu(|ui| {
                    for (label, cmd) in [
                        ("Save As...", Edit::Output(Output::SaveAs)),
                        ("Save Project...", Edit::Project),
                        ("Save Project As...", Edit::ProjectAs),
                    ] {
                        if ui.button(tr(label)).clicked() {
                            action = Some(cmd);
                            ui.close();
                        }
                    }
                });
            }
        }
        action
    }
}
