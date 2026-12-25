//! The editor itself: it owns the project, the preview and the export, and lays out the window.

mod actions;
mod icons;
mod inspector;
mod preferences;
mod stage;
mod style;
mod timeline;
mod window;
pub use window::WindowCommand;

use crate::audio::Track;
use crate::captions;
use crate::document::{self, Document};
use crate::export::{self, Fidelity, Format, Job, Publication, Settings};
use crate::media::{FileStamp, Media};
use crate::model::*;
use crate::player::{OpenTexture, Player, Shown};
use crate::raster::Image;
use crate::render::Options;
use crate::timing::TimeMap;
pub use actions::{StudioAction, StudioFile};
use anyhow::Result;
use egui::{Align2, Color32, Key, Modifiers, Rect, Sense, TextureHandle, Ui, pos2, vec2};
use icons::Icon;
use inspector::{Section, Swatches};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use style::*;
use timeline::{Lane, Request, Timeline};
use winshot_resources::{tr, tr_format};

const TOP_BAR: f32 = 52.0;
const STAGE_BAR: f32 = 44.0;
const TRANSPORT: f32 = 50.0;
const SAVE_DELAY: Duration = Duration::from_millis(1200);

/// egui-winit substitutes clipboard commands for Ctrl+C/X/V. Give custom
/// editor bindings first refusal and consume a duplicate physical event too.
fn take_key(input: &mut egui::InputState, modifiers: Modifiers, key: Key) -> bool {
    let physical = |event: &egui::Event| match event {
        egui::Event::Key {
            key: actual,
            modifiers: held,
            pressed: true,
            ..
        } if *actual == key => Some(*held),
        _ => None,
    };
    let clipboard = |event: &egui::Event| {
        matches!(
            (event, key),
            (egui::Event::Copy, Key::C)
                | (egui::Event::Cut, Key::X)
                | (egui::Event::Paste(_), Key::V)
        )
    };
    let explicit = input.events.iter().find_map(physical);
    let held = explicit.unwrap_or_else(|| {
        // A menu command has no key event and can arrive with no modifiers.
        if input.modifiers.is_none() {
            Modifiers::COMMAND
        } else {
            input.modifiers
        }
    });
    let count = input.events.len();
    input.events.retain(|event| {
        !physical(event).is_some_and(|held| held.matches_exact(modifiers))
            && !(clipboard(event) && held.matches_exact(modifiers))
    });
    input.events.len() != count
}

fn saved_to(path: &Path) -> String {
    // Only the format string goes through platform and language adaptation.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    tr_format("Saved to %@", &[name.as_ref().into()])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialog {
    Export,
    Background,
    Camera,
    ImportSubtitles,
    ExportSubtitles,
}

struct Picker {
    kind: Dialog,
    settings: Settings,
    project: Project,
}

/// News from the threads that load things in the background.
enum Event {
    Thumbnail(usize, egui::ColorImage),
    Sound(Result<(Arc<Track>, Vec<f32>)>),
    Families(Vec<String>),
    Wallpaper(PathBuf, egui::ColorImage),
    Picked(Dialog, Option<PathBuf>),
    Captions(u64, Result<Vec<Caption>>),
    SubtitlesSaved(Result<PathBuf>),
}

/// Sends events and wakes the UI to look at them.
#[derive(Clone)]
struct Post {
    sender: Sender<Event>,
    ctx: egui::Context,
}

impl Post {
    fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        self.ctx.request_repaint();
    }
}

struct Status {
    text: String,
    error: bool,
    since: Instant,
}

/// Cancels a background task when dropped.
struct Task {
    id: u64,
    cancel: Arc<AtomicBool>,
    original: Vec<Caption>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Export {
    job: Job,
    project: Arc<Project>,
    settings: Settings,
    action: Option<StudioAction>,
}

/// The Studio video editor for one recording.
pub struct Studio {
    doc: Document,
    title: String,
    /// Known from the first frame on. Background threads use it to ask for a repaint.
    context: Option<egui::Context>,
    player: Option<Player>,
    shown: Option<(Project, Options)>,
    /// The preview's scale and when it was first wanted, so resizing a window settles first.
    scale: (f64, Instant),
    picture: Option<TextureHandle>,
    /// Drawn instead of `picture` when the window can use Studio's own textures.
    shown_picture: Option<Arc<Shown>>,
    open_texture: Option<OpenTexture>,
    track: Option<Arc<Track>>,

    section: Section,
    stage: stage::Stage,
    timeline: Timeline,
    resume: bool,
    typing: bool,
    focus_text: bool,
    swatches: Option<Swatches>,
    wallpapers: Vec<(PathBuf, Option<TextureHandle>)>,
    wallpapers_requested: bool,
    families: Vec<String>,

    events: (Sender<Event>, Receiver<Event>),
    closing: Arc<AtomicBool>,
    dialog: Option<Picker>,
    transcribing: Option<Task>,
    saving_subtitles: bool,
    tasks: u64,

    settings: Settings,
    save_hint: Option<PathBuf>,
    recording_folder: Option<PathBuf>,
    preferences: serde_json::Map<String, serde_json::Value>,
    undo_keys: Vec<egui::KeyboardShortcut>,
    redo_keys: Vec<egui::KeyboardShortcut>,
    export_panel: bool,
    export: Option<Export>,
    exported: Option<PathBuf>,
    action: Option<StudioAction>,
    last_export: Option<(PathBuf, FileStamp, Project, Settings)>,
    status: Option<Status>,
    save_at: Option<Instant>,
    _fonts: crate::text::CacheLease,
}

fn to_color_image(image: &Image) -> egui::ColorImage {
    egui::ColorImage::from_rgba_premultiplied([image.w, image.h], &image.px)
}

fn wallpaper_files() -> Vec<PathBuf> {
    let Some(root) =
        std::env::var_os("WINDIR").map(|w| Path::new(&w).join("Web").join("Wallpaper"))
    else {
        return vec![];
    };
    let mut folders = vec![root];
    let mut files = vec![];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if path.extension().is_some_and(|e| {
                ["jpg", "jpeg", "png"]
                    .iter()
                    .any(|k| e.eq_ignore_ascii_case(k))
            }) {
                files.push(path);
            }
        }
    }
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files.truncate(48);
    files
}

/// Probed media and saved edits. Loading may run off the UI thread before
/// any Windows playback devices or display resources are opened.
pub struct PreparedVideo {
    doc: Document,
    title: String,
}

impl Studio {
    /// Opens a video, with the project saved for it earlier if there is one.
    pub fn open(path: PathBuf) -> Result<Self> {
        Self::open_in(path, &document::projects_root())
    }

    fn open_in(path: PathBuf, projects: &Path) -> Result<Self> {
        Self::prepare_in(path, projects).map(Self::from_prepared)
    }

    pub fn prepare(path: PathBuf) -> Result<PreparedVideo> {
        Self::prepare_in(path, &document::projects_root())
    }

    pub fn prepare_in(path: PathBuf, projects: &Path) -> Result<PreparedVideo> {
        Self::prepare_with_progress(path, projects, |_| true)
    }

    /// Prepare the input on a worker. Returning false from the callback
    /// cancels a pending copy when the editor is closed.
    pub fn prepare_with_progress(
        path: PathBuf,
        projects: &Path,
        progress: impl FnMut(f32) -> bool,
    ) -> Result<PreparedVideo> {
        let media = Media::prepare(&path, progress)?;
        let title = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(PreparedVideo {
            doc: Document::open(&path, media, projects),
            title,
        })
    }

    pub fn from_prepared(video: PreparedVideo) -> Self {
        Self {
            doc: video.doc,
            title: video.title,
            context: None,
            player: None,
            shown: None,
            scale: (0.0, Instant::now()),
            picture: None,
            shown_picture: None,
            open_texture: None,
            track: None,
            section: Section::default(),
            stage: Default::default(),
            timeline: Timeline::default(),
            resume: false,
            typing: false,
            focus_text: false,
            swatches: None,
            wallpapers: vec![],
            wallpapers_requested: false,
            families: vec![crate::text::SYSTEM_FONT.into()],
            events: channel(),
            closing: Arc::new(AtomicBool::new(false)),
            dialog: None,
            transcribing: None,
            saving_subtitles: false,
            tasks: 0,
            settings: Settings::default(),
            save_hint: None,
            recording_folder: None,
            preferences: Default::default(),
            undo_keys: vec![egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)],
            redo_keys: vec![
                egui::KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z),
                egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::Y),
            ],
            export_panel: false,
            export: None,
            exported: None,
            action: None,
            last_export: None,
            status: None,
            save_at: None,
            _fonts: crate::text::CacheLease::new(),
        }
    }

    /// Lets the preview stay on the graphics card. The function opens a shared texture, given by its
    /// handle, in the device that draws this window. Call it before the first `show`.
    pub fn draw_textures(
        &mut self,
        open: impl Fn(isize) -> Option<(egui::TextureId, Box<dyn Send + Sync>)> + Send + 'static,
    ) {
        self.open_texture = Some(Box::new(open));
    }

    /// Keep the editable source as an MP4 and only quantize once, on export.
    pub fn prefer_gif(&mut self, fps: u32) {
        self.settings.format = Format::Gif;
        self.settings.gif_fps = fps.clamp(5, 30);
    }

    /// The path of an export that has just finished, once.
    pub fn take_export(&mut self) -> Option<PathBuf> {
        self.exported.take()
    }

    /// Includes native pickers until their results have been handled.
    pub fn is_busy(&self) -> bool {
        self.export.is_some()
            || self.transcribing.is_some()
            || self.dialog.is_some()
            || self.saving_subtitles
    }

    /// True when the project differs from how it was opened or last exported.
    pub fn is_dirty(&self) -> bool {
        self.doc.is_dirty()
    }

    /// Draws the editor into all of the available space.
    pub fn show(&mut self, ui: &mut Ui) {
        self.show_contents(ui, false);
    }

    /// Integrate the window controls directly into the editor toolbar.
    pub fn show_window(&mut self, ui: &mut Ui) -> Option<WindowCommand> {
        self.show_contents(ui, true)
    }

    fn show_contents(&mut self, ui: &mut Ui, window: bool) -> Option<WindowCommand> {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        if area.width() < 200.0 || area.height() < 200.0 {
            return None;
        }
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .id_salt("winshot studio"),
        );
        let ui = &mut child;
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        apply(ui);
        ui.painter().rect_filled(area, 0, WINDOW);

        self.start(ui.ctx());
        let picking = self.dialog.is_some();
        self.collect(ui.ctx());
        if picking {
            // The native dialog runs on another thread, so it cannot disable
            // this editor for us. Do not replay queued clicks on dismissal.
            ui.disable();
        }
        let before = self.settings;
        let look = self.doc.project.look.clone();
        self.keys(ui);
        self.typing = false;

        // Typing before a press and the drag after it are separate undo steps.
        if ui.input(|i| i.pointer.any_pressed()) && self.doc.settle() {
            self.schedule_save(ui.ctx());
        }

        let tracks = (area.height() - 366.0).clamp(180.0, 230.);
        let row = |top: f32, bottom: f32| {
            Rect::from_min_max(pos2(area.left(), top), pos2(area.right(), bottom))
        };
        let timeline = row(area.bottom() - tracks, area.bottom());
        let transport = row(timeline.top() - TRANSPORT, timeline.top());
        let bar = row(area.top(), area.top() + TOP_BAR);
        let middle = row(bar.bottom(), transport.top());
        let side = inspector::RAIL + inspector::PANEL_WIDTH;
        let (left, right) =
            middle.split_left_right_at_x(area.left() + side.min(area.width() * 0.6));

        self.show_inspector(ui, left);
        let (stage_bar, stage) = right.split_top_bottom_at_y(right.top() + STAGE_BAR);
        self.show_stage_bar(ui, stage_bar);
        self.show_stage(ui, stage);
        let zoom = self.show_transport(ui, transport);
        self.show_timeline(ui, timeline, zoom);
        let command = self.show_top_bar(ui, bar, window);
        let line = egui::Stroke::new(1.0_f32, SEPARATOR);
        ui.painter().hline(area.x_range(), bar.bottom(), line);
        ui.painter().hline(area.x_range(), transport.top(), line);
        ui.painter().vline(left.right(), middle.y_range(), line);

        // A gesture or a stretch of typing becomes one undo step when it ends.
        let busy = ui.input(|i| i.pointer.any_down()) || self.typing;
        if !busy && self.doc.settle() {
            self.schedule_save(ui.ctx());
        }
        self.remember_changes(before, &look);
        self.autosave();
        self.refresh_preview(ui, stage);
        command
    }

    fn time(&self) -> f64 {
        self.player
            .as_ref()
            .map_or(self.doc.project.trim_start, Player::time)
    }

    fn is_playing(&mut self) -> bool {
        self.player.as_mut().is_some_and(Player::is_playing)
    }

    fn has_camera(&self) -> bool {
        self.doc.project.camera_path.is_some() || self.doc.source.telemetry.camera.is_some()
    }

    fn post(&self, ctx: &egui::Context) -> Post {
        Post {
            sender: self.events.0.clone(),
            ctx: ctx.clone(),
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            error: false,
            since: Instant::now(),
        });
    }

    fn complain(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            error: true,
            since: Instant::now(),
        });
    }

    fn report(&mut self, result: Result<(), &'static str>) {
        if let Err(message) = result {
            self.complain(tr(message));
        }
    }

    /// Starts everything that loads in the background, on the first frame.
    fn start(&mut self, ctx: &egui::Context) {
        if self.context.is_some() {
            return;
        }
        self.context = Some(ctx.clone());

        let media = self.doc.source.media.clone();
        let count = (media.duration * 1.5).clamp(16.0, 120.0) as usize;
        self.timeline.thumbnails = vec![None; count];
        let (post, closing, source) = (self.post(ctx), self.closing.clone(), media.clone());
        std::thread::spawn(move || {
            // Without thumbnails the clip is plain, which is not worth an error message.
            let _ = source.thumbnails(count, 116, &closing, |i, image| {
                post.send(Event::Thumbnail(i, to_color_image(&image)))
            });
        });
        if media.audio_streams > 0 {
            let (post, closing) = (self.post(ctx), self.closing.clone());
            std::thread::spawn(move || {
                let loaded = Track::load(&media, &closing).map(|track| {
                    let peaks = track.peaks(2400, media.duration).unwrap_or_default();
                    (Arc::new(track), peaks)
                });
                if !closing.load(Ordering::Relaxed) {
                    post.send(Event::Sound(loaded));
                }
            });
        }
        self.wallpapers = wallpaper_files().into_iter().map(|p| (p, None)).collect();
        let post = self.post(ctx);
        std::thread::spawn(move || post.send(Event::Families(crate::text::families())));
    }

    /// Dozens of 4K pictures, so only once the wallpaper picker is on screen.
    fn load_wallpapers(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.wallpapers_requested, true) {
            return;
        }
        let paths: Vec<_> = self.wallpapers.iter().map(|w| w.0.clone()).collect();
        let (post, closing) = (self.post(ctx), self.closing.clone());
        std::thread::spawn(move || {
            for path in paths {
                if closing.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(image) = crate::render::load_picture(&path, 128) {
                    post.send(Event::Wallpaper(path, to_color_image(&image)));
                }
            }
        });
    }

    /// Takes in what the background threads have finished.
    fn collect(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.events.1.try_recv() {
            match event {
                Event::Thumbnail(i, image) => {
                    if let Some(slot) = self.timeline.thumbnails.get_mut(i) {
                        *slot =
                            Some(ctx.load_texture("studio thumbnail", image, Default::default()));
                    }
                }
                Event::Sound(Ok((track, peaks))) => {
                    self.timeline.waveform = peaks;
                    if let Some(player) = &self.player {
                        player.set_sound(track.clone());
                    }
                    self.track = Some(track);
                }
                Event::Sound(Err(error)) => self.complain(format!(
                    "{} · {error:#}",
                    tr("The recording's audio could not be read.")
                )),
                Event::Families(families) => self.families = families,
                Event::Wallpaper(path, image) => {
                    let texture = ctx.load_texture("studio wallpaper", image, Default::default());
                    if let Some(entry) = self.wallpapers.iter_mut().find(|w| w.0 == path) {
                        entry.1 = Some(texture);
                    }
                }
                Event::Picked(dialog, path) => {
                    if self
                        .dialog
                        .as_ref()
                        .is_none_or(|picker| picker.kind != dialog)
                    {
                        continue;
                    }
                    let picker = self.dialog.take().unwrap();
                    if let Some(path) = path {
                        if matches!(dialog, Dialog::Export | Dialog::ExportSubtitles)
                            && (picker.settings != self.settings
                                || picker.project != self.doc.project)
                        {
                            self.complain(tr("The project changed. Choose Save As again."));
                        } else {
                            self.picked(ctx, dialog, path);
                        }
                    }
                }
                Event::SubtitlesSaved(result) => {
                    self.saving_subtitles = false;
                    match result {
                        Ok(path) => self.say(saved_to(&path)),
                        Err(error) => self.complain(format!("{} · {error}", tr("Save failed"))),
                    }
                }
                Event::Captions(id, result) => {
                    if self.transcribing.as_ref().is_none_or(|t| t.id != id) {
                        continue;
                    }
                    let task = self.transcribing.take().unwrap();
                    if task.original != self.doc.project.captions {
                        self.complain(tr(
                            "Captions changed during transcription. Your edits were kept.",
                        ));
                        continue;
                    }
                    match result {
                        Ok(found) if found.is_empty() => {
                            self.complain(tr("No speech was recognized"))
                        }
                        Ok(found) => {
                            self.say(tr_format("Added %d captions", &[found.len().into()]));
                            self.doc.project.captions = found;
                            self.doc.project.look.captions.show = true;
                        }
                        Err(error) => self.complain(format!("{error:#}")),
                    }
                }
            }
        }
        if let Some(player) = &self.player {
            if let Some(shown) = player.take_shown() {
                self.shown_picture = Some(shown);
            }
            if let Some(image) = player.take_picture() {
                self.shown_picture = None;
                match &mut self.picture {
                    Some(texture) if texture.size() == image.size => {
                        texture.set_partial([0, 0], image, Default::default())
                    }
                    Some(texture) => texture.set(image, Default::default()),
                    None => {
                        self.picture =
                            Some(ctx.load_texture("studio preview", image, Default::default()))
                    }
                }
            }
            if let Some(error) = player.take_error() {
                self.complain(error);
            }
        }
        if let Some(result) = self.export.as_ref().and_then(|e| e.job.finished()) {
            let export = self.export.take().unwrap();
            match result {
                Ok(_) if export.action.is_some() => {
                    self.action = export.action;
                }
                Ok((path, stamp)) => {
                    self.doc.mark_clean(&export.project);
                    self.say(saved_to(&path));
                    self.last_export = stamp.map(|stamp| {
                        (
                            path.clone(),
                            stamp,
                            (*export.project).clone(),
                            export.settings,
                        )
                    });
                    self.exported = Some(path);
                }
                Err(error) if export::was_cancelled(&error) => self.say(tr("Cancelled")),
                Err(error) => self.complain(format!("{} · {error:#}", tr("Export failed"))),
            }
        }
    }

    fn schedule_save(&mut self, ctx: &egui::Context) {
        self.save_at = Some(Instant::now() + SAVE_DELAY);
        ctx.request_repaint_after(SAVE_DELAY + Duration::from_millis(20));
    }

    fn autosave(&mut self) {
        if self.save_at.is_some_and(|at| Instant::now() >= at) {
            self.save_at = None;
            if let Err(error) = self.doc.save() {
                self.complain(tr_format(
                    "Could not save the project: %@",
                    &[error.to_string().into()],
                ));
            }
        }
    }

    /// Sends the preview its project and scale when either has changed. The first call starts it.
    fn refresh_preview(&mut self, ui: &Ui, area: Rect) {
        let playing = self.is_playing();
        let layout = self.stage.layout(&self.doc);
        let canvas = stage::fit(area, &layout);
        let pixels = canvas.width() as f64 * ui.pixels_per_point() as f64;
        let wanted = ((pixels / layout.width).clamp(0.05, 1.0) * 20.0).ceil() / 20.0;
        if self.scale.0 != wanted {
            self.scale = (wanted, Instant::now());
        }
        let current = self.shown.as_ref().map(|s| s.1.scale);
        const SETTLE: Duration = Duration::from_millis(150);
        let scale = match current {
            // Every new scale restarts the decoder, so wait until a resize pauses.
            Some(current) if current != wanted && self.scale.1.elapsed() < SETTLE => {
                ui.ctx().request_repaint_after(SETTLE);
                current
            }
            _ => wanted,
        };
        let options = Options {
            scale,
            still_camera: stage::is_spatial(self.doc.selection) && !playing,
            uncropped: self.stage.cropping,
            hidden_text: self.stage.editing(),
        };
        if self
            .shown
            .as_ref()
            .is_none_or(|(project, shown)| *shown != options || *project != self.doc.project)
        {
            let project = Arc::new(self.doc.project.clone());
            match &self.player {
                Some(player) => player.show(project, options),
                None => {
                    let ctx = ui.ctx().clone();
                    let source = self.doc.source.clone();
                    // Without a delay, egui draws twice for every picture.
                    let repaint = move || ctx.request_repaint_after(Duration::from_millis(1));
                    let window = self.open_texture.take();
                    let player = Player::new(source, project, options, window, repaint);
                    if let Some(track) = &self.track {
                        player.set_sound(track.clone());
                    }
                    self.player = Some(player);
                }
            }
            self.shown = Some((self.doc.project.clone(), options));
        }
    }

    // --- Actions ---

    fn seek(&mut self, time: f64) {
        let time = time.clamp(0.0, self.doc.duration());
        if let Some(player) = &mut self.player {
            player.seek(time);
        }
    }

    fn pause(&mut self) {
        if let Some(player) = &mut self.player {
            player.pause();
        }
    }

    fn toggle_play(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.stage.cropping = false;
            if let Some(player) = &mut self.player {
                player.play();
            }
        }
    }

    fn step(&mut self, seconds: f64) {
        self.pause();
        let p = &self.doc.project;
        self.seek((self.time() + seconds).clamp(p.trim_start, p.trim_end));
    }

    fn jump(&mut self, forward: bool) {
        self.pause();
        let now = self.time();
        let (start, end) = (self.doc.project.trim_start, self.doc.project.trim_end);
        let times = self.doc.boundaries().into_iter();
        self.seek(if forward {
            times
                .filter(|t| *t > now + 0.02)
                .fold(f64::MAX, f64::min)
                .min(end)
        } else {
            times
                .filter(|t| *t < now - 0.02)
                .fold(f64::MIN, f64::max)
                .max(start)
        });
    }

    fn auto_zoom(&mut self) {
        match self.doc.add_auto_zooms() {
            Ok(1) if winshot_resources::language() == "en" => self.say("Added 1 zoom"),
            Ok(count) => self.say(tr_format("Added %d zooms", &[count.into()])),
            Err(message) => self.complain(tr(message)),
        }
    }

    fn add_text(&mut self, time: f64) {
        self.pause();
        let visible = self.doc.add_text(time);
        self.seek(visible);
        self.focus_text = true;
    }

    fn add_blur(&mut self, time: f64) {
        self.pause();
        self.doc.add_censor(time);
        if let Some((start, end)) = self.doc.selection.and_then(|s| self.doc.range(s)) {
            self.seek((start + 0.3).min(end));
        }
    }

    /// Put the selected title on screen and edit it directly on the stage.
    fn edit_text(&mut self) {
        let Some((start, end)) = self.doc.selection.and_then(|s| self.doc.range(s)) else {
            return;
        };
        self.pause();
        if !(start..end).contains(&self.time()) {
            self.seek((start + end) / 2.0);
        }
        self.stage.begin_edit(&self.doc);
    }

    fn generate_captions(&mut self) {
        let (Some(track), Some(ctx)) = (self.track.clone(), self.context.clone()) else {
            return;
        };
        self.tasks += 1;
        let task = Task {
            id: self.tasks,
            cancel: Arc::new(AtomicBool::new(false)),
            original: self.doc.project.captions.clone(),
        };
        let (id, cancel) = (task.id, task.cancel.clone());
        let (post, max) = (self.post(&ctx), self.doc.project.look.captions.max_words);
        std::thread::spawn(move || {
            let result =
                captions::transcribe(&track, &cancel).map(|words| captions::group(&words, max));
            post.send(Event::Captions(id, result));
        });
        self.transcribing = Some(task);
    }

    fn open_dialog(&mut self, dialog: Dialog) {
        let Some(ctx) = self.context.clone().filter(|_| self.dialog.is_none()) else {
            return;
        };
        if dialog == Dialog::ExportSubtitles && self.saving_subtitles {
            return;
        }
        self.pause();
        self.stage.commit_edit(&mut self.doc);
        self.dialog = Some(Picker {
            kind: dialog,
            settings: self.settings,
            project: self.doc.project.clone(),
        });
        self.export_panel = false;
        let post = self.post(&ctx);
        let folder = if matches!(dialog, Dialog::Export | Dialog::ExportSubtitles)
            && self.save_hint.is_some()
        {
            self.save_hint.clone()
        } else {
            self.doc.source.media.path.parent().map(Path::to_path_buf)
        };
        let (title, format) = (self.title.clone(), self.settings.format);
        std::thread::spawn(move || {
            let mut picker = rfd::FileDialog::new().set_title(tr(match dialog {
                Dialog::Export => "Save As…",
                Dialog::Background => "Choose Image…",
                Dialog::Camera => "Open Video...",
                Dialog::ImportSubtitles => "Import",
                Dialog::ExportSubtitles => "Export Subtitles (.srt)…",
            }));
            if let Some(folder) = folder {
                picker = picker.set_directory(folder);
            }
            let path = match dialog {
                Dialog::Export => {
                    let extension = format.extension();
                    picker
                        .add_filter(extension.to_uppercase(), &[extension])
                        .set_file_name(format!("{title}.{extension}"))
                        .save_file()
                }
                Dialog::Background => picker
                    .add_filter(
                        tr("Image"),
                        &[
                            "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "heic",
                        ],
                    )
                    .pick_file(),
                Dialog::Camera => picker
                    .add_filter(
                        tr("Recording"),
                        &["mp4", "mov", "mkv", "webm", "avi", "m4v"],
                    )
                    .pick_file(),
                Dialog::ImportSubtitles => picker.add_filter(tr("Captions"), &["srt"]).pick_file(),
                Dialog::ExportSubtitles => picker
                    .add_filter(tr("Captions"), &["srt"])
                    .set_file_name(format!("{title}.srt"))
                    .save_file(),
            };
            post.send(Event::Picked(dialog, path));
        });
    }

    fn picked(&mut self, ctx: &egui::Context, dialog: Dialog, path: PathBuf) {
        match dialog {
            Dialog::Export => match Publication::confirmed(&path) {
                Ok(mode) => self.start_export(ctx, path, None, mode),
                Err(error) => self.complain(format!("{} · {error}", tr("Save failed"))),
            },
            Dialog::Background => {
                if let Err(error) = self.doc.import_background(&path) {
                    self.complain(format!("{} · {error}", tr("Import failed")));
                }
            }
            Dialog::Camera => match Media::open(&path) {
                Ok(_) => {
                    self.doc.project.camera_path = Some(path);
                    self.doc.project.look.camera.show = true;
                }
                Err(error) => self.complain(format!("{error:#}")),
            },
            Dialog::ImportSubtitles => {
                let found = std::fs::read(&path)
                    .map(|b| captions::from_srt(&String::from_utf8_lossy(&b)))
                    .unwrap_or_default();
                if found.is_empty() {
                    self.complain(tr("No subtitles were found in this file"));
                } else {
                    self.say(tr_format("Added %d captions", &[found.len().into()]));
                    self.doc.project.captions = found;
                    self.doc.project.look.captions.show = true;
                    self.doc.project.sanitize();
                }
            }
            Dialog::ExportSubtitles => {
                let publication = match Publication::confirmed(&path) {
                    Ok(mode) => mode,
                    Err(error) => return self.complain(format!("{} · {error}", tr("Save failed"))),
                };
                self.saving_subtitles = true;
                let project = self.doc.project.clone();
                let closing = self.closing.clone();
                let post = self.post(ctx);
                std::thread::spawn(move || {
                    let saved = export::save_subtitles(&project, &path, publication, &closing)
                        .map(|()| path);
                    post.send(Event::SubtitlesSaved(saved));
                });
            }
        }
    }

    /// The Windows host supplies a recording folder or asks where to save.
    /// Standalone uses of the widget retain the original Rust fallback.
    fn default_destination(&self) -> Option<(PathBuf, Publication)> {
        let (folder, name) = if self.save_hint.is_some() {
            let folder = self
                .recording_folder
                .as_ref()
                .filter(|path| path.is_dir())?;
            (folder.as_path(), self.title.clone())
        } else {
            (
                self.doc
                    .source
                    .media
                    .path
                    .parent()
                    .unwrap_or(Path::new(".")),
                format!("{} edited", self.title),
            )
        };
        let extension = self.settings.format.extension();
        (1..)
            .map(|n| {
                folder.join(if n == 1 {
                    format!("{name}.{extension}")
                } else {
                    format!("{name} {n}.{extension}")
                })
            })
            .find_map(|path| match FileStamp::read(&path) {
                Ok(None) => Some((path, Publication::New)),
                Ok(Some(stamp))
                    if self
                        .last_export
                        .as_ref()
                        .is_some_and(|(saved, expected, ..)| {
                            path.as_os_str().eq_ignore_ascii_case(saved.as_os_str())
                                && stamp == *expected
                        }) =>
                {
                    Some((path, Publication::SaveAs(Some(stamp))))
                }
                Err(_) if !path.exists() => {
                    // Let the export report an inaccessible destination.
                    Some((path, Publication::New))
                }
                _ => None,
            })
    }

    fn save(&mut self, ctx: &egui::Context) {
        if self.export.is_some() || self.dialog.is_some() {
            return;
        }
        if self.save_hint.is_none()
            && let Some(path) = self.current_export()
        {
            self.say(saved_to(&path));
            self.exported = Some(path);
            self.export_panel = false;
            return;
        }
        match self.default_destination() {
            Some((path, publication)) => {
                self.start_export(ctx, path, None, publication);
            }
            None => self.open_dialog(Dialog::Export),
        }
    }

    fn start_export(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        action: Option<StudioAction>,
        publication: Publication,
    ) {
        if self.export.is_some() || self.dialog.is_some() {
            return;
        }
        self.export_panel = false;
        self.status = None;
        self.pause();
        let project = Arc::new(self.doc.project.clone());
        let repaint = ctx.clone();
        let job = Job::start(
            self.doc.source.clone(),
            project.clone(),
            self.settings,
            path,
            publication,
            move || repaint.request_repaint(),
        );
        self.export = Some(Export {
            job,
            project,
            settings: self.settings,
            action,
        });
    }

    fn keys(&mut self, ui: &Ui) {
        let ctx = ui.ctx();
        // `typing` still describes the previous frame, which is when the focus was decided.
        if self.typing
            || self.stage.editing().is_some()
            || !ui.is_enabled()
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let focused = ctx.memory(|m| m.focused().is_some());
        let pressed =
            |modifiers: Modifiers, key: Key| ctx.input_mut(|i| take_key(i, modifiers, key));
        let (none, shift, ctrl) = (Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND);

        if self
            .undo_keys
            .iter()
            .any(|s| pressed(s.modifiers, s.logical_key))
        {
            self.doc.undo();
            self.schedule_save(ctx);
        }
        if self
            .redo_keys
            .iter()
            .any(|s| pressed(s.modifiers, s.logical_key))
        {
            self.doc.redo();
            self.schedule_save(ctx);
        }
        if pressed(ctrl, Key::C) && self.export.is_none() {
            self.deliver(ctx, StudioAction::Copy);
        }
        if pressed(ctrl | shift, Key::S) && self.export.is_none() {
            self.open_dialog(Dialog::Export);
        }
        if pressed(ctrl, Key::S) && self.export.is_none() {
            self.save(ctx);
        }
        if pressed(ctrl, Key::E) && self.export.is_none() {
            self.export_panel = !self.export_panel;
        }
        // A focused button or slider needs these keys itself.
        if !focused {
            let frame = 1.0 / self.doc.source.media.rate.fps();
            if pressed(none, Key::Space) {
                self.toggle_play();
            }
            if pressed(shift, Key::ArrowLeft) || pressed(none, Key::J) {
                self.step(-1.0);
            }
            if pressed(shift, Key::ArrowRight) {
                self.step(1.0);
            }
            if pressed(none, Key::ArrowLeft) {
                self.step(-frame);
            }
            if pressed(none, Key::ArrowRight) {
                self.step(frame);
            }
        }
        if pressed(none, Key::Home) {
            self.seek(self.doc.project.trim_start);
        }
        if pressed(none, Key::End) {
            self.seek(self.doc.project.trim_end);
        }
        if self.doc.selection.is_some()
            && (pressed(none, Key::Delete) || pressed(none, Key::Backspace))
        {
            self.doc.delete_selection();
        }
        if pressed(none, Key::Escape) {
            if self.export_panel {
                self.export_panel = false;
            } else if let Some(export) = &self.export {
                export.job.cancel();
            } else if self.stage.cropping {
                self.stage.cropping = false;
            } else {
                self.doc.selection = None;
            }
        }
        let time = self.time();
        if pressed(none, Key::I) {
            self.doc.set_trim(Some(time), None);
        }
        if pressed(none, Key::O) {
            self.doc.set_trim(None, Some(time));
        }
        if pressed(none, Key::Z) {
            let added = self.doc.add_zoom(time);
            self.report(added);
        }
        if pressed(none, Key::C) {
            let added = self.doc.add_cut(time);
            self.report(added);
        }
        if pressed(none, Key::T) {
            self.add_text(time);
        }
        if pressed(none, Key::K) {
            self.pause();
        }
        if pressed(none, Key::L) && !self.is_playing() {
            self.toggle_play();
        }
    }

    // --- Layout ---

    fn show_top_bar(&mut self, ui: &mut Ui, area: Rect, window: bool) -> Option<WindowCommand> {
        ui.painter().rect_filled(area, 0, WINDOW);
        let command = if window {
            window::controls(ui, area)
        } else {
            None
        };
        let mut buttons = area.shrink2(vec2(16., 0.));
        if window {
            buttons.min.x = area.left() + 84.;
            buttons.max.x -= window::CAPTION;
        }
        let row = |ui: &mut Ui, layout| {
            ui.new_child(egui::UiBuilder::new().max_rect(buttons).layout(layout))
        };
        let mut left = row(ui, egui::Layout::left_to_right(egui::Align::Center));
        left.spacing_mut().item_spacing.x = 2.0;
        let undo = left.add_enabled_ui(self.doc.can_undo(), |ui| {
            icon_button(ui, Icon::Undo, "Undo", vec2(32.0, 30.0), false)
        });
        if undo.inner.clicked() {
            self.doc.undo();
            self.schedule_save(ui.ctx());
        }
        let redo = left.add_enabled_ui(self.doc.can_redo(), |ui| {
            icon_button(ui, Icon::Redo, "Redo", vec2(32.0, 30.0), false)
        });
        if redo.inner.clicked() {
            self.doc.redo();
            self.schedule_save(ui.ctx());
        }

        let mut right = row(ui, egui::Layout::right_to_left(egui::Align::Center));
        right.set_max_width((buttons.width() - 84.).max(72.));
        let button = right.add_enabled_ui(self.export.is_none(), |ui| {
            Pill::new("Export")
                .icon(Icon::Export)
                .tone(Tone::Primary)
                .show(ui)
        });
        let button = button.inner;
        if button.clicked() {
            self.export_panel = !self.export_panel;
        }
        if right
            .add_enabled_ui(self.export.is_none(), |ui| {
                Pill::new("Copy")
                    .icon(Icon::Copy)
                    .show(ui)
                    .on_hover_text(tr("Copy the edited video to the clipboard"))
            })
            .inner
            .clicked()
        {
            self.deliver(ui.ctx(), StudioAction::Copy);
        }
        if let Some(export) = &self.export {
            let (cancelling, progress) = (export.job.is_cancelling(), export.job.progress());
            if right
                .add_enabled_ui(!cancelling, |ui| {
                    Pill::new("Cancel").icon(Icon::Close).show(ui)
                })
                .inner
                .clicked()
            {
                export.job.cancel();
            }
            let text = if cancelling {
                tr("Cancelling...")
            } else {
                format!(
                    "{} {}  {:.0}%",
                    tr("Export"),
                    self.settings.format.extension().to_uppercase(),
                    progress * 100.
                )
            };
            right.add(egui::Label::new(egui::RichText::new(text).color(SECONDARY)).truncate());
            let bar = Rect::from_min_max(pos2(area.left(), area.bottom() - 2.0), area.max);
            let filled = Rect::from_min_size(bar.min, vec2(bar.width() * progress, 2.0));
            ui.painter().rect_filled(filled, 0, ACCENT);
        } else if self.transcribing.is_some() {
            right.add(egui::Spinner::new().size(14.0));
            right.add(
                egui::Label::new(egui::RichText::new(tr("Transcribing…")).color(SECONDARY))
                    .truncate(),
            );
        } else if let Some(status) = &self.status {
            let left = Duration::from_millis(if status.error { 7000 } else { 3500 })
                .saturating_sub(status.since.elapsed());
            if left.is_zero() {
                self.status = None;
            } else {
                ui.ctx().request_repaint_after(left);
                let color = if status.error { DANGER } else { SECONDARY };
                // Left of the buttons.
                let mut place = right.available_rect_before_wrap();
                place.min.x = place
                    .min
                    .x
                    .max(place.max.x - (area.width() * 0.3).max(120.));
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                right.scope_builder(
                    egui::UiBuilder::new().max_rect(place).layout(layout),
                    |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&status.text).color(color))
                                .truncate(),
                        )
                        .on_hover_text(&status.text);
                    },
                );
            }
        }

        // Keep a long translated status and a long filename in separate
        // regions. Shift the center label only when there is no room for it.
        let gap = Rect::from_min_max(
            pos2(left.min_rect().right() + 10., area.top()),
            pos2(right.min_rect().left() - 10., area.bottom()),
        );
        if gap.width() > 48. {
            let width = gap.width().min(area.width() * 0.36);
            let center = pos2(
                area.center().x.clamp(
                    gap.left() + width * 0.5,
                    (gap.right() - width * 0.5).max(gap.left() + width * 0.5),
                ),
                area.center().y,
            );
            let (w, h) = export::output_size(&self.doc.source, &self.doc.project, 1.0);
            let details = format!("{w}×{h}  ·  {}", file_size(self.doc.source.media.bytes));
            let title = line(ui.painter(), &self.title, font(13.), TEXT, width);
            let at = pos2(center.x - title.size().x * 0.5, center.y - 17.);
            if title.elided {
                ui.interact(
                    Rect::from_min_size(at, title.size()),
                    ui.id().with("source title"),
                    Sense::hover(),
                )
                .on_hover_text(&self.title);
            }
            ui.painter().galley(at, title, TEXT);
            let details = line(ui.painter(), &details, mono(11.), TERTIARY, width);
            ui.painter().galley(
                center + vec2(0., 9.) - details.size() * 0.5,
                details,
                TERTIARY,
            );
        }
        self.show_export_panel(ui, &button);
        command
    }

    /// An area of its own rather than an egui popup, which would close when the resolution menu opens.
    fn show_export_panel(&mut self, ui: &Ui, button: &egui::Response) {
        if !self.export_panel {
            return;
        }
        const WIDTH: f32 = 308.0;
        let ctx = ui.ctx().clone();
        let at = pos2(
            button.rect.right() - WIDTH - 28.0,
            button.rect.bottom() + 8.0,
        );
        let panel = egui::Area::new(ui.id().with("export"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(&ctx, |ui| {
                apply(ui);
                egui::Frame::popup(ui.style())
                    .fill(RAISED)
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        ui.label(egui::RichText::new(tr("Export")).font(font(15.0)));
                        let settings = &mut self.settings;
                        segments(
                            ui,
                            Some("Format"),
                            &[(Format::Mp4, "MP4"), (Format::Gif, "GIF")],
                            &mut settings.format,
                        );
                        ui.label(tr("Resolution"));
                        ui.add_space(-4.0);
                        let (w, h) = export::output_size(&self.doc.source, &self.doc.project, 1.0);
                        let longest = w.max(h) as f64;
                        let mut scales = vec![1.0];
                        scales.extend(
                            [3840.0, 2560.0, 1920.0, 1280.0, 960.0, 640.0]
                                .iter()
                                .filter(|t| **t < longest * 0.98)
                                .map(|t| t / longest),
                        );
                        let nearest = scales.iter().copied().min_by(|a, b| {
                            (a - settings.scale)
                                .abs()
                                .total_cmp(&(b - settings.scale).abs())
                        });
                        let mut selected_scale = nearest.unwrap_or(1.0);
                        let choices: Vec<_> = scales
                            .iter()
                            .map(|&scale| {
                                let (w, h) =
                                    export::output_size(&self.doc.source, &self.doc.project, scale);
                                (
                                    scale,
                                    if scale == 1.0 {
                                        format!("{w} × {h}  ({})", tr("Original"))
                                    } else {
                                        format!("{w} × {h}")
                                    },
                                )
                            })
                            .collect();
                        if popup_choice(ui, "resolution", WIDTH, &choices, &mut selected_scale) {
                            settings.scale = selected_scale;
                        }
                        if settings.format == Format::Mp4 {
                            let qualities = [
                                (Fidelity::High, "High"),
                                (Fidelity::Medium, "Medium"),
                                (Fidelity::Low, "Low"),
                            ];
                            segments(ui, Some("Quality"), &qualities, &mut settings.quality);
                        } else {
                            let rates =
                                [(10, "10"), (15, "15"), (20, "20"), (25, "25"), (30, "30")];
                            segments(ui, Some("Frame rate"), &rates, &mut settings.gif_fps);
                        }
                        let (w, h) = export::output_size(
                            &self.doc.source,
                            &self.doc.project,
                            settings.scale,
                        );
                        let map = TimeMap::new(&self.doc.project);
                        let length = clock(map.duration());
                        let mut summary = format!("{w}×{h}  ·  {length}");
                        if let Some(bytes) = export::estimated_bytes(
                            &self.doc.source,
                            &self.doc.project,
                            *settings,
                            &map,
                        ) {
                            summary.push_str(&format!("  ·  ~{}", file_size(bytes)));
                        }
                        ui.label(
                            egui::RichText::new(summary)
                                .font(mono(11.0))
                                .color(SECONDARY),
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            let width = (WIDTH - 16.) / 3.;
                            if Pill::new("Copy")
                                .icon(Icon::Copy)
                                .width(width)
                                .show(ui)
                                .clicked()
                            {
                                self.deliver(ui.ctx(), StudioAction::Copy);
                            }
                            if Pill::new("Save As…").width(width).show(ui).clicked() {
                                self.open_dialog(Dialog::Export);
                            }
                            if Pill::new("Save")
                                .icon(Icon::Save)
                                .tone(Tone::Primary)
                                .width(width)
                                .show(ui)
                                .clicked()
                            {
                                self.save(ui.ctx());
                            }
                        });
                        let current = self.current_export();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            let width = if current.is_some() {
                                (WIDTH - 8.) / 2.
                            } else {
                                WIDTH
                            };
                            if Pill::new("Upload")
                                .icon(Icon::Upload)
                                .width(width)
                                .show(ui)
                                .clicked()
                            {
                                self.request_upload();
                            }
                            if let Some(path) = &current
                                && Pill::new("Show in Finder")
                                    .icon(Icon::Folder)
                                    .width(width)
                                    .show(ui)
                                    .clicked()
                            {
                                self.export_panel = false;
                                self.action = Some(StudioAction::Reveal(path.clone()));
                            }
                        });
                        if let Some(path) = current
                            && Pill::new("Share")
                                .icon(Icon::Export)
                                .width(WIDTH)
                                .show(ui)
                                .clicked()
                        {
                            self.export_panel = false;
                            self.action = Some(StudioAction::Share(path));
                        }
                    });
            });
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !panel.response.rect.contains(p) && !button.rect.contains(p))
        });
        if outside && !egui::Popup::is_any_open(&ctx) {
            self.export_panel = false;
        }
    }

    fn show_stage_bar(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 0, STAGE);
        let (label, tone) = if self.stage.cropping {
            ("Done", Tone::Primary)
        } else {
            ("Crop", Tone::Normal)
        };
        let measure = |key| {
            ui.painter()
                .layout_no_wrap(tr(key), font(12.5), TEXT)
                .size()
                .x
        };
        let aspect_width = (measure("Auto") + 38.).clamp(66., 120.);
        let spacing = ui.spacing().item_spacing.x;
        let mut width = 17. + 3. * spacing + aspect_width + measure(label) + 42.;
        if self.stage.cropping {
            width += spacing + measure("Reset") + 24.;
        }
        let width = width.min((area.width() - 8.).max(1.));
        let row = Rect::from_center_size(area.center(), vec2(width, 28.0));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let (icon, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        icons::draw(ui.painter(), Icon::Aspect, icon, SECONDARY);
        let choices: Vec<_> = Aspect::ALL.iter().map(|a| (*a, tr(a.label()))).collect();
        popup_choice(
            &mut ui,
            "aspect ratio",
            aspect_width,
            &choices,
            &mut self.doc.project.look.frame.aspect,
        );
        let (gap, _) = ui.allocate_exact_size(vec2(1.0, 18.0), Sense::hover());
        ui.painter().rect_filled(gap, 0, SEPARATOR);
        if Pill::new(label)
            .icon(Icon::Crop)
            .tone(tone)
            .show(&mut ui)
            .clicked()
        {
            self.stage.cropping = !self.stage.cropping;
            self.doc.selection = None;
            self.pause();
        }
        if self.stage.cropping && Pill::new("Reset").show(&mut ui).clicked() {
            self.doc.project.crop = crate::model::Rect::UNIT;
        }
    }

    fn show_stage(&mut self, ui: &mut Ui, area: Rect) {
        let playing = self.is_playing();
        let camera = self.has_camera().then(|| self.time());
        let shown = self.shown_picture.as_ref().map(|shown| shown.0);
        let picture = shown.or_else(|| self.picture.as_ref().map(TextureHandle::id));
        match self
            .stage
            .show(ui, area, &mut self.doc, picture, playing, camera)
        {
            Some(stage::Request::Pause) => self.pause(),
            Some(stage::Request::EditText) => self.edit_text(),
            None => {}
        }
        self.typing |= self.stage.editing().is_some();
    }

    /// Returns a zoom factor when a timeline zoom button was pressed.
    fn show_transport(&mut self, ui: &mut Ui, area: Rect) -> Option<f32> {
        ui.painter().rect_filled(area, 0, PANEL);
        let row = |ui: &mut Ui, layout| {
            ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(area.shrink2(vec2(14.0, 0.0)))
                    .layout(layout),
            )
        };
        let now = self.time();
        let pointer = self.doc.source.telemetry.has_pointer();

        let mut left = row(ui, egui::Layout::left_to_right(egui::Align::Center));
        left.set_max_width((area.width() * 0.5 - 178.).max(64.));
        let add = Pill::new("Add").icon(Icon::Plus).menu().show(&mut left);
        egui::Popup::menu(&add).show(|ui| {
            apply(ui);
            ui.set_min_width(140.0);
            let entry = |ui: &mut Ui, label: &str, key: &str| {
                ui.add(egui::Button::new(tr(label)).shortcut_text(key))
                    .clicked()
            };
            if entry(ui, "Zoom", "Z") {
                let added = self.doc.add_zoom(now);
                self.report(added);
            }
            if pointer && entry(ui, "Auto Zoom", "") {
                self.auto_zoom();
            }
            ui.separator();
            if entry(ui, "Cut", "C") {
                let added = self.doc.add_cut(now);
                self.report(added);
            }
            if entry(ui, "Speed", "") {
                let added = self.doc.add_speed(now);
                self.report(added);
            }
            if entry(ui, "Freeze Frame", "") {
                self.doc.add_freeze(now);
            }
            ui.separator();
            if entry(ui, "Text", "T") {
                self.add_text(now);
            }
            if entry(ui, "Blur", "") {
                self.add_blur(now);
            }
            if entry(ui, "Caption", "") {
                let added = self.doc.add_caption(now);
                self.report(added);
            }
        });
        if pointer
            && area.width() > 900.0
            && left.available_width() > 88.
            && Pill::new("Auto Zoom")
                .icon(Icon::Sparkles)
                .show(&mut left)
                .clicked()
        {
            self.auto_zoom();
        }

        let map = TimeMap::new(&self.doc.project);
        let playing = self.is_playing();
        let center = area.center();
        let place = |x: f32, w: f32, h: f32| {
            Rect::from_center_size(pos2(center.x + x, center.y), vec2(w, h))
        };
        let button = |ui: &mut Ui, x: f32, icon, name: &str, size: f32| {
            let rect = place(x, size, size);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            icon_button(&mut child, icon, name, rect.size(), false).clicked()
        };
        if button(ui, 44.0, Icon::Previous, "Previous edit", 30.0) {
            self.jump(false);
        }
        let (icon, name) = if playing {
            (Icon::Pause, "Pause")
        } else {
            (Icon::Play, "Play")
        };
        if button(ui, 88.0, icon, name, 36.0) {
            self.toggle_play();
        }
        if button(ui, 132.0, Icon::Next, "Next edit", 30.0) {
            self.jump(true);
        }
        let split = pos2(center.x - 64.0, center.y);
        ui.painter().text(
            split,
            Align2::RIGHT_CENTER,
            clock(map.output(now)),
            mono(13.5),
            Color32::WHITE,
        );
        ui.painter().text(
            split + vec2(7.0, 0.0),
            Align2::LEFT_CENTER,
            format!("/ {}", clock(map.duration())),
            mono(13.5),
            TERTIARY,
        );

        let mut zoom = ui.input(|i| {
            if self.typing || self.export_panel || i.modifiers.command || i.modifiers.alt {
                return None;
            }
            if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                Some(1.6)
            } else if !i.modifiers.shift && i.key_pressed(Key::Minus) {
                Some(1. / 1.6)
            } else {
                None
            }
        });
        let mut right = row(ui, egui::Layout::right_to_left(egui::Align::Center));
        right.set_max_width((area.width() * 0.5 - 164.).max(142.));
        right.spacing_mut().item_spacing.x = 5.0;
        if icon_button(
            &mut right,
            Icon::ZoomIn,
            "Zoom in timeline",
            vec2(30.0, 28.0),
            false,
        )
        .clicked()
        {
            zoom = Some(1.6);
        }
        if Pill::new("Fit").show(&mut right).clicked() {
            self.timeline.fit();
        }
        if icon_button(
            &mut right,
            Icon::ZoomOut,
            "Zoom out timeline",
            vec2(30.0, 28.0),
            false,
        )
        .clicked()
        {
            zoom = Some(1.0 / 1.6);
        }
        if self.doc.source.media.audio_streams > 0 {
            let muted = &mut self.doc.project.muted;
            let (icon, name) = if *muted {
                (Icon::Muted, "Unmute")
            } else {
                (Icon::Speaker, "Mute")
            };
            if icon_button(&mut right, icon, name, vec2(30.0, 28.0), *muted).clicked() {
                *muted = !*muted;
            }
        }
        zoom
    }

    fn show_timeline(&mut self, ui: &mut Ui, area: Rect, zoom: Option<f32>) {
        let (now, playing) = (self.time(), self.is_playing());
        for request in self
            .timeline
            .show(ui, area, &mut self.doc, now, playing, zoom)
        {
            match request {
                Request::ScrubStart => {
                    self.resume = self.is_playing();
                    self.pause();
                }
                Request::ScrubEnd => {
                    if std::mem::take(&mut self.resume) {
                        self.toggle_play();
                    }
                }
                Request::Seek(time) => {
                    self.pause();
                    self.seek(time);
                }
                Request::Add(Lane::Zoom, time) => {
                    let added = self.doc.add_zoom(time);
                    self.report(added);
                }
                Request::Add(Lane::Edits, time) => {
                    let added = self.doc.add_cut(time);
                    self.report(added);
                }
                Request::Add(Lane::Captions, time) => {
                    let added = self.doc.add_caption(time);
                    self.report(added);
                }
                Request::Add(_, time) => self.add_text(time),
                Request::AddBlur(time) => self.add_blur(time),
                Request::AddFreeze(time) => self.doc.add_freeze(time),
                Request::AddSpeed(time) => {
                    let added = self.doc.add_speed(time);
                    self.report(added);
                }
                Request::EditText => self.edit_text(),
            }
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        // Closing the window right after an edit must not lose it.
        let _ = self.save_project();
    }
}

#[cfg(test)]
mod tests;
