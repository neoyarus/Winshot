//! Detached editor. All transforms are from image pixels to client points.
//! Enlarging or moving the view never changes the exported resolution.
use crate::{
    capture::Goal,
    document::{Document, Edit, buttons},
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
use winshot_resources::tr;

mod camera;
mod saving;
use camera::Camera;
use saving::{After, Saves};
mod header;
pub(crate) mod resize;
use winshot_storage::Project;

impl Host {
    pub fn edit_import(&mut self, project: Project) -> Result<()> {
        let doc = Document::import(project, &self.prefs)?;
        self.open(Editor::new(doc, None, None, false));
        Ok(())
    }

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
        if !fallback
            && !self.isolated
            && let Some(path) = path.as_deref()
        {
            platform::recent_document(path);
        }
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
        doc.frame_options = false;
        self.open(Editor::new(doc, None, None, true));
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
    drag: Option<header::Drag>,
    saves: Saves,
    outgoing_file: Option<PathBuf>,
    last_title: String,
    default_title: String,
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
            drag: None,
            saves: Saves::default(),
            outgoing_file: None,
            last_title: String::new(),
            default_title: {
                let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
                unsafe {
                    windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now);
                }
                format!(
                    "{} · {:02}:{:02}:{:02}",
                    tr("macshot Editor"),
                    now.wHour,
                    now.wMinute,
                    now.wSecond
                )
            },
        }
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
                let path = self.requested_path().map(Path::to_owned);
                if path.is_none() && host.prefs.limit() == 0 {
                    if !host.output(&project, &self.doc.source, Output::Save, None)? {
                        return Ok(Flow::Keep);
                    }
                    self.id = None;
                }
                self.doc.remember(host);
                let preview = path.is_none() && host.prefs.limit() > 0;
                return self.queue_write(
                    host,
                    project,
                    self.doc.save_state(),
                    path,
                    After {
                        preview,
                        close: true,
                    },
                );
            }
            Edit::Project | Edit::ProjectAs => {
                let project = self.doc.project()?;
                let Some(path) =
                    host.project_destination(self.requested_path(), edit == Edit::ProjectAs)?
                else {
                    return Ok(Flow::Keep);
                };
                return self.queue_write(
                    host,
                    project,
                    self.doc.save_state(),
                    Some(path),
                    After::default(),
                );
            }
            Edit::Output(output) => {
                let project = self.doc.project()?;
                if host.output(&project, &self.doc.source, output, None)? {
                    self.doc.remember(host);
                    let after = After {
                        preview: matches!(output, Output::Copy | Output::Confirm),
                        close: output == Output::Copy
                            && host.prefs.flag("closeEditorAfterCopy", false),
                    };
                    return self.queue_write(host, project, self.doc.save_state(), None, after);
                }
            }
            Edit::Ocr => host.ocr(self.doc.raw_composite(), None),
            Edit::Translate | Edit::Retranslate => {
                self.doc.translate(
                    host,
                    host.prefs.string("translateTargetLang", "en"),
                    edit == Edit::Retranslate,
                )?;
            }
            Edit::Paste => self.doc.paste()?,
            Edit::Share => {
                let project = self.doc.share(host, false)?;
                return self.queue_write(
                    host,
                    project,
                    self.doc.save_state(),
                    None,
                    After::default(),
                );
            }
            Edit::FlipH => self.doc.canvas.flip_horizontal(),
            Edit::FlipV => self.doc.canvas.flip_vertical(),
            Edit::Crop if self.crop.is_none() => {
                use winshot_canvas::Tool;
                let tool = if self.doc.canvas.tool() == Tool::Crop {
                    Tool::Arrow
                } else {
                    Tool::Crop
                };
                self.doc.canvas.set_tool(tool);
                self.doc.canvas.select(&[]);
                self.doc.frame_options = false;
            }
            Edit::CropOptions | Edit::Crop => {
                if let Some(crop) = self.crop.take() {
                    if let Some(r) = crop.rect {
                        self.doc.canvas.crop(r.x as u32, r.y as u32, r.w, r.h);
                        self.camera = Camera::default();
                    }
                } else {
                    self.doc.canvas.commit_text();
                    self.doc.frame_options = false;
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
    fn title(&self) -> String {
        let Some(name) = self.path.as_ref().and_then(|p| p.file_stem()) else {
            return self.default_title.clone();
        };
        let suffix = if self.can_quit() { "" } else { " •" };
        format!("{}{suffix}", name.to_string_lossy())
    }
    fn viewport(mut screen: Rect) -> Rect {
        screen.min.y += 32.;
        screen.max -= vec2(50., 84.);
        screen
    }
    fn toolbar(&mut self, ctx: &egui::Context, host: &Host) -> Result<()> {
        self.doc.canvas.config.options_above = true;
        let size = self.doc.canvas.toolbar_size();
        let screen = ctx.content_rect();
        let width = screen.width() - 8.;
        let pos = screen.center_bottom() - vec2(size.x.min(width) / 2., size.y + 20.);
        egui::Area::new(egui::Id::new(("editor-tools", ctx.viewport_id())))
            .movable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                if size.x > width {
                    egui::ScrollArea::horizontal()
                        .max_width(width)
                        .show(ui, |ui| self.doc.toolbar(ui, &host.prefs))
                        .inner
                } else {
                    self.doc.toolbar(ui, &host.prefs)
                }
            });
        Ok(())
    }
    fn stage(&mut self, ui: &mut egui::Ui, host: &Host) -> Result<Option<Edit>> {
        let bounds = Self::viewport(ui.ctx().content_rect());
        let dpi = self.doc.canvas.scale() as f32;
        let base = self.base_region();
        let size = if self.crop.is_some() {
            (base.w, base.h)
        } else {
            self.doc.size()
        };
        let mut action = None;
        let pan = self.camera.navigate(
            ui,
            bounds,
            size,
            dpi,
            !self.doc.canvas.is_editing_text(),
            self.crop.is_some(),
        );
        let rect = self.camera.map(bounds, size, dpi);
        let margin = 40. * self.camera.factor(bounds, size, dpi);
        Document::track_copy_guard(
            ui,
            bounds.intersect(rect.expand(margin)),
            pan || self.doc.busy() || self.doc.canvas.is_editing_text(),
        );
        ui.painter().rect_filled(rect, 0, style::CANVAS);
        if let Some(crop) = &mut self.crop {
            let frame = self.doc.effects.beautify.take();
            let render = self.doc.show(ui, rect, false);
            self.doc.effects.beautify = frame;
            render?;
            let surface = Surface {
                bounds: rect,
                desktop: base,
                monitor: base,
                cursor: None,
                windows: &[],
                edges: None,
                crop: true,
            };
            crop.interact(ui, &surface, pan, |_| false);
            crop.paint(
                ui,
                &surface,
                true,
                self.doc.canvas.config.theme.accent.into(),
                true,
            );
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
            if self.doc.canvas.tool() == winshot_canvas::Tool::Crop && self.base_region() != base {
                self.camera = Camera::default();
                ui.ctx().request_repaint();
            }
            action = self.doc.keys(ui.ctx(), false, &host.prefs);
        }
        self.camera.paint_scrollbars(ui, bounds, size, dpi);
        Ok(action)
    }
}

impl View for Editor {
    fn preferences_changed(&mut self, prefs: &crate::preferences::Prefs) {
        crate::settings::refresh_canvas_controls(&mut self.doc.canvas, prefs);
    }
    fn edits(&self, file: Option<&Path>, history: Option<&str>) -> bool {
        if history.is_some() && history == self.id.as_deref() {
            return true;
        }
        file.is_some_and(|p| self.owns_project(p))
    }
    fn pending_writes(&self) -> bool {
        self.saves.busy()
    }
    fn poll_write(&mut self, host: &mut Host) -> Result<Flow> {
        self.acknowledge_write(host)
    }
    fn layout(&self) -> Layout {
        let monitor = platform::desktop::monitor(platform::desktop::cursor());
        let available = vec2(monitor.work.w as f32, monitor.work.h as f32) * (0.9 / monitor.scale);
        let min = vec2(800., 400.).min(available);
        let (w, h) = self.doc.canvas.base().dimensions();
        let size = (vec2(w as f32, h as f32) / self.doc.canvas.scale() as f32 + vec2(106., 156.))
            .clamp(min, available);
        let mut spec = Layout::window(Role::Editor, self.title(), size.x, size.y);
        spec.builder = spec
            .builder
            .with_min_inner_size(min)
            .with_decorations(false);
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
        self.poll_drag(ctx, host)?;
        let mut action = self.top(ctx, host)?;
        if self.crop.is_none() {
            let screen = ctx.content_rect();
            let mut size = buttons::size(false, &host.prefs);
            size.y = size.y.min(screen.height() - 64.);
            let pos = screen.right_top() + vec2(-20. - size.x, 36.);
            if let Some(edit) =
                self.doc
                    .outputs(ctx, Rect::from_min_size(pos, size), false, false, host)
            {
                action = Some(edit);
            }
        }
        if self.crop.is_none() && !host.prefs.flag("hideBottomToolbar", false) {
            self.toolbar(ctx, host)?;
        }
        let key = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(style::CANVAS))
            .show(ctx, |ui| self.stage(ui, host))
            .inner?;
        if action.is_none() {
            action = key;
        }
        if let Some(result) = self.doc.update(ctx, host, false)? {
            use crate::document::Completion;
            match result {
                Completion::Background(project) => {
                    host.copy_image(project.composite(), project.scale)?;
                    if host.prefs.flag("showFloatingThumbnail", true) {
                        host.thumbnail(Arc::new(project), None);
                    }
                }
                Completion::Ocr(preview) => host.deliver_ocr(*preview, None),
            }
        }
        if let Some(cmd) = action {
            ctx.request_repaint();
            return self.action(host, cmd);
        }
        Ok(Flow::Keep)
    }
    fn accepts_drop(&mut self, path: &std::path::Path) -> bool {
        // Dropping the title-bar drag back onto its own editor should not
        // re-open a flattened copy as a second, unrelated document.
        self.outgoing_file.take().as_deref() != Some(path)
    }
    fn can_quit(&self) -> bool {
        !self.new_capture && !self.doc.dirty() && !self.saves.busy()
    }
    fn close(&mut self, host: &mut Host) -> bool {
        self.doc.canvas.commit_text();
        if self.saves.busy() {
            self.saves.close_requested = true;
            return false;
        }
        if self.can_quit() || host.isolated {
            return true;
        }
        match platform::save_changes(host.current_hwnd) {
            platform::SaveChoice::Save => match self.action(host, Edit::Done) {
                Ok(flow) => flow == Flow::Close,
                Err(error) => {
                    host.show_error(error);
                    false
                }
            },
            platform::SaveChoice::Discard => true,
            platform::SaveChoice::Cancel => false,
        }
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
        let mut camera = Camera {
            zoom: Some(0.5),
            ..Default::default()
        };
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
        assert_eq!(
            camera.map(bounds, size, 1.5).min,
            bounds.min + Vec2::splat(40.)
        );
    }
    #[test]
    fn title_bar_drag_ignores_only_its_own_returning_file() {
        let doc = Document::from_project(
            Project::new(RgbaImage::new(80, 60)),
            &crate::preferences::Prefs::default(),
            true,
        )
        .unwrap();
        let mut editor = Editor::new(doc, None, None, false);
        let scratch = PathBuf::from("outgoing.png");
        editor.outgoing_file = Some(scratch.clone());
        assert!(!editor.accepts_drop(&scratch));
        assert!(editor.accepts_drop(&scratch));
        editor.outgoing_file = Some(scratch);
        assert!(editor.accepts_drop(std::path::Path::new("incoming.png")));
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
        editor.action(&mut host, Edit::CropOptions).unwrap();
        editor.crop.as_mut().unwrap().rect = Some(Region::new(5, 6, 50, 30));
        editor.action(&mut host, Edit::Crop).unwrap();
        assert_eq!(editor.doc.size(), (50, 30));
        assert!(!editor.can_quit());
        assert_eq!(editor.action(&mut host, Edit::Done).unwrap(), Flow::Keep);
        assert!(!editor.can_quit());
        host.wait_for_history().unwrap();
        host.tick();
        assert_eq!(editor.poll_write(&mut host).unwrap(), Flow::Close);
        assert!(editor.can_quit());
        assert_eq!(host.history.load(&id).unwrap().image.dimensions(), (50, 30));
        assert_eq!(host.history.list(true).unwrap().len(), 1);
        editor.doc.canvas.undo();
        assert_eq!(editor.doc.size(), (120, 90));
        assert!(!editor.can_quit());
    }
}
