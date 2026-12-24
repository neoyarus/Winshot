//! All network work runs off the UI thread. No capture or OCR result leaves
//! this machine without an explicit action in the overlay, editor or history.
use crate::{
    host::{Flow, Host, Layout, Role, VERSION, View},
    platform::{self, clipboard},
    style,
};
use anyhow::{Context, Result, ensure};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{self, RichText};
use image::RgbaImage;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use winshot_resources::tr;
use winshot_storage::{Export, encode_image, format_filename};
use winshot_update::{self as updates, Channel, CheckOrigin, Release, Updater};
use winshot_upload::{CancelToken, Upload, UploadSettings, Uploaded};

/// A result belongs to the document that started it. Closing that document
/// drops the receiver, so a late completion cannot mutate a different one.
pub struct Task<T>(Receiver<Result<T>>);
impl<T: Send + 'static> Task<T> {
    pub fn start(f: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (tx, rx) = bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Self(rx)
    }
    pub fn poll(&self) -> Option<Result<T>> {
        match self.0.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                "A worker stopped before completing its operation."
            ))),
        }
    }
}

enum Complete {
    Uploaded(Uploaded),
    SignedIn,
    Tested,
    Ready(updates::PreparedUpdate),
    Cancelled,
}
enum Cancel {
    Upload(CancelToken),
    Update(updates::Cancel),
}
impl Cancel {
    fn cancel(&self) {
        match self {
            Self::Upload(t) => t.cancel(),
            Self::Update(t) => t.cancel(),
        }
    }
}
struct Progress {
    title: String,
    done: Task<Complete>,
    fraction: Arc<AtomicU32>,
    cancel: Cancel,
    cancelling: bool,
}
impl Progress {
    fn start(
        title: &str,
        cancel: Cancel,
        work: impl FnOnce(&mut dyn FnMut(f64)) -> Result<Complete> + Send + 'static,
    ) -> Self {
        let fraction = Arc::new(AtomicU32::new(0));
        let shared = fraction.clone();
        let done = Task::start(move || {
            work(&mut |f| {
                shared.store((f.clamp(0., 1.) * 1000.) as u32, Ordering::Relaxed);
            })
        });
        Self {
            title: tr(title),
            done,
            fraction,
            cancel,
            cancelling: false,
        }
    }
    fn stop(&mut self) {
        self.cancel.cancel();
        self.cancelling = true;
    }
}
impl View for Progress {
    fn layout(&self) -> Layout {
        Layout::window(
            Role::Progress,
            format!("Winshot · {}", self.title),
            420.,
            132.,
        )
    }
    fn close(&mut self, _: &mut Host) -> bool {
        self.stop();
        false
    }
    fn show(&mut self, ctx: &egui::Context, app: &mut Host) -> Result<Flow> {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || app.is_quitting() {
            self.stop();
        }
        if let Some(result) = self.done.poll() {
            match result {
                Ok(Complete::Uploaded(upload)) => {
                    if let Some(url) = &upload.delete_link {
                        let mut list: Vec<serde_json::Value> =
                            app.prefs.get("imgbbUploads").unwrap_or_default();
                        list.push(serde_json::json!({"link":upload.link,"deleteURL":url}));
                        app.prefs.set("imgbbUploads", list);
                    }
                    let copied = clipboard::copy_text(&upload.link).is_ok();
                    app.open(UploadResult {
                        link: upload.link,
                        copied,
                    });
                }
                Ok(Complete::SignedIn) => app.notice(tr("Signed in to Google Drive"), false),
                Ok(Complete::Tested) => app.notice(tr("Connection successful"), false),
                Ok(Complete::Ready(update)) => {
                    app.pending_update = Some(update);
                    app.later(|host| {
                        host.quit();
                        Ok(())
                    });
                }
                Ok(Complete::Cancelled) => {}
                Err(e) if !self.cancelling => app.show_error(e),
                Err(_) => {}
            }
            return Ok(Flow::Close);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(16).fill(style::PANEL))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.strong(&self.title);
                });
                let frac = self.fraction.load(Ordering::Relaxed) as f32 / 1000.;
                ui.add(
                    egui::ProgressBar::new(frac)
                        .animate(true)
                        .desired_height(6.),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(!self.cancelling, egui::Button::new(tr("Cancel")))
                        .clicked()
                    {
                        self.stop();
                    }
                    if frac > 0. {
                        ui.monospace(format!("{:.0}%", frac * 100.));
                    }
                });
            });
        ctx.request_repaint_after(Duration::from_millis(70));
        Ok(Flow::Keep)
    }
}
impl Drop for Progress {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct UploadResult {
    link: String,
    copied: bool,
}
impl View for UploadResult {
    fn layout(&self) -> Layout {
        Layout::window(Role::Result, tr("Upload"), 490., 156.)
    }
    fn show(&mut self, ctx: &egui::Context, _: &mut Host) -> Result<Flow> {
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::CentralPanel::default()
            .frame(style::surface().inner_margin(16))
            .show(ctx, |ui| -> Result<()> {
                ui.strong(tr(if self.copied {
                    "Link copied to clipboard"
                } else {
                    "Upload complete"
                }));
                ui.add(
                    egui::TextEdit::singleline(&mut self.link.as_str())
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| -> Result<()> {
                    if ui.button(tr("Open")).clicked() {
                        platform::open_web(&self.link)?;
                    }
                    if ui.button(tr("Copy")).clicked() {
                        clipboard::copy_text(&self.link)?;
                        self.copied = true;
                    }
                    if style::primary(ui, "Done").clicked() {
                        close = true;
                    }
                    Ok(())
                })
                .inner
            })
            .inner?;
        Ok(if close { Flow::Close } else { Flow::Keep })
    }
}

impl Host {
    pub fn upload_settings(&self) -> UploadSettings {
        let json = self.prefs.json();
        serde_json::from_value(json).unwrap_or_else(|_| UploadSettings {
            provider: self.prefs.string("uploadProvider", "imgbb").into(),
            ..Default::default()
        })
    }
    fn upload(&mut self, make: impl FnOnce() -> Result<Upload> + Send + 'static) -> Result<bool> {
        ensure!(!self.isolated, "Uploads are disabled in isolated mode");
        let uploader = self.uploader.clone();
        let settings = self.upload_settings();
        ensure!(
            self.prefs.text("uploadProvider", "imgbb") == settings.provider.id(),
            "Select a valid upload destination in Settings."
        );
        uploader.check_ready(&settings)?;
        if self.prefs.flag("uploadConfirmEnabled", false) {
            let provider = match settings.provider {
                winshot_upload::Provider::Imgbb => "ImgBB",
                winshot_upload::Provider::GoogleDrive => "Google Drive",
                winshot_upload::Provider::S3 => "S3",
            };
            if !platform::ask(&format!("{} ({provider})", tr("Upload this file?"))) {
                return Ok(false);
            }
        }
        let cancel = CancelToken::new();
        self.open(Progress::start(
            "Uploading...",
            Cancel::Upload(cancel.clone()),
            move |progress| {
                let file = make()?;
                match uploader.upload(&settings, file, &cancel, progress) {
                    Ok(info) => Ok(Complete::Uploaded(info)),
                    Err(winshot_upload::Error::Cancelled) => Ok(Complete::Cancelled),
                    Err(e) => Err(e.into()),
                }
            },
        ));
        Ok(true)
    }
    pub fn try_upload_image(&mut self, image: &RgbaImage) -> Result<bool> {
        let image = image.clone();
        let name = format!(
            "{}.png",
            format_filename(
                self.prefs
                    .text("filenameTemplate", winshot_storage::DEFAULT_TEMPLATE)
            )
        );
        self.upload(move || {
            Ok(Upload::bytes(
                encode_image(&image, &Export::default())?,
                name,
                "image/png",
            ))
        })
    }
    pub fn upload_media(&mut self, path: PathBuf) -> Result<bool> {
        ensure!(
            self.upload_settings().provider.supports_video()
                || path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gif")),
            "Choose Google Drive or S3 in Settings to upload a video."
        );
        self.upload(move || Ok(Upload::file(path)))
    }
    pub fn drive_sign_in(&mut self) {
        let uploader = self.uploader.clone();
        let cancel = CancelToken::new();
        self.open(Progress::start(
            "Sign in with Google",
            Cancel::Upload(cancel.clone()),
            move |_| {
                uploader.sign_in_to_drive(&cancel, |url| {
                    platform::open_web(url).map_err(std::io::Error::other)
                })?;
                Ok(Complete::SignedIn)
            },
        ));
    }
    pub fn test_s3(&mut self) {
        if !platform::ask(&tr("Upload a small test file to this bucket?")) {
            return;
        }
        let uploader = self.uploader.clone();
        let settings = self.upload_settings();
        let cancel = CancelToken::new();
        self.open(Progress::start(
            "Test Connection",
            Cancel::Upload(cancel.clone()),
            move |_| {
                uploader.test_s3(&settings, &cancel)?;
                Ok(Complete::Tested)
            },
        ));
    }
    fn update_config(&self) -> Result<updates::Config> {
        Ok(updates::Config {
            current_version: VERSION.into(),
            install_dir: std::env::current_exe()?
                .parent()
                .context("Missing application directory")?
                .to_owned(),
            work_dir: self.paths.data.join("RustUpdates"),
        })
    }
    pub fn update_cleanup(&mut self) {
        let config = self.update_config();
        self.job(
            move || {
                let client = Updater::new(config?)?;
                let result = client.take_last_result();
                client.clean_up();
                Ok(result)
            },
            |app, result| {
                if let Some(r) = result
                    && !r.succeeded
                {
                    app.notice(r.message, true);
                }
                Ok(())
            },
        );
    }
    pub fn check_updates(&mut self, manual: bool) {
        if self.has(Role::Update) || self.update_busy {
            return;
        }
        self.update_busy = true;
        let config = self.update_config();
        let channel = if self.prefs.flag("betaUpdatesEnabled", false) {
            Channel::Beta
        } else {
            Channel::Stable
        };
        let origin = if manual {
            CheckOrigin::Manual
        } else {
            CheckOrigin::Scheduled
        };
        let skipped = self.prefs.text("rustSkippedVersion", "").parse().ok();
        self.job(
            move || {
                Ok((|| -> Result<Option<Release>> {
                    Ok(Updater::new(config?)?.check(channel, origin, skipped.as_ref())?)
                })())
            },
            move |app, result| {
                app.update_busy = false;
                match result {
                    Ok(Some(release)) => app.open(UpdatePrompt { release }),
                    Ok(None) if manual => app.notice(tr("You're up to date!"), false),
                    Err(e) if manual => app.show_error(e),
                    _ => {}
                }
                Ok(())
            },
        );
    }
}

struct UpdatePrompt {
    release: Release,
}
impl View for UpdatePrompt {
    fn layout(&self) -> Layout {
        Layout::window(Role::Update, tr("Software Update"), 550., 430.)
    }
    fn show(&mut self, ctx: &egui::Context, app: &mut Host) -> Result<Flow> {
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::CentralPanel::default()
            .frame(style::surface().inner_margin(18))
            .show(ctx, |ui| -> Result<()> {
                ui.heading(format!("Winshot {}", self.release.version()));
                ui.weak(format!("{}  {VERSION}", tr("Current version")));
                ui.separator();
                let height = (ui.available_height() - 52.).max(50.);
                ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for line in self.release.notes().lines() {
                            let line = line.trim();
                            if line.starts_with('#') {
                                ui.strong(line.trim_start_matches('#').trim());
                            } else {
                                ui.label(
                                    RichText::new(line.trim_start_matches("- ").replace("**", ""))
                                        .size(14.),
                                );
                            }
                        }
                    });
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| -> Result<()> {
                    if ui.button(tr("Skip This Version")).clicked() {
                        app.prefs
                            .set("rustSkippedVersion", self.release.version().to_string());
                        close = true;
                    }
                    if ui.button(tr("Later")).clicked() {
                        close = true;
                    }
                    if self.release.is_installable() && app.installed() {
                        if style::primary(ui, "Install Update").clicked() {
                            let config = app.update_config()?;
                            let release = self.release.clone();
                            let cancel = updates::Cancel::new();
                            app.open(Progress::start(
                                "Downloading update...",
                                Cancel::Update(cancel.clone()),
                                move |progress| {
                                    Ok(Complete::Ready(Updater::new(config)?.prepare(
                                        &release,
                                        &cancel,
                                        &mut |p| progress(p.fraction()),
                                    )?))
                                },
                            ));
                            close = true;
                        }
                    } else if style::primary(ui, "Download").clicked() {
                        platform::open_web(&self.release.page_url())?;
                        close = true;
                    }
                    Ok(())
                })
                .inner
            })
            .inner?;
        Ok(if close { Flow::Close } else { Flow::Keep })
    }
}
