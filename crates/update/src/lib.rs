//! Updates for the Rust edition of Winshot: check GitHub, verify, stage, install, relaunch.
//!
//! ```no_run
//! use winshot_update::*;
//!
//! # fn main() -> Result<()> {
//! // On a background thread: every call here blocks.
//! let updater = Updater::new(Config {
//!     current_version: "1.0.0".into(),
//!     install_dir: r"C:\Users\me\AppData\Local\Programs\Winshot Rust".into(),
//!     work_dir: r"C:\Users\me\AppData\Local\WinshotRust\Updates".into(),
//! })?;
//! if let Some(release) = updater.check(Channel::Stable, CheckOrigin::Manual, None)? {
//!     // Show release.version() and release.notes(), let the person decide, then:
//!     let cancel = Cancel::new();
//!     let update = updater.prepare(&release, &cancel, &mut |progress| {
//!         println!("{:.0}%", progress.fraction() * 100.0);
//!     })?;
//!     // Last thing before the process exits:
//!     update.launch()?;
//! }
//! # Ok(())
//! # }
//! ```
//!
//! README.md has the threading rules, the release file names and what the installer must do.
#![cfg(windows)]

pub mod apply;
mod crypto;
mod error;
mod github;
mod installed;
mod manifest;
mod package;
#[cfg(feature = "signer")]
pub mod release;
mod stage;
mod transport;
mod updater;
mod version;

#[cfg(test)]
mod testing;

pub use crypto::{TRUSTED_PUBLIC_KEYS, TrustedKeys, hash_file};
pub use error::{Result, UpdateError};
pub use github::Release;
pub use installed::{cache_manifest, installed_manifest, installed_manifest_path};
#[cfg(any(test, feature = "signer"))]
pub use manifest::sign;
pub use manifest::{Component, FileEntry, FileList, Installer, Manifest, read_signed};
pub use package::{extract_package, write_package};
pub use transport::{HttpTransport, Response, Transport};
pub use updater::{
    Cancel, Config, LastResult, PreparedUpdate, Progress, UpdateKind, Updater, until_next_check,
};
pub use version::{Channel, CheckOrigin, should_offer};

/// The Rust edition's identity. The WPF edition uses `v<version>` tags, `Winshot-Setup-*.exe` and
/// `winshot-update.json`; every name here differs, so neither edition can pick up the other's files.
pub const PRODUCT: &str = "winshot-rust";
pub const REPOSITORY: &str = "neoyarus/Winshot";
pub const TAG_PREFIX: &str = "rust-v";
/// The signed manifest attached to every release.
pub const MANIFEST_NAME: &str = "winshot-rust-update.json";
/// The installed files, written into the publish folder by `winshot-update-signer files`.
pub const FILE_LIST_NAME: &str = "winshot-rust-files.json";
pub const APP_EXE: &str = "Winshot.exe";
pub const APPLIER_NAME: &str = "WinshotRust-Apply.exe";
/// Inno Setup's AppId for this edition (the WPF edition's is {9C4B2E71-3F0A-4F6B-8E2D-5A1C7B9D0E42}).
pub const INSTALLER_APP_ID: &str = "{FA56405A-42EC-44BE-905F-99B8759F8AB6}";

/// The installer's asset name for `version`.
pub fn installer_name(version: &semver::Version) -> String {
    format!("WinshotRust-Setup-{version}.exe")
}

/// The Git tag, and GitHub release, of `version`.
pub fn release_tag(version: &semver::Version) -> String {
    format!("{TAG_PREFIX}{version}")
}

/// Where a file attached to the release of `version` is downloaded from.
pub fn download_url(version: &semver::Version, name: &str) -> String {
    format!(
        "https://github.com/{REPOSITORY}/releases/download/{}/{name}",
        release_tag(version)
    )
}

pub use semver::Version;
