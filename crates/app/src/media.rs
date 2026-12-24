//! Recording controls and video editor windows. Screen, camera and microphone
//! streams start only after an explicit recording action.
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
    style,
};
use anyhow::{Result, ensure};
use egui::{self, Key, Rect, RichText, vec2};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use winshot_recording::{Config, Recorder};
use winshot_resources::{icon_button, tr};
use winshot_studio::{PreparedVideo, Studio};

mod camera;
mod devices;
mod options;
use options::{Destination, Options};

pub enum RecordAction {
    Wait,
    Start(bool),
    Back,
    Cancel,
}
pub struct RecordPanel {
    gif: bool,
    camera: camera::CameraPreview,
    devices: devices::DevicePicker,
    pub options: Options,
}
impl RecordPanel {
    pub fn new(gif: bool, prefs: &Prefs) -> Self {
        Self {
            gif,
            camera: Default::default(),
            devices: Default::default(),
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
        let width = screen.width().min(522.);
        let x = (rect.center().x - width * 0.5)
            .clamp(screen.left(), (screen.right() - width).max(screen.left()));
        let y = if rect.bottom() + 66. < screen.bottom() {
            rect.bottom() + 12.
        } else if rect.top() - 66. > screen.top() {
            rect.top() - 58.
        } else {
            screen.bottom() - 50.
        };
        let mut result = RecordAction::Wait;
        egui::Area::new(egui::Id::new(("record-panel", ctx.viewport_id())))
            .movable(false)
            .fixed_pos(egui::pos2(x, y))
            .show(ctx, |ui| {
                style::surface().inner_margin(8).show(ui, |ui| {
                    ui.set_max_width(width - 16.);
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.horizontal_wrapped(|ui| {
                        if icon_button(ui, "chevron.left", "Back", false).clicked() {
                            result = RecordAction::Back;
                        }
                        egui::ComboBox::from_id_salt("record-format")
                            .width(66.)
                            .selected_text(if self.gif { "GIF" } else { "MP4" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.gif, false, "MP4");
                                ui.selectable_value(&mut self.gif, true, "GIF");
                            });
                        for (key, icon, label, audio) in [
                            (
                                "recordMouseHighlight",
                                "cursorarrow.click",
                                "Highlight Mouse Clicks",
                                false,
                            ),
                            ("recordKeystroke", "keyboard", "Show Keystrokes", false),
                            ("recordWebcam", "web.camera", "Webcam Overlay", false),
                            (
                                "recordSystemAudio",
                                "speaker.wave.2.fill",
                                "Record System Audio",
                                true,
                            ),
                            ("recordMicAudio", "mic.fill", "Record Microphone", true),
                        ] {
                            let on = prefs.flag(key, false);
                            ui.add_enabled_ui(!self.gif || !audio, |ui| {
                                let response =
                                    icon_button(ui, icon, label, on && (!audio || !self.gif));
                                self.devices.menu(
                                    &response,
                                    key,
                                    prefs,
                                    !host.isolated,
                                    &mut self.camera,
                                );
                                if response.clicked() {
                                    prefs.set(key, !on);
                                    if key == "recordWebcam" && !on {
                                        self.camera.request();
                                    }
                                }
                            });
                        }
                        let fps = if self.gif {
                            &mut self.options.gif_fps
                        } else {
                            &mut self.options.fps
                        };
                        egui::ComboBox::from_id_salt("record-fps")
                            .width(78.)
                            .selected_text(format!("{fps} fps"))
                            .show_ui(ui, |ui| {
                                let rates = if self.gif {
                                    &[5, 10, 15, 20, 24, 30]
                                } else {
                                    &[15, 24, 30, 48, 60, 120]
                                };
                                for &rate in rates {
                                    ui.selectable_value(fps, rate, format!("{rate} fps"));
                                }
                            });
                        self.options.menu(ui, prefs);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr("Record"))
                                        .color(egui::Color32::WHITE)
                                        .strong(),
                                )
                                .fill(egui::Color32::from_rgb(197, 42, 61))
                                .min_size(vec2(65., 30.)),
                            )
                            .clicked()
                        {
                            result = RecordAction::Start(self.gif);
                        }
                        if icon_button(ui, "xmark", "Cancel", false).clicked() {
                            result = RecordAction::Cancel;
                        }
                    });
                });
            });
        if !ctx.wants_keyboard_input() && !egui::Popup::is_any_open(ctx) {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                result = RecordAction::Cancel;
            }
            if ctx.input(|i| i.key_pressed(Key::Enter)) {
                result = RecordAction::Start(self.gif);
            }
        }
        self.camera.action(ctx, result)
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
impl Host {
    pub fn check_recording(&self, region: Region) -> Result<()> {
        ensure!(
            !self.isolated,
            "Live recording is disabled in isolated mode"
        );
        ensure!(
            !self.has(Role::Recording),
            "A recording is already in progress"
        );
        ensure!(
            region.w >= 2 && region.h >= 2,
            "Select a larger area to record"
        );
        ensure!(
            region.clip(desktop::monitor(region.center()).bounds) == Some(region),
            "Select a recording area on one display"
        );
        Ok(())
    }
    pub fn start_recording(
        &mut self,
        region: Region,
        gif: bool,
        options: Options,
        source: &Source,
    ) -> Result<()> {
        self.check_recording(region)?;
        let monitor = desktop::monitor(region.center());
        let config = options.config(&self.prefs, gif, monitor.scale);
        let delivery = options.destination;
        let gif_export = (gif && delivery == Destination::Editor).then_some(options.gif_fps);
        let relative = source
            .names(&self.prefs, true)
            .relative_path(self.prefs.text(
                "recordingFilenameTemplate",
                winshot_storage::DEFAULT_RECORDING_TEMPLATE,
            ));
        let path = unique_path(
            &self.paths.recordings(&self.prefs),
            &relative,
            if gif && gif_export.is_none() {
                "gif"
            } else {
                "mp4"
            },
        )?;
        let hidden = options.hide_hud && !self.prefs.flag("hideMenuBarIcon", false);
        let delay = options.delay;
        self.stop_requested = false;
        self.open(Recording {
            border: platform::border::Border::new(region).ok(),
            camera: None,
            state: RecordState::Countdown(Box::new(StartRecording {
                config,
                region,
                path,
                until: Instant::now() + Duration::from_secs(delay.into()),
            })),
            progress: Default::default(),
            region,
            hidden,
            delivery,
            gif_export,
        });
        self.refresh();
        Ok(())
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
                self.capture_sound();
                self.notice(format!("{} · {}", tr("Copied"), path.display()), false);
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
        self.open(VideoEditor {
            state: VideoState::Loading(Task::start(move || Studio::prepare(path)), gif_export),
            name,
        });
        Ok(())
    }
}
struct VideoEditor {
    state: VideoState,
    name: String,
}
enum VideoState {
    Loading(Task<PreparedVideo>, Option<u32>),
    Ready(Box<Studio>),
}
impl View for VideoEditor {
    fn layout(&self) -> Layout {
        let mut spec = Layout::window(
            Role::Studio,
            format!("Winshot Studio · {}", self.name),
            1360.,
            870.,
        );
        spec.builder = spec.builder.with_min_inner_size([850., 540.]);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if let VideoState::Loading(task, gif_export) = &self.state {
            match task.poll() {
                Some(Ok(video)) => {
                    let mut studio = Studio::from_prepared(video);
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
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.centered_and_justified(|ui| ui.spinner());
                    });
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return Ok(if ctx.input(|i| i.key_pressed(Key::Escape)) {
                        Flow::Close
                    } else {
                        Flow::Keep
                    });
                }
            }
        }
        let VideoState::Ready(studio) = &mut self.state else {
            unreachable!()
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| studio.show(ui));
        if let Some(path) = studio.take_export() {
            host.open(ExportResult {
                path,
                sharing: None,
            });
        }
        Ok(Flow::Keep)
    }
    fn can_quit(&self) -> bool {
        !matches!(&self.state,VideoState::Ready(studio) if studio.is_busy()||studio.is_dirty())
    }
    fn close(&mut self, host: &mut Host) -> bool {
        self.can_quit()
            || host.isolated
            || platform::ask(&tr(
                if matches!(&self.state,VideoState::Ready(studio) if studio.is_busy()) {
                    "Stop the current operation and close the editor?"
                } else {
                    "Close without exporting changes?"
                },
            ))
    }
}
struct ExportResult {
    path: PathBuf,
    sharing: Option<share::Share>,
}
impl View for ExportResult {
    fn layout(&self) -> Layout {
        Layout::window(Role::Result, tr("Export Complete"), 432., 185.)
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        let mut done = ctx.input(|i| i.key_pressed(Key::Escape));
        egui::CentralPanel::default()
            .show(ctx, |ui| -> Result<()> {
                style::heading(ui, "Export Complete");
                ui.add(
                    egui::Label::new(self.path.to_string_lossy())
                        .selectable(true)
                        .wrap(),
                );
                ui.add_space(12.);
                ui.horizontal(|ui| -> Result<()> {
                    if icon_button(ui, "doc.on.doc", "Copy", false).clicked() {
                        clipboard::copy_file(&self.path)?;
                        done = true;
                    }
                    if icon_button(ui, "folder", "Show in Finder", false).clicked() {
                        platform::reveal(&self.path)?;
                        done = true;
                    }
                    if icon_button(ui, "square.and.arrow.up", "Share", false).clicked() {
                        self.sharing = Some(share::file(&self.path, host.current_hwnd)?);
                    }
                    if icon_button(ui, "icloud.and.arrow.up", "Upload", false).clicked() {
                        done = host.upload_media(self.path.clone())?;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        done |= style::primary(ui, "Done").clicked();
                    });
                    Ok(())
                })
                .inner
            })
            .inner?;
        Ok(if done { Flow::Close } else { Flow::Keep })
    }
}
struct StartRecording {
    config: Config,
    region: Region,
    path: PathBuf,
    until: Instant,
}
enum RecordState {
    Countdown(Box<StartRecording>),
    Starting(Task<Recorder>),
    Live(Box<Recorder>),
    Saving(Task<PathBuf>),
    Closed,
}
struct Recording {
    border: Option<platform::border::Border>,
    camera: Option<camera::LiveBubble>,
    state: RecordState,
    region: Region,
    progress: Arc<AtomicU32>,
    hidden: bool,
    delivery: Destination,
    gif_export: Option<u32>,
}
fn hud_region(region: Region, work: Region, scale: f32) -> Region {
    let (w, h) = ((202. * scale) as u32, (50. * scale) as u32);
    let margin = (14. * scale) as i32;
    let x = region.center().0 - w as i32 / 2;
    let y = if region.bottom() + margin + h as i32 <= work.bottom() {
        region.bottom() + margin
    } else if region.y - margin - h as i32 >= work.y {
        region.y - margin - h as i32
    } else {
        work.bottom() - h as i32 - margin
    };
    Region::new(x, y, w, h).inside(work)
}
fn elapsed(time: Duration) -> String {
    let t = time.as_secs();
    if t >= 3600 {
        format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}
impl Recording {
    fn advance(&mut self, host: &mut Host) -> Result<Flow> {
        let state = std::mem::replace(&mut self.state, RecordState::Closed);
        self.state = match state {
            RecordState::Countdown(_) if host.stop_requested => return Ok(Flow::Close),
            RecordState::Countdown(job) if job.until <= Instant::now() => {
                let StartRecording {
                    config,
                    region: r,
                    path,
                    ..
                } = *job;
                RecordState::Starting(Task::start(move || {
                    Recorder::start(config, path, r.x, r.y, r.w, r.h)
                }))
            }
            RecordState::Starting(task) => match task.poll() {
                Some(result) => {
                    let recorder = result?;
                    let warnings = recorder.warnings();
                    if !warnings.is_empty() {
                        host.notice(warnings.join("\n"), true);
                    }
                    if !host.stop_requested
                        && !host.isolated
                        && let Some(live) = recorder.live_camera()
                    {
                        let scale = desktop::monitor(self.region.center()).scale;
                        self.camera = Some(camera::LiveBubble::new(live, scale));
                    }
                    RecordState::Live(Box::new(recorder))
                }
                None => RecordState::Starting(task),
            },
            RecordState::Live(rec) if host.stop_requested || rec.is_finished() => {
                self.camera = None;
                self.border = None;
                let progress = self.progress.clone();
                RecordState::Saving(Task::start(move || {
                    rec.stop_with_progress(|fraction| {
                        progress.store((fraction * 1000.) as u32, Ordering::Relaxed);
                    })
                }))
            }
            RecordState::Saving(task) => match task.poll() {
                Some(result) => {
                    host.deliver_recording(result?, self.delivery, self.gif_export)?;
                    return Ok(Flow::Close);
                }
                None => RecordState::Saving(task),
            },
            RecordState::Closed => return Ok(Flow::Close),
            other => other,
        };
        Ok(Flow::Keep)
    }
}
impl View for Recording {
    fn layout(&self) -> Layout {
        let m = desktop::monitor(self.region.center());
        let bounds = if self.hidden {
            Region::new(-24000, -24000, 16, 16)
        } else {
            hud_region(self.region, m.work, m.scale)
        };
        Layout::float(Role::Recording, tr("Recording"), bounds, false).excluded()
    }
    fn close(&mut self, host: &mut Host) -> bool {
        host.stop_requested = true;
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
        if !self.hidden {
            egui::CentralPanel::default()
                .frame(style::surface().inner_margin(8))
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    ui.horizontal_centered(|ui| {
                        let (rect, drag) =
                            ui.allocate_exact_size(vec2(16., 28.), egui::Sense::drag());
                        if drag.drag_started() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        let paused = matches!(&self.state,RecordState::Live(r) if r.is_paused());
                        ui.painter().circle_filled(
                            rect.center(),
                            5.,
                            if paused { style::SOFT } else { style::RECORD },
                        );
                        match &self.state {
                            RecordState::Live(rec) => {
                                ui.label(
                                    RichText::new(elapsed(rec.elapsed())).monospace().size(17.),
                                );
                                if paused {
                                    if icon_button(ui, "play.fill", "Resume", false).clicked() {
                                        rec.resume();
                                    }
                                } else if icon_button(ui, "pause.fill", "Pause", false).clicked() {
                                    rec.pause();
                                }
                            }
                            RecordState::Starting(_) => {
                                ui.spinner();
                                ui.label(tr("Starting..."));
                            }
                            RecordState::Countdown(s) => {
                                let left = s.until.saturating_duration_since(Instant::now());
                                ui.label(
                                    RichText::new(format!("{}", left.as_secs_f32().ceil() as u32))
                                        .monospace()
                                        .size(18.),
                                );
                            }
                            RecordState::Saving(_) => {
                                let p = self.progress.load(Ordering::Relaxed);
                                if p > 0 {
                                    ui.add(
                                        egui::ProgressBar::new(p as f32 / 1000.)
                                            .show_percentage()
                                            .desired_width(140.),
                                    );
                                } else {
                                    ui.spinner();
                                    ui.label(tr("Saving..."));
                                }
                                return;
                            }
                            RecordState::Closed => return,
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, "stop.fill", "Stop Recording", false).clicked() {
                                host.stop_requested = true;
                            }
                        });
                    });
                });
        }
        ctx.request_repaint_after(Duration::from_millis(if self.camera.is_some() {
            30
        } else {
            80
        }));
        Ok(Flow::Keep)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hud_stays_on_screen_and_out_of_the_selected_area() {
        let work = Region::new(-1600, 0, 1600, 900);
        for y in [0, 250, 600] {
            let r = Region::new(-1400, y, 640, 250);
            let hud = hud_region(r, work, 1.5);
            assert_eq!(hud.clip(work), Some(hud));
            assert!(hud.clip(r).is_none());
        }
        assert_eq!(elapsed(Duration::from_secs(3842)), "01:04:02");
        assert_eq!(elapsed(Duration::from_secs(49)), "00:49");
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
