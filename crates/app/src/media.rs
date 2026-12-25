//! Recording controls and video editor windows.
use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    output::{Source, unique_path},
    platform::{
        self, clipboard,
        desktop::{self, Region},
        share,
    },
    preferences::Prefs,
    settings::recording_config,
};
use anyhow::{Result, ensure};
use egui::{self, Key, Rect, vec2};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;
use winshot_recording::{Config, Recorder, StartCancellation, WebcamPreview};
use winshot_resources::tr;
use winshot_studio::{PreparedVideo, Studio, StudioAction, WindowCommand};

mod camera;
mod delivery;
mod devices;
mod hud;
mod options;
mod overlays;
mod session;
mod setup;
use delivery::Delivery;
use options::{Destination, Options};

pub enum RecordAction {
    Wait,
    Start(bool),
    Move(egui::Vec2),
    Cancel,
}
pub struct RecordPanel {
    gif: bool,
    camera: camera::CameraPreview,
    devices: devices::DevicePicker,
    meter: setup::Meter,
    pub options: Options,
}
impl RecordPanel {
    pub fn new(gif: bool, prefs: &Prefs, allow_live: bool) -> Self {
        Self {
            gif,
            camera: camera::CameraPreview::new(prefs.flag("recordWebcam", false), allow_live),
            devices: Default::default(),
            meter: Default::default(),
            options: Options::new(prefs),
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        host: &mut Host,
        rect: Rect,
        screen: Rect,
        region: Region,
        scale: f32,
    ) -> RecordAction {
        let prefs = &mut host.prefs;
        self.camera.show(
            ctx,
            prefs,
            rect,
            (region.w, region.h),
            scale,
            !host.isolated,
        );
        let level = self.meter.read(ctx, prefs, !host.isolated);
        let popup = egui::Popup::is_any_open(ctx);
        let mut result = self.toolbar(ctx, prefs, rect, screen, !host.isolated, level);
        if !popup
            && !ctx.wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(Key::Escape))
        {
            result = RecordAction::Cancel;
        }
        if matches!(result, RecordAction::Cancel) {
            self.camera.stop();
        }
        result
    }
    pub fn take_camera(&mut self) -> Option<WebcamPreview> {
        self.camera.take_stream()
    }
}

fn adjusted_config(prefs: &Prefs, gif: bool, scale: f32) -> Config {
    let mut config = recording_config(prefs, gif);
    if let Some(camera) = &mut config.webcam {
        camera.size = (camera.size as f32 * scale).round() as u32;
    }
    if gif {
        config.gif.scale = (config.gif.scale / scale).clamp(0.1, 1.);
    }
    config
}

pub(crate) struct RecordingArea {
    region: Region,
    scale: f32,
}

fn clip_recording(region: Region, screen: Region) -> Option<Region> {
    region
        .clip(screen)
        .filter(|area| area.w >= 2 && area.h >= 2)
}

impl Host {
    pub fn check_recording(&self, region: Region) -> Result<RecordingArea> {
        ensure!(
            !self.isolated,
            "Live recording is disabled in isolated mode"
        );
        ensure!(
            !self.has(Role::Recording),
            "A recording is already in progress"
        );
        let monitor = desktop::monitor(region.center());
        let region = clip_recording(region, monitor.bounds)
            .ok_or_else(|| anyhow::anyhow!(tr("Select a larger area to record")))?;
        Ok(RecordingArea {
            region,
            scale: monitor.scale,
        })
    }
    pub fn start_recording(
        &mut self,
        area: RecordingArea,
        gif: bool,
        options: Options,
        source: &Source,
        preview: Option<WebcamPreview>,
        previous: HWND,
    ) {
        let RecordingArea { region, scale } = area;
        let config = options.config(&self.prefs, gif, scale);
        let relative = source
            .names(&self.prefs, true)
            .relative_path(self.prefs.text(
                "recordingFilenameTemplate",
                winshot_storage::DEFAULT_RECORDING_TEMPLATE,
            ));
        let job = StartRecording {
            border: platform::border::Border::new(
                region,
                crate::settings::theme(&self.prefs).accent.into(),
            )
            .ok(),
            directory: self.paths.data.join("Recordings"),
            delivery: Delivery {
                relative,
                destination: options.destination,
                gif: gif.then(|| config.gif.clone()),
            },
            config,
            region,
            hidden: options.hide_hud,
            highlight: self.prefs.flag("recordMouseHighlight", false),
            preview,
        };
        self.stop_requested = false;
        if options.delay == 0 {
            job.begin(self);
        } else {
            if let Some(preview) = &job.preview {
                preview.stop();
            }
            self.open(RecordingCountdown {
                region,
                scale,
                previous,
                until: Instant::now() + Duration::from_secs(options.delay.into()),
                job: Some(job),
            });
        }
    }
    pub fn stop_recording(&mut self) {
        self.stop_requested = true;
        if let Some(cancel) = &self.recording_start {
            cancel.cancel();
        }
    }
    fn deliver_recording(
        &mut self,
        path: PathBuf,
        delivery: Destination,
        gif_export: Option<u32>,
    ) -> Result<()> {
        if self.is_quitting() {
            return Ok(());
        }
        match delivery {
            Destination::Explorer => platform::reveal(&path)?,
            Destination::Clipboard | Destination::Save => {
                clipboard::copy_file(&path)?;
                // A late capture warning or GIF fallback is still on screen.
                // WPF confirms this action with sound and leaves that warning up.
                self.capture_sound();
            }
            Destination::Editor => self.open_studio(path, gif_export)?,
        }
        Ok(())
    }
    pub fn studio(&mut self, path: PathBuf) -> Result<()> {
        self.open_studio(path, None)
    }
    fn open_studio(&mut self, path: PathBuf, gif_export: Option<u32>) -> Result<()> {
        ensure!(
            path.is_file(),
            "{} “{}”",
            tr("Could not open"),
            path.display()
        );
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let projects = self.paths.data.join("VideoProjects");
        let progress = Arc::new(AtomicU32::new(0));
        let reporter = Arc::downgrade(&progress);
        let frame = studio_frame(
            self.prefs.get(STUDIO_FRAME),
            desktop::monitor(desktop::cursor()),
            desktop::monitor,
        );
        self.open(VideoEditor {
            state: VideoState::Loading(
                Task::start(move || {
                    Studio::prepare_with_progress(path, &projects, |fraction| {
                        let Some(progress) = reporter.upgrade() else {
                            return false;
                        };
                        progress.store(fraction.to_bits(), Ordering::Relaxed);
                        true
                    })
                }),
                gif_export,
                progress,
            ),
            name,
            sharing: None,
            upload: None,
            initial_frame: Some(frame),
        });
        Ok(())
    }
}

const STUDIO_FRAME: &str = "NSWindow Frame macshot.videoEditor";

fn studio_frame(
    saved: Option<[i32; 4]>,
    current: desktop::Monitor,
    monitor: impl FnOnce((i32, i32)) -> desktop::Monitor,
) -> Region {
    if let Some([x, y, w, h]) = saved
        && (1..=32768).contains(&w)
        && (1..=32768).contains(&h)
    {
        let rect = Region::new(x, y, w as u32, h as u32);
        if rect
            .clip(monitor(rect.center()).work)
            .is_some_and(|r| r.w > 100 && r.h > 64)
        {
            return rect;
        }
    }
    let work = current.work;
    let width = (work.w as f32 * 0.9).min((1100. * current.scale).max(work.w as f32 * 0.84));
    let height = (work.h as f32 * 0.92).min((720. * current.scale).max(work.h as f32 * 0.86));
    work.centered(width.round() as u32, height.round() as u32)
}

struct VideoEditor {
    state: VideoState,
    name: String,
    sharing: Option<share::Share>,
    upload: Option<winshot_upload::UploadSettings>,
    initial_frame: Option<Region>,
}
enum VideoState {
    Loading(Task<PreparedVideo>, Option<u32>, Arc<AtomicU32>),
    Ready(Box<Studio>),
}
impl View for VideoEditor {
    fn layout(&self) -> Layout {
        let frame = self.initial_frame.unwrap_or_else(|| {
            studio_frame(None, desktop::monitor(desktop::cursor()), desktop::monitor)
        });
        let screen = desktop::monitor(frame.center());
        let size = vec2(frame.w as f32, frame.h as f32) / screen.scale;
        let available = vec2(screen.work.w as f32, screen.work.h as f32) / screen.scale;
        let mut spec = Layout::window(
            Role::Studio,
            format!("Winshot Studio · {}", self.name),
            size.x,
            size.y,
        );
        spec.builder = spec
            .builder
            .with_min_inner_size(vec2(980., 640.).min(available))
            .with_decorations(false);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HTCAPTION, PostMessageW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WM_NCRBUTTONUP,
        };
        if let Some(frame) = self.initial_frame.take() {
            // Layout::float is topmost. Restore a normal window's physical
            // coordinates once, before the host displays the first frame.
            unsafe {
                SetWindowPos(
                    host.current_hwnd,
                    std::ptr::null_mut(),
                    frame.x,
                    frame.y,
                    frame.w as i32,
                    frame.h as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            ctx.request_repaint();
        }
        if let VideoState::Loading(task, gif_export, progress) = &self.state {
            match task.poll() {
                Some(Ok(video)) => {
                    let mut studio = Studio::from_prepared(video);
                    let gpu = host.gpu.clone();
                    studio.draw_textures(move |handle| {
                        gpu.open(handle)
                            .map(|picture| (picture.id, Box::new(picture) as _))
                    });
                    studio.configure(host.prefs.as_json(), host.paths.save_dir(&host.prefs));
                    if let Some(fps) = *gif_export {
                        studio.prefer_gif(fps);
                    }
                    self.state = VideoState::Ready(Box::new(studio));
                }
                Some(Err(error)) => {
                    host.show_error(error);
                    return Ok(Flow::Close);
                }
                None => {
                    let mut cancel = ctx.input(|i| i.key_pressed(Key::Escape));
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space((ui.available_height() / 2. - 56.).max(0.));
                            ui.label(tr("Preparing video..."));
                            ui.add_space(8.);
                            let fraction = f32::from_bits(progress.load(Ordering::Relaxed));
                            if fraction < 1. {
                                ui.add(
                                    egui::ProgressBar::new(fraction)
                                        .desired_width(280.)
                                        .show_percentage(),
                                );
                            } else {
                                ui.spinner();
                            }
                            ui.add_space(8.);
                            cancel |= ui.button(tr("Cancel")).clicked();
                        });
                    });
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return Ok(if cancel { Flow::Close } else { Flow::Keep });
                }
            }
        }
        let VideoState::Ready(studio) = &mut self.state else {
            unreachable!()
        };
        if ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            })
        }) {
            let keys = crate::settings::canvas_shortcuts(&host.prefs);
            studio.set_command_keys(keys.undo, keys.redo);
        }
        studio.set_save_location(
            host.prefs.path("recordingSaveDirectory"),
            host.paths.save_dir(&host.prefs),
        );
        let command = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| studio.show_window(ui))
            .inner;
        if let Some(changed) = studio.take_preferences() {
            host.prefs.merge(changed);
            host.preferences_changed();
        }
        // Save is acknowledged in the title bar. Copy and Upload render an
        // unsaved edit privately without forcing an extra Save dialog.
        if let Some(action) = studio.take_action() {
            ensure!(
                !host.isolated,
                "External actions are disabled in isolated mode"
            );
            match action {
                StudioAction::Copy(file) => {
                    clipboard::copy_file(file.path())?;
                    file.keep_for_clipboard();
                    studio.copied();
                    ctx.request_repaint();
                }
                StudioAction::RequestUpload => {
                    let settings = host.upload_settings();
                    let ready = host.check_studio_upload(&settings);
                    self.upload = ready.is_ok().then_some(settings);
                    studio.prepare_upload(ctx, ready);
                    ctx.request_repaint();
                }
                StudioAction::Upload(file) => {
                    if let Some(settings) = self.upload.take() {
                        host.upload_studio_file(settings, file)?;
                    }
                }
                StudioAction::Reveal(path) => platform::reveal(&path)?,
                StudioAction::Share(path) => {
                    self.sharing = Some(share::file(&path, host.current_hwnd)?);
                }
            }
        }
        match command {
            Some(WindowCommand::Close) if self.close(host) => return Ok(Flow::Close),
            Some(WindowCommand::Menu) => {
                let (x, y) = desktop::cursor();
                let position = ((y as u16 as u32) << 16) | x as u16 as u32;
                unsafe {
                    PostMessageW(
                        host.current_hwnd,
                        WM_NCRBUTTONUP,
                        HTCAPTION as usize,
                        position as isize,
                    );
                }
            }
            _ => {}
        }
        Ok(Flow::Keep)
    }
    fn can_quit(&self) -> bool {
        !matches!(&self.state, VideoState::Ready(studio) if studio.is_busy() || studio.needs_save())
    }
    fn close(&mut self, host: &mut Host) -> bool {
        if let VideoState::Ready(studio) = &mut self.state {
            if studio.is_busy()
                && !host.isolated
                && !platform::ask(&tr("Stop the current operation and close the editor?"))
            {
                return false;
            }
            if let Err(error) = studio.save_project() {
                host.show_error(error.into());
                return false;
            }
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed};
            let hwnd = host.current_hwnd;
            let mut bounds = windows_sys::Win32::Foundation::RECT::default();
            if !hwnd.is_null()
                && unsafe {
                    IsIconic(hwnd) == 0
                        && IsZoomed(hwnd) == 0
                        && GetWindowRect(hwnd, &mut bounds) != 0
                }
            {
                let r = Region::from_rect(bounds);
                host.prefs
                    .set(STUDIO_FRAME, [r.x, r.y, r.w as i32, r.h as i32]);
                host.preferences_changed();
            }
        }
        true
    }
}
struct RecordingCountdown {
    region: Region,
    scale: f32,
    previous: HWND,
    until: Instant,
    job: Option<StartRecording>,
}
impl View for RecordingCountdown {
    fn layout(&self) -> Layout {
        crate::capture::countdown_layout(self.region, self.scale, true)
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if host.stop_requested
            || host.is_quitting()
            || crate::capture::countdown_ui(ctx, self.until)
        {
            platform::hide(host.current_hwnd);
            return Ok(Flow::Close);
        }
        if Instant::now() >= self.until {
            platform::hide(host.current_hwnd);
            platform::focus(std::mem::replace(&mut self.previous, std::ptr::null_mut()));
            if let Some(job) = self.job.take() {
                job.begin(host);
            }
            return Ok(Flow::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        Ok(Flow::Keep)
    }
    fn finish(&mut self, _host: &mut Host) {
        platform::focus(self.previous);
    }
}

struct StartRecording {
    config: Config,
    region: Region,
    directory: PathBuf,
    delivery: Delivery,
    border: Option<platform::border::Border>,
    hidden: bool,
    highlight: bool,
    preview: Option<WebcamPreview>,
}

impl StartRecording {
    fn begin(self, host: &mut Host) {
        let Self {
            config,
            directory,
            region,
            delivery,
            border,
            hidden,
            highlight,
            preview,
        } = self;
        let relative = delivery.relative.clone();
        let cancel = StartCancellation::default();
        host.recording_start = Some(cancel.clone());
        host.open(Recording {
            border,
            camera: None,
            effects: None,
            state: RecordState::Starting(Task::start(move || {
                session::Active::start(&directory, &relative, config, region, cancel, preview)
            })),
            region,
            hidden,
            delivery,
            highlight,
        });
        host.refresh();
    }
}

enum RecordState {
    Starting(Task<session::Active>),
    Live(Box<session::Active>),
    Saving(Task<Option<session::Take>>),
    Closed,
}
struct Recording {
    border: Option<platform::border::Border>,
    camera: Option<camera::LiveBubble>,
    effects: Option<overlays::Preview>,
    state: RecordState,
    region: Region,
    hidden: bool,
    delivery: Delivery,
    highlight: bool,
}

impl Recording {
    fn advance(&mut self, host: &mut Host) -> Result<Flow> {
        let state = std::mem::replace(&mut self.state, RecordState::Closed);
        self.state = match state {
            RecordState::Starting(task) => match task.poll() {
                Some(Ok(active)) if host.stop_requested => {
                    RecordState::Saving(Task::start(move || {
                        active.cancel_start();
                        Ok(None)
                    }))
                }
                Some(Err(_)) if host.stop_requested => return Ok(Flow::Close),
                Some(result) => {
                    host.recording_start = None;
                    let active = result?;
                    if !host.stop_requested && !host.isolated {
                        let scale = desktop::monitor(self.region.center()).scale;
                        self.effects = active
                            .recorder
                            .live_effects(self.highlight, scale)
                            .map(overlays::Preview::new);
                        if let Some(live) = active.recorder.live_camera() {
                            self.camera = Some(camera::LiveBubble::new(live, scale));
                        }
                    }
                    RecordState::Live(Box::new(active))
                }
                None => RecordState::Starting(task),
            },
            RecordState::Live(rec) if host.stop_requested || rec.recorder.is_finished() => {
                self.camera = None;
                self.effects = None;
                self.border = None;
                RecordState::Saving(Task::start(move || rec.finish().map(Some)))
            }
            RecordState::Saving(task) => match task.poll() {
                Some(result) => {
                    if let Some(take) = result? {
                        self.delivery.start(host, take)?;
                    }
                    return Ok(Flow::Close);
                }
                None => RecordState::Saving(task),
            },
            RecordState::Closed => return Ok(Flow::Close),
            other => other,
        };
        if let RecordState::Live(active) = &mut self.state {
            let warnings = active.recorder.warnings();
            if warnings.len() > active.reported {
                host.notice(warnings[active.reported..].join("\n"), true);
                active.reported = warnings.len();
            }
        }
        Ok(Flow::Keep)
    }
}
impl View for Recording {
    fn layout(&self) -> Layout {
        let m = desktop::monitor(self.region.center());
        let bounds = if self.hidden {
            Region::new(-24000, -24000, 16, 16)
        } else {
            hud::region(self.region, m.work, m.scale)
        };
        let mut layout = Layout::float(Role::Recording, tr("Recording"), bounds, false).excluded();
        layout.builder = layout.builder.with_transparent(true);
        layout
    }
    fn close(&mut self, host: &mut Host) -> bool {
        host.stop_recording();
        false
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        match self.advance(host) {
            Ok(Flow::Keep) => {}
            Err(error) => {
                host.show_error(error);
                return Ok(Flow::Close);
            }
            flow => return flow,
        }
        if let Some(camera) = &mut self.camera {
            match camera.update(&mut host.prefs) {
                Ok(true) => {}
                Ok(false) => self.camera = None,
                Err(error) => {
                    self.camera = None;
                    host.notice(
                        format!("{} · {error:#}", tr("Webcam preview unavailable")),
                        true,
                    );
                }
            }
        }
        if let Some(effects) = self.effects.as_mut()
            && let RecordState::Live(active) = &self.state
            && let Err(error) = effects.update(active.recorder.is_paused())
        {
            self.effects = None;
            host.notice(format!("{} · {error:#}", tr("Preview unavailable")), true);
        }
        if !self.hidden {
            let status = match &self.state {
                RecordState::Live(active) => hud::Status::Live {
                    elapsed: active.recorder.elapsed(),
                    paused: active.recorder.is_paused(),
                },
                RecordState::Starting(_) => hud::Status::Starting,
                RecordState::Saving(_) | RecordState::Closed => hud::Status::Saving,
            };
            match hud::show(ctx, &host.prefs, status) {
                Some(hud::Action::Stop) => host.stop_recording(),
                Some(hud::Action::TogglePause) => {
                    if let RecordState::Live(active) = &self.state {
                        if active.recorder.is_paused() {
                            active.recorder.resume();
                        } else {
                            active.recorder.pause();
                        }
                    }
                }
                None => {}
            }
        }
        ctx.request_repaint_after(Duration::from_millis(
            if self.camera.is_some() || self.effects.is_some() {
                30
            } else {
                80
            },
        ));
        Ok(Flow::Keep)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_uses_the_part_of_the_selection_on_its_display() {
        let left = Region::new(-1600, 0, 1600, 900);
        let right = Region::new(0, 0, 1920, 1080);
        let selection = Region::new(-300, 120, 640, 250);
        assert_eq!(
            clip_recording(selection, left),
            Some(Region::new(-300, 120, 300, 250))
        );
        assert_eq!(
            clip_recording(selection, right),
            Some(Region::new(0, 120, 340, 250))
        );
        assert_eq!(clip_recording(Region::new(-1, 120, 640, 250), left), None);
    }

    #[test]
    fn recording_names_keep_app_and_no_app_templates_without_window_titles() {
        let mut prefs = Prefs::default();
        prefs.set("recordingFilenameTemplateNoApp", "Entire Display");
        let mut source = Source {
            app: "Player".into(),
            title: "Private Document".into(),
        };
        let template = "{app} {window}";
        assert_eq!(source.names(&prefs, true).filename(template), "Player");
        assert_eq!(
            source.names(&prefs, false).filename(template),
            "Player Private Document"
        );
        source.app.clear();
        assert_eq!(
            source.names(&prefs, true).relative_path(template),
            PathBuf::from("Entire Display")
        );
    }
    #[test]
    fn studio_restores_a_visible_physical_frame_or_centers_on_the_current_display() {
        let bounds = Region::new(-2400, 0, 2400, 1400);
        let screen = desktop::Monitor {
            bounds,
            work: bounds,
            scale: 1.5,
        };
        let restored = studio_frame(Some([-2100, 50, 1600, 1050]), screen, |_| screen);
        assert_eq!(restored, Region::new(-2100, 50, 1600, 1050));
        for saved in [None, Some([20, 0, 1200, 800]), Some([-1900, 50, -10, 780])] {
            assert_eq!(
                studio_frame(saved, screen, |_| screen),
                bounds.centered(2016, 1204)
            );
        }
    }
    #[test]
    fn hud_stays_on_screen_and_out_of_the_selected_area() {
        let work = Region::new(-1600, 0, 1600, 900);
        for y in [0, 250, 600] {
            let r = Region::new(-1400, y, 640, 250);
            let hud = hud::region(r, work, 1.5);
            assert_eq!(hud.clip(work), Some(hud));
            assert!(hud.clip(r).is_none());
        }
        assert_eq!(hud::elapsed(Duration::from_secs(3842)), "64:02");
        assert_eq!(hud::elapsed(Duration::from_secs(49)), "00:49");
    }
    #[test]
    fn recorder_scales_camera_and_gif_only_once() {
        let mut prefs = Prefs::default();
        prefs.set("recordWebcam", true);
        prefs.set("webcamSizePoints", 120.);
        let config = adjusted_config(&prefs, true, 2.);
        assert_eq!(config.gif.scale, 0.5);
        assert_eq!(config.webcam.unwrap().size, 240);
    }
}
