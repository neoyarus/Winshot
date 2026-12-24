//! Detached editor. All transforms are from image pixels to client points.
//! Enlarging or moving the view never changes the exported resolution.
use crate::{
    capture::Goal,
    document::{Document, Edit},
    host::{Flow, Host, Layout, Role, View},
    output::Output,
    platform::{self, desktop::Region},
    selection::{Selection, Surface},
    style,
};
use anyhow::Result;
use crossbeam_channel::{Receiver, TryRecvError};
use egui::{self, Key, Rect, Vec2, vec2};
use image::RgbaImage;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use winshot_resources::{icon_button, tr};
use winshot_storage::Project;

impl Host {
    pub fn edit_project(
        &mut self,
        project: Project,
        id: Option<String>,
        path: Option<PathBuf>,
    ) -> Result<()> {
        if self.focus_editor(path.as_deref(), id.as_deref()) {
            return Ok(());
        }
        let doc = Document::from_project(project, &self.prefs, true)?;
        let fallback = doc.fallback;
        self.open(Editor::new(
            doc,
            if fallback { None } else { id },
            if fallback { None } else { path },
            false,
        ));
        if fallback {
            self.recovery_notice();
        }
        Ok(())
    }
    pub fn recovery_notice(&mut self) {
        self.notice(tr("Some annotations could not be restored. The flattened image is open as a new document."),true);
    }
    pub fn edit_document(&mut self, mut doc: Document) {
        doc.canvas.commit_text();
        doc.detach();
        doc.canvas.config.grow_to_fit = true;
        doc.panel = None;
        self.open(Editor::new(doc, None, None, true));
    }
}

#[derive(Default, Debug)]
struct Camera {
    /// Screen pixels per source pixel. None means shrink to fit.
    zoom: Option<f32>,
    offset: Vec2,
}
impl Camera {
    fn factor(&self, bounds: Rect, (w, h): (u32, u32), dpi: f32) -> f32 {
        self.zoom.unwrap_or_else(|| {
            (dpi * bounds.width() / w as f32)
                .min(dpi * bounds.height() / h as f32)
                .clamp(0.0001, 1.)
        })
    }
    fn map(&mut self, bounds: Rect, size: (u32, u32), dpi: f32) -> Rect {
        let k = self.factor(bounds, size, dpi) / dpi;
        let extent = vec2(size.0 as f32, size.1 as f32) * k;
        let max = ((extent - bounds.size()) * 0.5).max(Vec2::ZERO);
        self.offset = self.offset.clamp(-max, max);
        Rect::from_center_size(bounds.center() + self.offset, extent)
    }
    fn adjust(&mut self, factor: f32, at: Vec2, old: f32) {
        let zoom = (old * factor).clamp(0.01, 32.);
        self.offset = at + (self.offset - at) * (zoom / old);
        self.zoom = Some(zoom);
    }
}

pub struct Editor {
    doc: Document,
    id: Option<String>,
    path: Option<PathBuf>,
    new_capture: bool,
    camera: Camera,
    crop: Option<Selection>,
    layer: Option<Receiver<RgbaImage>>,
}
impl Editor {
    pub fn new(
        doc: Document,
        id: Option<String>,
        path: Option<PathBuf>,
        new_capture: bool,
    ) -> Self {
        Self {
            doc,
            id,
            path,
            new_capture,
            camera: Camera::default(),
            crop: None,
            layer: None,
        }
    }
    fn history(&mut self, host: &mut Host, project: &Project) -> Result<()> {
        if host.prefs.limit() > 0 {
            host.wait_for_history()?;
            let old = self.id.as_deref();
            let saved = host
                .history
                .save(project, old, host.prefs.limit(), host.prefs.by_edit());
            let id = match saved {
                Err(_)
                    if old.is_some()
                        && !host
                            .history
                            .list(false)?
                            .iter()
                            .any(|row| Some(row.id.as_str()) == old) =>
                {
                    host.history
                        .save(project, None, host.prefs.limit(), host.prefs.by_edit())?
                }
                other => other?,
            };
            self.id = Some(id);
            host.history_changed();
        }
        self.new_capture = false;
        if self.path.is_none() {
            self.doc.saved();
        }
        Ok(())
    }
    fn action(&mut self, host: &mut Host, edit: Edit) -> Result<Flow> {
        match edit {
            Edit::Close => {
                if self.close(host) {
                    return Ok(Flow::Close);
                }
            }
            Edit::Done => {
                let project = self.doc.project()?;
                if let Some(path) = &self.path {
                    project.save(path)?;
                    self.history(host, &project)?;
                } else if host.prefs.limit() > 0 {
                    self.history(host, &project)?;
                } else if host.save_project(&project, None)?.is_none() {
                    return Ok(Flow::Keep);
                }
                self.doc.remember(host);
                self.doc.saved();
                return Ok(Flow::Close);
            }
            Edit::Project | Edit::ProjectAs => {
                let target = (edit == Edit::Project)
                    .then_some(self.path.as_deref())
                    .flatten();
                let project = self.doc.project()?;
                if let Some(path) = host.save_project(&project, target)? {
                    self.path = Some(path);
                    self.history(host, &project)?;
                    self.doc.saved();
                }
            }
            Edit::Output(output) => {
                let p = self.doc.project()?;
                if host.output(&p, &self.doc.source, output, None)? {
                    self.doc.remember(host);
                    self.history(host, &p)?;
                    if matches!(output, Output::Copy | Output::Confirm)
                        && host.prefs.flag("showFloatingThumbnail", true)
                    {
                        host.thumbnail(Arc::new(p), self.id.clone(), None);
                    }
                    if output == Output::Copy
                        && host.prefs.flag("closeEditorAfterCopy", false)
                        && self.close(host)
                    {
                        return Ok(Flow::Close);
                    }
                }
            }
            Edit::Ocr | Edit::Translate => {
                let target = (edit == Edit::Translate)
                    .then(|| host.prefs.string("translateTargetLang", "en"));
                host.ocr(self.doc.project()?.composite().clone(), target);
            }
            Edit::Paste => self.doc.paste()?,
            Edit::Share => self.doc.share(host)?,
            Edit::FlipH => self.doc.canvas.flip_horizontal(),
            Edit::FlipV => self.doc.canvas.flip_vertical(),
            Edit::Crop => {
                if let Some(crop) = self.crop.take() {
                    if let Some(r) = crop.rect {
                        self.doc.canvas.crop(r.x as u32, r.y as u32, r.w, r.h);
                        self.camera = Camera::default();
                    }
                } else {
                    self.doc.canvas.commit_text();
                    self.doc.panel = None;
                    let mut sel = Selection::new(2, true);
                    sel.is_crop = true;
                    sel.pixel_scale = self.doc.canvas.scale() as f32;
                    sel.rect = Some(self.base_region());
                    self.crop = Some(sel);
                    self.camera = Camera::default();
                }
            }
            Edit::AddCapture if !host.capture_busy() => {
                let (tx, rx) = crossbeam_channel::bounded(1);
                host.capture(Goal::Layer(tx))?;
                self.layer = Some(rx);
            }
            _ => {}
        }
        Ok(Flow::Keep)
    }
    fn base_region(&self) -> Region {
        let (w, h) = self.doc.canvas.base().dimensions();
        Region::new(0, 0, w, h)
    }
    fn top(&mut self, ctx: &egui::Context, host: &Host) -> Option<Edit> {
        let mut action = None;
        egui::TopBottomPanel::top(egui::Id::new(("editor-header", ctx.viewport_id())))
            .exact_height(48.)
            .frame(
                egui::Frame::new()
                    .fill(style::BAR)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                ui.horizontal_centered(|ui| {
                    let base = self.base_region();
                    if let Some(sel) = &mut self.crop {
                        sel.resolution(ui, base);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if style::primary(ui, "Apply").clicked() {
                                action = Some(Edit::Crop);
                            }
                            if ui.button(tr("Cancel")).clicked() {
                                self.crop = None;
                            }
                        });
                        return;
                    }
                    let available = ui.available_width();
                    for (edit, icon, label) in [
                        (Edit::Crop, "crop", "Crop"),
                        (Edit::FlipH, "flip.horizontal", "Flip Horizontal"),
                        (Edit::FlipV, "flip.vertical", "Flip Vertical"),
                        (Edit::AddCapture, "photo.badge.plus", "Add Screenshot"),
                        (Edit::Paste, "doc.on.clipboard", "Paste"),
                    ] {
                        if icon_button(ui, icon, label, false).clicked() {
                            action = Some(edit);
                        }
                    }
                    ui.add_space(8.);
                    let caption = self
                        .camera
                        .zoom
                        .map(|z| format!("{:.0}%", z * 100.))
                        .unwrap_or_else(|| tr("Fit"));
                    egui::ComboBox::from_id_salt("zoom")
                        .width(78.)
                        .selected_text(caption)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(&mut self.camera.zoom, None, tr("Fit"))
                                .clicked()
                            {
                                self.camera.offset = Vec2::ZERO;
                            }
                            for pct in [10, 25, 50, 75, 100, 150, 200, 300, 400, 800] {
                                ui.selectable_value(
                                    &mut self.camera.zoom,
                                    Some(pct as f32 / 100.),
                                    format!("{pct}%"),
                                );
                            }
                        });
                    if available > 725. {
                        let (w, h) = self.doc.size();
                        ui.add_space(12.);
                        ui.label(
                            egui::RichText::new(format!("{w} × {h}"))
                                .monospace()
                                .color(style::SOFT),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if style::primary(ui, "Done").clicked() {
                            action = Some(Edit::Done);
                        }
                        ui.add_space(6.);
                        let space = ui.available_width();
                        ui.allocate_ui_with_layout(
                            vec2(230_f32.min(space), 30.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if let Some(edit) = self.doc.outputs(ui, false, false, &host.prefs)
                                {
                                    action = Some(edit);
                                }
                            },
                        );
                    });
                });
            });
        action
    }
    fn toolbar(&mut self, ctx: &egui::Context, host: &Host) -> Result<()> {
        let size = self.doc.canvas.toolbar_size();
        self.doc.canvas.config.options_above = false;
        let toolbar =
            egui::TopBottomPanel::bottom(egui::Id::new(("editor-tools", ctx.viewport_id())))
                .exact_height(size.y + 22.)
                .frame(egui::Frame::new().fill(style::STAGE).inner_margin(10))
                .show(ctx, |ui| {
                    let left = ((ui.available_width() - size.x) / 2.).max(0.);
                    egui::ScrollArea::horizontal()
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if left > 0. {
                                    ui.add_space(left);
                                }
                                self.doc.toolbar(ui, &host.prefs)
                            })
                            .inner
                        })
                        .inner
                })
                .inner;
        self.doc.popover(ctx, &host.prefs, toolbar.rect)
    }
    fn stage(&mut self, ui: &mut egui::Ui, host: &Host) -> Result<Option<Edit>> {
        let bounds = ui.max_rect().shrink(24.);
        let dpi = ui.ctx().pixels_per_point();
        let base = self.base_region();
        let size = if self.crop.is_some() {
            (base.w, base.h)
        } else {
            self.doc.size()
        };
        let mut action = None;
        let mut pan = false;
        if !self.doc.canvas.is_editing_text() && !ui.ctx().wants_keyboard_input() {
            let zoom = self.camera.factor(bounds, size, dpi);
            ui.input(|i| {
                let ctrl = i.modifiers.command;
                if ctrl && i.key_pressed(Key::Num0) {
                    self.camera = Camera::default();
                } else if ctrl && i.key_pressed(Key::Num1) {
                    self.camera = Camera {
                        zoom: Some(1.),
                        ..Default::default()
                    };
                } else if ctrl && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) {
                    self.camera.adjust(1.25, Vec2::ZERO, zoom);
                } else if ctrl && i.key_pressed(Key::Minus) {
                    self.camera.adjust(0.8, Vec2::ZERO, zoom);
                }
                if let Some(point) = i.pointer.hover_pos().filter(|p| bounds.contains(*p)) {
                    let k = i.zoom_delta();
                    if k != 1. {
                        self.camera.adjust(k, point - bounds.center(), zoom);
                    } else if !ctrl {
                        self.camera.offset += i.smooth_scroll_delta;
                    }
                    pan = i.pointer.middle_down() || i.key_down(Key::Space) && self.crop.is_none();
                    if pan && (i.pointer.middle_down() || i.pointer.primary_down()) {
                        self.camera.offset += i.pointer.delta();
                    }
                }
            });
        }
        if pan {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let rect = self.camera.map(bounds, size, dpi);
        ui.painter().rect_filled(rect, 0, style::CANVAS);
        if let Some(crop) = &mut self.crop {
            let frame = self.doc.effects.beautify.take();
            let render = self.doc.show(ui, rect, false);
            self.doc.effects.beautify = frame;
            render?;
            let surface = Surface {
                bounds: rect,
                desktop: base,
                windows: &[],
                edges: None,
                crop: true,
            };
            crop.interact(ui, &surface, pan);
            crop.paint(ui, &surface, true, false);
            if !ui.ctx().wants_keyboard_input() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    action = Some(Edit::Crop);
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.crop = None;
                }
            }
        } else {
            self.doc.show(ui, rect, !pan)?;
            action = self.doc.keys(ui.ctx(), false, &host.prefs);
        }
        Ok(action)
    }
}

impl View for Editor {
    fn edits(&self, file: Option<&Path>, history: Option<&str>) -> bool {
        if history.is_some() && history == self.id.as_deref() {
            return true;
        }
        let (Some(a), Some(b)) = (file, &self.path) else {
            return false;
        };
        fn normalize(path: &Path) -> String {
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.to_owned())
                .to_string_lossy()
                .to_lowercase()
        }
        normalize(a) == normalize(b)
    }
    fn layout(&self) -> Layout {
        let caption = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr("Editor"));
        let mut spec = Layout::window(Role::Editor, format!("Winshot · {caption}"), 1120., 760.);
        spec.builder = spec.builder.with_min_inner_size([600., 400.]);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if let Some(layer) = &self.layer {
            match layer.try_recv() {
                Ok(img) => {
                    self.layer = None;
                    self.doc.canvas.add_image(img);
                    self.camera = Camera::default();
                }
                Err(TryRecvError::Disconnected) => self.layer = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut action = self.top(ctx, host);
        if self.crop.is_none() && !host.prefs.flag("hideBottomToolbar", false) {
            self.toolbar(ctx, host)?;
        }
        let key = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(style::STAGE))
            .show(ctx, |ui| self.stage(ui, host))
            .inner?;
        if action.is_none() {
            action = key;
        }
        self.doc.update(ctx, host)?;
        if let Some(cmd) = action {
            ctx.request_repaint();
            return self.action(host, cmd);
        }
        Ok(Flow::Keep)
    }
    fn can_quit(&self) -> bool {
        !self.new_capture && !self.doc.dirty()
    }
    fn close(&mut self, host: &mut Host) -> bool {
        self.can_quit() || host.isolated || platform::ask(&tr("Discard unsaved changes?"))
    }
    fn finish(&mut self, host: &mut Host) {
        self.doc.remember(host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_follows_the_pointer_and_respects_dpi() {
        let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(800., 500.));
        let mut camera = Camera::default();
        let size = (2400, 1500);
        let before = camera.map(bounds, size, 1.5);
        assert_eq!(before, bounds);
        let anchor = vec2(-215., 112.);
        camera.adjust(2., anchor, camera.factor(bounds, size, 1.5));
        let new = camera.map(bounds, size, 1.5);
        let p = bounds.center() + anchor;
        assert_eq!((p - new.min) / new.size(), (p - before.min) / before.size());
        assert_eq!(new.width(), 1600.);
        camera.offset = vec2(9999., 9999.);
        assert_eq!(camera.map(bounds, size, 1.5).min, bounds.min);
    }
    #[test]
    fn history_edits_keep_the_id_and_crop_can_be_undone() {
        use crate::preferences::{Paths, Prefs};
        let temp = tempfile::tempdir().unwrap();
        let mut host = Host::create(Paths::isolated(temp.path()), Prefs::default(), true).unwrap();
        let project = Project::new(RgbaImage::new(120, 90));
        let id = host.history.save(&project, None, 5, true).unwrap();
        let doc = Document::from_project(project, &host.prefs, true).unwrap();
        let mut editor = Editor::new(doc, Some(id.clone()), None, false);
        editor.action(&mut host, Edit::Crop).unwrap();
        editor.crop.as_mut().unwrap().rect = Some(Region::new(5, 6, 50, 30));
        editor.action(&mut host, Edit::Crop).unwrap();
        assert_eq!(editor.doc.size(), (50, 30));
        assert!(!editor.can_quit());
        assert_eq!(editor.action(&mut host, Edit::Done).unwrap(), Flow::Close);
        assert!(editor.can_quit());
        assert_eq!(host.history.load(&id).unwrap().image.dimensions(), (50, 30));
        assert_eq!(host.history.list(true).unwrap().len(), 1);
        editor.doc.canvas.undo();
        assert_eq!(editor.doc.size(), (120, 90));
        assert!(!editor.can_quit());
    }
}
