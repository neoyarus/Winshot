use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::apply::{InstallLock, created_at, current_process};
use crate::crypto::{LockedFile, TrustedKeys};
use crate::error::{IoContext, Result, UpdateError, invalid};
use crate::github::{Release, newest_release};
use crate::installed;
use crate::manifest::{Manifest, read_file_list};
use crate::stage::{Download, plan, stage_components};
use crate::transport::{HttpTransport, Transport};
use crate::version::{Channel, CheckOrigin, parse_version, should_offer};
use crate::{APPLIER_NAME, MANIFEST_NAME, Version};

const STAGE_PREFIX: &str = "update-";
const LAST_RESULT_NAME: &str = "last-update.json";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Stops a running [`Updater::prepare`] from another thread. Clones share the same state.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes effect at the next chunk of data; a stalled connection can hold it up for 20 seconds.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Relaxed) {
            Err(UpdateError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Bytes downloaded so far. Starts over if a component update gives way to the full installer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

impl Progress {
    pub fn fraction(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.done as f64 / self.total as f64
        }
    }
}

pub struct Config {
    /// The running version, e.g. "1.2.0-beta.1".
    pub current_version: String,
    /// The folder the running Winshot.exe is in.
    pub install_dir: PathBuf,
    /// A folder only updates use, such as %LOCALAPPDATA%\WinshotRust\Updates. "update-*" folders in it get deleted.
    pub work_dir: PathBuf,
}

/// Finds, verifies and stages updates. Every method blocks, so call them from a background thread.
pub struct Updater {
    current: Version,
    install: PathBuf,
    work: PathBuf,
    transport: Box<dyn Transport>,
    trusted: TrustedKeys,
}

impl Updater {
    pub fn new(config: Config) -> Result<Self> {
        Self::with_transport(
            config,
            Box::new(HttpTransport::new()?),
            TrustedKeys::embedded(),
        )
    }

    /// For tests and release tools. The app uses [`Updater::new`].
    pub fn with_transport(
        config: Config,
        transport: Box<dyn Transport>,
        trusted: TrustedKeys,
    ) -> Result<Self> {
        let Some(current) = parse_version(&config.current_version) else {
            return invalid(format!("Invalid version {:?}.", config.current_version));
        };
        for folder in [&config.install_dir, &config.work_dir] {
            if !folder.is_absolute() || folder.parent().is_none() {
                return invalid(format!("Not a usable folder: {}", folder.display()));
            }
        }
        // Collecting the components drops a trailing separator, which would escape the quote after it.
        let clean = |path: &Path| path.components().collect();
        Ok(Self {
            current,
            install: clean(&config.install_dir),
            work: clean(&config.work_dir),
            transport,
            trusted,
        })
    }

    /// The newest release on `channel` to offer, or None when up to date. `skipped` is the version the person chose
    /// to skip; only a scheduled check honors it.
    pub fn check(
        &self,
        channel: Channel,
        origin: CheckOrigin,
        skipped: Option<&Version>,
    ) -> Result<Option<Release>> {
        let newest = newest_release(&*self.transport, channel)?;
        Ok(newest.filter(|release| should_offer(&release.version, &self.current, skipped, origin)))
    }

    /// Downloads and verifies `release`: only the parts that differ from this install when possible, else the
    /// installer. Changes nothing in the install folder. Dropping the result deletes what was downloaded, and so does
    /// preparing again: keep one at a time.
    pub fn prepare(
        &self,
        release: &Release,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PreparedUpdate> {
        self.prepare_version(&release.version, cancel, progress)
    }

    /// [`Updater::prepare`] for a version that didn't come from [`Updater::check`].
    pub fn prepare_version(
        &self,
        version: &Version,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PreparedUpdate> {
        if *version <= self.current {
            return invalid(format!("{version} isn't newer than {}.", self.current));
        }
        let (signed, manifest) =
            installed::download(&*self.transport, version, cancel, &self.trusted)?;

        self.clean_up();
        std::fs::create_dir_all(&self.work).at("create", &self.work)?;
        let update = match self.prepare_components(&signed, &manifest, cancel, progress) {
            Ok(update) => update,
            Err(UpdateError::Cancelled) => return Err(UpdateError::Cancelled),
            Err(error) => self.prepare_installer(&manifest, error.to_string(), cancel, progress)?,
        };
        // A signed copy lets the helper verify the new installation offline.
        // A missing cache can be fetched later and must never block an update.
        let _ = installed::save_verified(&self.work, version, &signed);
        Ok(update)
    }

    fn prepare_components(
        &self,
        signed: &str,
        manifest: &Manifest,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PreparedUpdate> {
        // Fails in a folder this user can't write.
        drop(InstallLock::acquire(&self.install)?);
        let plan = plan(manifest, &self.install, cancel)?;
        if plan.download_size() >= manifest.installer.size {
            return invalid("The changed parts are as large as the installer.");
        }
        let stage = self.new_stage()?;
        let path = stage_components(
            &*self.transport,
            &plan,
            &self.install,
            stage.path(),
            cancel,
            progress,
        )?;
        let manifest_path = stage.path().join(MANIFEST_NAME);
        std::fs::write(&manifest_path, signed).at("write", &manifest_path)?;
        let expected = manifest
            .files
            .iter()
            .find(|file| file.path == APPLIER_NAME)
            .expect("validated");
        Ok(PreparedUpdate {
            version: manifest.version()?,
            kind: UpdateKind::Components,
            program: LockedFile::verify(&path, expected.size, &expected.sha256)?,
            install: self.install.clone(),
            log: PathBuf::new(),
            stage,
        })
    }

    fn prepare_installer(
        &self,
        manifest: &Manifest,
        fallback_reason: String,
        cancel: &Cancel,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<PreparedUpdate> {
        let stage = self.new_stage()?;
        let installer = &manifest.installer;
        let path = stage.path().join(&installer.name);
        let url = manifest.installer_url()?;
        Download {
            url: &url,
            size: installer.size,
            sha256: &installer.sha256,
        }
        .fetch(&*self.transport, &path, cancel, &mut |done| {
            progress(Progress {
                done,
                total: installer.size,
            })
        })?;
        Ok(PreparedUpdate {
            version: manifest.version()?,
            kind: UpdateKind::Installer { fallback_reason },
            program: LockedFile::verify(&path, installer.size, &installer.sha256)?,
            install: self.install.clone(),
            log: self.work.join("update-install.log"),
            stage,
        })
    }

    fn new_stage(&self) -> Result<TempDir> {
        tempfile::Builder::new()
            .prefix(STAGE_PREFIX)
            .tempdir_in(&self.work)
            .at("create a folder in", &self.work)
    }

    /// Deletes what earlier updates left in the work folder. Worth calling once, some time after startup.
    /// Not while a [`PreparedUpdate`] is alive.
    pub fn clean_up(&self) {
        for entry in std::fs::read_dir(&self.work)
            .into_iter()
            .flatten()
            .flatten()
        {
            let is_stage = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STAGE_PREFIX));
            if is_stage && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    /// How the last component update went, once: reading it forgets it. An installer update leaves no result, only
    /// update-install.log.
    pub fn take_last_result(&self) -> Option<LastResult> {
        let path = self.work.join(LAST_RESULT_NAME);
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        serde_json::from_str(&text).ok()
    }
}

/// What the applier leaves for the relaunched app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastResult {
    pub succeeded: bool,
    /// The error, or the installed version.
    pub message: String,
}

impl LastResult {
    pub(crate) fn save(&self, work: &Path) -> std::io::Result<()> {
        std::fs::write(work.join(LAST_RESULT_NAME), crate::manifest::to_json(self))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateKind {
    /// Only the changed parts, put in place by WinshotRust-Apply.exe.
    Components,
    /// The full installer, and why the changed parts alone weren't possible.
    Installer { fallback_reason: String },
}

/// A verified update, ready to start. Its program is locked against changes until then.
pub struct PreparedUpdate {
    version: Version,
    kind: UpdateKind,
    // Before `stage`, so that dropping closes the file before the folder is deleted.
    program: LockedFile,
    install: PathBuf,
    log: PathBuf,
    stage: TempDir,
}

impl PreparedUpdate {
    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn kind(&self) -> &UpdateKind {
        &self.kind
    }

    pub fn program(&self) -> &Path {
        &self.program.path
    }

    /// What [`PreparedUpdate::launch`] passes to the program.
    pub fn arguments(&self) -> Result<Vec<OsString>> {
        let with = |name: &str, path: &Path| {
            let mut text = OsString::from(name);
            text.push(path);
            text
        };
        Ok(match self.kind {
            UpdateKind::Components => vec![
                "--stage".into(),
                self.stage.path().into(),
                "--install".into(),
                self.install.clone().into(),
                "--wait-pid".into(),
                std::process::id().to_string().into(),
                "--wait-created".into(),
                created_at(current_process())?.to_string().into(),
                "--relaunch".into(),
            ],
            UpdateKind::Installer { .. } => {
                let mut arguments: Vec<OsString> = [
                    "/SILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CURRENTUSER",
                    "/RELAUNCH=1",
                ]
                .map(Into::into)
                .into();
                arguments.push(with("/LOG=", &self.log));
                // A copy the installer didn't make, such as a build folder, is left alone.
                if read_file_list(&self.install).is_ok() {
                    arguments.push(with("/DIR=", &self.install));
                }
                arguments
            }
        })
    }

    /// Starts the update, which waits for this process to exit, installs and relaunches Winshot. Exit right after:
    /// the wait gives up after two minutes. On an error nothing was started and the app can go on.
    pub fn launch(self) -> Result<()> {
        let arguments = self.arguments()?;
        Command::new(self.program())
            .args(arguments)
            .current_dir(self.stage.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .at("start", self.program())?;
        self.keep();
        Ok(())
    }

    /// Unlocks the update and leaves it in the work folder without starting it, for release tools.
    pub fn keep(self) {
        let _ = self.stage.keep();
    }
}

/// How long a daily automatic check should wait, at least a minute so that it never slows a launch.
pub fn until_next_check(last_check: Option<SystemTime>, now: SystemTime) -> Duration {
    last_check
        .and_then(|last| now.duration_since(last).ok())
        .map_or(Duration::ZERO, |elapsed| {
            CHECK_INTERVAL.saturating_sub(elapsed)
        })
        .max(Duration::from_secs(60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download_url;
    use crate::testing::{Fixture, files_in, github_release, v};
    use serde_json::json;

    fn prepare(fixture: &Fixture) -> Result<PreparedUpdate> {
        fixture
            .updater()
            .prepare_version(&v("2.0.0"), &Cancel::new(), &mut |_| {})
    }

    fn fallback_reason(update: &PreparedUpdate) -> &str {
        match update.kind() {
            UpdateKind::Installer { fallback_reason } => fallback_reason,
            kind => panic!("expected the installer, got {kind:?}"),
        }
    }

    #[test]
    fn check_offers_only_newer_unskipped_releases() {
        let fixture = Fixture::new();
        fixture.transport.releases_page(
            1,
            json!([github_release("rust-v2.0.0"), github_release("v3.0.0")]),
        );
        let updater = fixture.updater();
        let release = updater
            .check(Channel::Stable, CheckOrigin::Manual, Some(&v("2.0.0")))
            .unwrap()
            .unwrap();
        assert_eq!(
            (release.version(), release.notes()),
            (&v("2.0.0"), "### New\n- Notes")
        );
        assert!(
            updater
                .check(Channel::Stable, CheckOrigin::Scheduled, Some(&v("2.0.0")))
                .unwrap()
                .is_none()
        );
        fixture
            .transport
            .releases_page(1, json!([github_release("rust-v1.0.0")]));
        assert!(
            updater
                .check(Channel::Beta, CheckOrigin::Manual, None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_component_update_downloads_only_changed_parts() {
        let fixture = Fixture::new();
        let before = files_in(&fixture.install);
        let mut progress = Vec::new();
        let update = fixture
            .updater()
            .prepare_version(&v("2.0.0"), &Cancel::new(), &mut |step| {
                progress.push(step.fraction())
            })
            .unwrap();
        assert_eq!(*update.kind(), UpdateKind::Components);
        assert_eq!(files_in(&fixture.install), before);
        assert_eq!(progress.last(), Some(&1.0));
        assert!(progress.is_sorted());
        let downloaded = fixture.transport.requested();
        assert!(
            downloaded
                .iter()
                .any(|url| url.ends_with("rust-app-2.0.0.pkg"))
        );
        assert!(
            !downloaded
                .iter()
                .any(|url| url.contains("libraries") || url.contains("Setup")),
            "{downloaded:?}"
        );

        let stage = update.program().parent().unwrap().to_owned();
        let staged: Vec<_> = files_in(&stage).into_iter().map(|(path, _)| path).collect();
        assert_eq!(
            staged,
            [
                "WinshotRust-Apply.exe",
                "files/Resources/new.txt",
                "files/Winshot.exe",
                "winshot-rust-update.json"
            ]
        );
        let arguments = update.arguments().unwrap();
        assert_eq!(arguments[1], stage);
        assert_eq!(arguments[3], fixture.install);
        drop(update);
        assert!(!stage.exists());
    }

    #[test]
    fn the_installer_replaces_a_component_update_that_cant_work() {
        type Damage = fn(&Fixture);
        let cases: [(&str, Damage); 3] = [
            ("read", |f| {
                std::fs::remove_file(f.install.join(crate::FILE_LIST_NAME)).unwrap()
            }),
            ("failed verification", |f| {
                f.transport
                    .change(&f.manifest.components[0].url, |package| package[0] ^= 1)
            }),
            ("link", |f| {
                let elsewhere = f.root.path().join("elsewhere");
                std::fs::create_dir(&elsewhere).unwrap();
                std::fs::remove_dir_all(f.install.join("lib")).unwrap();
                crate::testing::junction(&f.install.join("lib"), &elsewhere);
            }),
        ];
        for (reason, damage) in cases {
            let fixture = Fixture::new();
            damage(&fixture);
            let update = prepare(&fixture).unwrap();
            assert!(
                fallback_reason(&update).contains(reason),
                "{}",
                fallback_reason(&update)
            );
            assert_eq!(std::fs::read(update.program()).unwrap(), fixture.installer);
            assert!(update.program().ends_with("WinshotRust-Setup-2.0.0.exe"));

            let arguments: Vec<_> = update
                .arguments()
                .unwrap()
                .into_iter()
                .map(|argument| argument.into_string().unwrap())
                .collect();
            assert_eq!(
                arguments[..5],
                [
                    "/SILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    "/CURRENTUSER",
                    "/RELAUNCH=1"
                ]
            );
            assert_eq!(
                arguments[5],
                format!("/LOG={}", fixture.work.join("update-install.log").display())
            );
            let listed = fixture.install.join(crate::FILE_LIST_NAME).exists();
            assert_eq!(
                arguments.get(6),
                listed
                    .then(|| format!("/DIR={}", fixture.install.display()))
                    .as_ref()
            );
        }
    }

    #[test]
    fn a_large_component_update_uses_the_installer() {
        let fixture = Fixture::with(b"tiny".to_vec());
        assert!(fallback_reason(&prepare(&fixture).unwrap()).contains("as large as the installer"));
    }

    #[test]
    fn nothing_is_prepared_when_verification_fails() {
        let manifest_url = download_url(&v("2.0.0"), MANIFEST_NAME);
        let damages: [fn(&Fixture, &str); 4] = [
            // Another version's genuine manifest.
            |f, url| {
                f.transport
                    .change(url, |json| *json = f.sign_as("3.0.0").into_bytes())
            },
            |f, url| {
                f.transport.change(url, |json| {
                    *json = String::from_utf8(json.clone())
                        .unwrap()
                        .replace("2.0.0", "2.0.1")
                        .into()
                })
            },
            |f, url| f.transport.remove(url),
            // No component update either, so the damaged installer is what gets checked.
            |f, _| {
                std::fs::remove_file(f.install.join(crate::FILE_LIST_NAME)).unwrap();
                f.transport
                    .change(&f.manifest.installer_url().unwrap(), |installer| {
                        installer[100] ^= 1
                    });
            },
        ];
        for damage in damages {
            let fixture = Fixture::new();
            let before = files_in(&fixture.install).len();
            damage(&fixture, &manifest_url);
            assert!(prepare(&fixture).is_err());
            assert!(files_in(&fixture.work).is_empty());
            assert!(files_in(&fixture.install).len() >= before - 1);
        }
    }

    #[test]
    fn downgrades_and_cancelled_updates_stop() {
        let fixture = Fixture::new();
        for version in ["1.0.0", "0.9.0", "1.0.0-beta.1"] {
            assert!(
                fixture
                    .updater()
                    .prepare_version(&v(version), &Cancel::new(), &mut |_| {})
                    .is_err()
            );
        }
        assert!(fixture.transport.requested().is_empty());

        let cancel = Cancel::new();
        let result = fixture
            .updater()
            .prepare_version(&v("2.0.0"), &cancel, &mut |_| cancel.cancel());
        assert!(matches!(result, Err(UpdateError::Cancelled)));
        assert!(
            !fixture
                .transport
                .requested()
                .iter()
                .any(|url| url.contains("Setup"))
        );
        assert!(files_in(&fixture.work).is_empty());
    }

    #[test]
    fn a_locked_program_cant_be_changed_but_runs() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("whoami.exe");
        std::fs::copy(r"C:\Windows\System32\whoami.exe", &path).unwrap();
        let (size, sha256) = crate::hash_file(&path).unwrap();
        assert!(LockedFile::verify(&path, size, &"0".repeat(64)).is_err());
        let locked = LockedFile::verify(&path, size, &sha256).unwrap();
        assert!(std::fs::write(&path, "x").is_err());
        assert!(std::fs::remove_file(&path).is_err());
        assert!(std::fs::rename(&path, temp.path().join("other.exe")).is_err());
        assert!(
            Command::new(&locked.path)
                .output()
                .unwrap()
                .status
                .success()
        );
    }

    #[test]
    fn launching_starts_the_program_and_leaves_its_files() {
        // whoami stands in for the installer: it refuses Setup's arguments and exits.
        let fixture = Fixture::with(std::fs::read(r"C:\Windows\System32\whoami.exe").unwrap());
        std::fs::remove_file(fixture.install.join(crate::FILE_LIST_NAME)).unwrap();
        let update = prepare(&fixture).unwrap();
        let program = update.program().to_owned();
        update.launch().unwrap();
        assert!(program.exists());

        // A failed launch removes the staged program. The verified envelope
        // is independent of staging and remains available for a later install.
        let fixture = Fixture::new();
        std::fs::remove_file(fixture.install.join(crate::FILE_LIST_NAME)).unwrap();
        assert!(prepare(&fixture).unwrap().launch().is_err());
        let signed = crate::sign(&fixture.manifest, &crate::testing::signing_key(1)).unwrap();
        assert_eq!(
            files_in(&fixture.work),
            [(
                "manifest-cache/rust-v2.0.0.json".into(),
                signed.into_bytes()
            )]
        );
    }

    #[test]
    fn unusable_settings_are_rejected() {
        let fixture = Fixture::new();
        for (version, install) in [("1.0", r"C:\x"), ("1.0.0", "relative"), ("1.0.0", r"C:\")] {
            let config = Config {
                current_version: version.into(),
                install_dir: install.into(),
                work_dir: r"C:\w".into(),
            };
            let result = Updater::with_transport(
                config,
                Box::new(fixture.transport.clone()),
                crate::testing::trusted(),
            );
            assert!(result.is_err(), "{version} {install}");
        }
    }

    #[test]
    fn everything_can_move_between_threads() {
        fn movable<T: Send>() {}
        movable::<Updater>();
        movable::<Release>();
        movable::<Cancel>();
        movable::<PreparedUpdate>();
        movable::<UpdateError>();
    }

    #[test]
    fn checks_run_daily() {
        let now = SystemTime::now();
        let hours = |count: u64| Duration::from_secs(count * 3600);
        let minute = Duration::from_secs(60);
        assert_eq!(until_next_check(None, now), minute);
        assert_eq!(until_next_check(Some(now - hours(1)), now), hours(23));
        assert_eq!(until_next_check(Some(now - hours(48)), now), minute);
        assert_eq!(until_next_check(Some(now + hours(48)), now), minute);
    }
}
