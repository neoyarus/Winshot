//! All network work runs off the UI thread. No capture or OCR result leaves
//! this machine without an explicit action in the overlay, editor or history.
mod notes;
mod update_prompt;
mod upload_toast;

use crate::{
    host::{Flow, Host, Layout, Role, VERSION, View},
    platform::{self, clipboard},
    preferences::Prefs,
    style,
};
use anyhow::{Context, Result, ensure};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use image::RgbaImage;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use update_prompt::UpdatePrompt;
use winshot_resources::tr;
use winshot_storage::{Export, encode_image, format_filename};
use winshot_update::{self as updates, Channel, CheckOrigin, Release, Updater};
use winshot_upload::{CancelToken, Provider, Upload, UploadSettings, Uploader};

/// The updater returns a delay of at least one minute. Compute the deadline
/// once. Asking for another delay on every tick would defer checks forever.
#[derive(Default)]
pub(crate) struct Schedule {
    next: Option<SystemTime>,
    interactive: bool,
}

impl Schedule {
    fn due(&mut self, prefs: &Prefs, now: SystemTime) -> bool {
        if !prefs.flag("SUEnableAutomaticChecks", true) {
            self.next = None;
            return false;
        }
        let deadline = self.next.get_or_insert_with(|| {
            let last = prefs
                .get("rustUpdateCheckTime")
                .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s)));
            now + updates::until_next_check(last, now)
        });
        now >= *deadline
    }

    fn completed(&mut self, prefs: &mut Prefs, now: SystemTime) -> bool {
        prefs.set(
            "rustUpdateCheckTime",
            now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        );
        self.next = None;
        std::mem::take(&mut self.interactive)
    }
}

/// A result belongs to the document that started it. Closing that document
/// drops the receiver, so a late completion cannot mutate a different one.
pub struct Task<T>(Receiver<Result<T>>);
impl<T: Send + 'static> Task<T> {
    pub fn start(f: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let (tx, rx) = bounded(1);
        std::thread::spawn(move || {
            if let Err(crossbeam_channel::SendError(Err(error))) = tx.send(f()) {
                crate::diagnostics::error("Unobserved task failure", &error);
            }
        });
        Self(rx)
    }
    pub fn wait(self) -> Result<T> {
        self.0.recv().unwrap_or_else(|_| {
            Err(anyhow::anyhow!(
                "A worker stopped before completing its operation."
            ))
        })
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
    SignedIn,
    Tested,
    Ready(updates::PreparedUpdate),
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
    fn finish(&mut self, app: &mut Host) {
        if matches!(self.cancel, Cancel::Update(_)) {
            app.update_busy = false;
        }
    }
    fn show(&mut self, ctx: &egui::Context, app: &mut Host) -> Result<Flow> {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || app.is_quitting() {
            self.stop();
        }
        if let Some(result) = self.done.poll() {
            // A worker can finish between its last cancellation poll and the
            // UI receiving its result. Never hand off a cancelled install.
            if self.cancelling {
                return Ok(Flow::Close);
            }
            match result {
                Ok(Complete::SignedIn) => app.notice(tr("Signed in to Google Drive"), false),
                Ok(Complete::Tested) => app.notice(tr("Connection successful"), false),
                Ok(Complete::Ready(update)) => {
                    app.pending_update = Some(update);
                    app.later(|host| {
                        host.quit();
                        Ok(())
                    });
                }
                Err(e) => app.show_error(e),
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

fn read_upload_settings(prefs: &Prefs) -> UploadSettings {
    UploadSettings {
        provider: prefs.string("uploadProvider", "imgbb").into(),
        drive_folder_name: prefs.string("gdriveFolderName", ""),
        s3_endpoint: prefs.string("s3Endpoint", ""),
        s3_region: prefs.string("s3Region", "auto"),
        s3_bucket: prefs.string("s3Bucket", ""),
        s3_public_url_base: prefs.string("s3PublicURLBase", ""),
        s3_path_prefix: prefs.string("s3PathPrefix", ""),
        s3_public_read: prefs.flag("s3PublicRead", false),
    }
}

fn upload_question(provider: Provider) -> String {
    tr(match provider {
        Provider::Imgbb => "Upload to imgbb.com?",
        Provider::GoogleDrive => "Upload to Google Drive?",
        Provider::S3 => "Upload to S3?",
    })
}

fn check_studio_upload(uploader: &Uploader, settings: &UploadSettings) -> Result<(), String> {
    let unavailable = match settings.provider {
        Provider::Imgbb => return Err(tr("Video upload requires Google Drive or S3")),
        Provider::GoogleDrive => "Sign in to Google Drive in Settings",
        Provider::S3 => "Configure S3 in Settings",
    };
    uploader.check_ready(settings).map_err(|_| tr(unavailable))
}

impl Host {
    pub(crate) fn schedule_updates(&mut self) {
        if !self.update_busy
            && self.update_schedule.due(&self.prefs, SystemTime::now())
            && !self.capture_busy()
        {
            self.check_updates(false);
        }
    }
    pub fn upload_settings(&self) -> UploadSettings {
        read_upload_settings(&self.prefs)
    }
    fn upload(
        &mut self,
        make: impl FnOnce() -> Result<Upload> + Send + 'static,
        lease: impl Send + 'static,
        confirm: bool,
    ) -> Result<bool> {
        ensure!(!self.isolated, "Uploads are disabled in isolated mode");
        ensure!(!self.is_quitting(), "Winshot is closing");
        let settings = self.upload_settings();
        ensure!(
            self.prefs.text("uploadProvider", "imgbb") == settings.provider.id(),
            "Select a valid upload destination in Settings."
        );
        self.uploader.check_ready(&settings)?;
        if confirm
            && self.prefs.flag("uploadConfirmEnabled", false)
            && !platform::confirm_upload(self.current_hwnd, &upload_question(settings.provider))
        {
            return Ok(false);
        }
        self.start_upload(settings, make, lease);
        Ok(true)
    }

    fn start_upload(
        &mut self,
        settings: UploadSettings,
        make: impl FnOnce() -> Result<Upload> + Send + 'static,
        lease: impl Send + 'static,
    ) {
        let uploader = self.uploader.clone();
        upload_toast::start(self, move |cancel, progress| {
            // Studio may have rendered the file just for this upload.
            // Retain it through retries and remove it on every exit path.
            let _lease = lease;
            let file = make()?;
            Ok(uploader.upload(&settings, file, cancel, progress)?)
        });
    }
    pub fn try_upload_image(&mut self, image: &RgbaImage, confirm: bool) -> Result<bool> {
        let image = image.clone();
        let name = format!(
            "{}.png",
            format_filename(
                self.prefs
                    .text("filenameTemplate", winshot_storage::DEFAULT_TEMPLATE)
            )
        );
        self.upload(
            move || {
                Ok(Upload::bytes(
                    encode_image(&image, &Export::default())?,
                    name,
                    "image/png",
                ))
            },
            (),
            confirm,
        )
    }
    pub fn check_studio_upload(&self, settings: &UploadSettings) -> Result<(), String> {
        check_studio_upload(&self.uploader, settings)
    }

    pub fn upload_studio_file(
        &mut self,
        settings: UploadSettings,
        file: winshot_studio::StudioFile,
    ) -> Result<()> {
        ensure!(!self.isolated, "Uploads are disabled in isolated mode");
        ensure!(!self.is_quitting(), "Winshot is closing");
        self.check_studio_upload(&settings)
            .map_err(anyhow::Error::msg)?;
        let path = file.path().to_owned();
        self.start_upload(settings, move || Ok(Upload::file(path)), file);
        Ok(())
    }
    pub fn drive_sign_in(&mut self) {
        if self.isolated || self.is_quitting() {
            return;
        }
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
        if self.isolated || self.is_quitting() {
            return;
        }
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
        if self.isolated
            || self.is_quitting()
            || self.has(Role::Update)
            || self.pending_update.is_some()
        {
            return;
        }
        if self.update_busy {
            self.update_schedule.interactive |= manual;
            return;
        }
        self.update_schedule.interactive = manual;
        self.update_busy = true;
        let config = self.update_config();
        let channel = if self.prefs.flag("betaUpdatesEnabled", false) {
            Channel::Beta
        } else {
            Channel::Stable
        };
        self.job(
            move || {
                Ok((|| -> Result<Option<Release>> {
                    // Decide whether to show a skipped version on completion.
                    // A manual request may join this scheduled check in flight.
                    Ok(Updater::new(config?)?.check(channel, CheckOrigin::Manual, None)?)
                })()
                .inspect_err(|error| crate::diagnostics::error("Update check failed", error)))
            },
            move |app, result| {
                app.update_busy = false;
                if app.is_quitting() {
                    return Ok(());
                }
                let manual = app
                    .update_schedule
                    .completed(&mut app.prefs, SystemTime::now());
                if !manual && !app.prefs.flag("SUEnableAutomaticChecks", true) {
                    return Ok(());
                }
                let skipped = app
                    .prefs
                    .text("rustSkippedVersion", "")
                    .parse::<updates::Version>()
                    .ok();
                match result {
                    Ok(Some(release)) if !manual && skipped.as_ref() == Some(release.version()) => {
                    }
                    Ok(Some(release)) => app.open(UpdatePrompt::new(release, app.installed())),
                    Ok(None) if manual => app.notice(
                        format!(
                            "{}\n{}",
                            tr("You’re up to date!"),
                            winshot_resources::tr_format(
                                "macshot %@ is currently the newest version available.",
                                &[VERSION.into()]
                            )
                        ),
                        false,
                    ),
                    Err(e) if manual => app.show_error(e),
                    _ => {}
                }
                Ok(())
            },
        );
    }
}

impl Host {
    fn install_update(&mut self, release: Release) -> Result<()> {
        ensure!(
            !self.isolated && self.installed() && release.is_installable(),
            "This update cannot be installed here."
        );
        if self.update_busy || self.is_quitting() || self.pending_update.is_some() {
            return Ok(());
        }
        let config = self.update_config()?;
        let cancel = updates::Cancel::new();
        self.update_busy = true;
        self.open(Progress::start(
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_check_becomes_due_once_after_startup_and_then_daily() {
        let mut prefs = Prefs::default();
        let mut timer = Schedule::default();
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let after = |secs| now + Duration::from_secs(secs);
        assert!(!timer.due(&prefs, now));
        assert!(!timer.due(&prefs, after(59)));
        assert!(timer.due(&prefs, after(60)));
        assert!(!timer.completed(&mut prefs, after(63)));
        assert!(!timer.due(&prefs, after(64)));
        assert!(!timer.due(&prefs, after(86_462)));
        assert!(timer.due(&prefs, after(86_463)));
        timer.interactive = true;
        assert!(timer.completed(&mut prefs, after(86_464)));
        assert!(!timer.interactive);
        assert_eq!(prefs.get::<u64>("rustUpdateCheckTime"), Some(1_086_464));
        let mut resumed = Schedule::default();
        assert!(!resumed.due(&prefs, after(86_600)));
        assert!(resumed.due(&prefs, after(86_464 + 86_400)));
    }

    #[test]
    fn disabling_checks_clears_deadlines_and_clock_skew_recovers() {
        let mut prefs = Prefs::default();
        let mut timer = Schedule::default();
        prefs.set("rustUpdateCheckTime", u64::MAX);
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!timer.due(&prefs, now));
        prefs.set("SUEnableAutomaticChecks", false);
        assert!(!timer.due(&prefs, now + Duration::from_secs(120)));
        assert!(timer.next.is_none());
        prefs.set("SUEnableAutomaticChecks", true);
        prefs.set("rustUpdateCheckTime", 1_100_000);
        assert!(!timer.due(&prefs, now));
        assert!(timer.due(&prefs, now + Duration::from_secs(60)));
        prefs.set("rustUpdateCheckTime", 1);
        assert!(!Schedule::default().due(&prefs, now));
    }

    #[test]
    fn studio_upload_requires_a_ready_drive_or_s3_account() {
        use std::sync::Arc;
        use winshot_upload::{Credential, MemorySecretStore};

        let uploader = Uploader::new(Arc::new(MemorySecretStore::default()));
        let mut settings = UploadSettings::default();
        assert_eq!(
            check_studio_upload(&uploader, &settings),
            Err(tr("Video upload requires Google Drive or S3"))
        );
        settings.provider = Provider::GoogleDrive;
        assert_eq!(
            check_studio_upload(&uploader, &settings),
            Err(tr("Sign in to Google Drive in Settings"))
        );
        settings.provider = Provider::S3;
        assert_eq!(
            check_studio_upload(&uploader, &settings),
            Err(tr("Configure S3 in Settings"))
        );
        settings.s3_endpoint = "https://example.invalid".into();
        settings.s3_bucket = "demo".into();
        uploader
            .set_credential(Credential::S3AccessKeyId, "id")
            .unwrap();
        uploader
            .set_credential(Credential::S3SecretAccessKey, "secret")
            .unwrap();
        assert!(check_studio_upload(&uploader, &settings).is_ok());
    }

    #[test]
    fn upload_preferences_survive_an_independently_malformed_field() {
        let mut prefs = Prefs::default();
        prefs.set("uploadProvider", "s3");
        prefs.set("s3Endpoint", "https://example.invalid/");
        prefs.set("s3Bucket", "demo");
        prefs.set("s3Region", "auto");
        prefs.set("s3PublicRead", serde_json::Value::Null);
        let settings = read_upload_settings(&prefs);
        assert_eq!(settings.provider, Provider::S3);
        assert_eq!(settings.s3_bucket, "demo");
        assert_eq!(settings.s3_endpoint, "https://example.invalid/");
        assert!(!settings.s3_public_read);
        assert!(upload_question(Provider::GoogleDrive).contains("Google Drive"));
    }
}
