#![doc = include_str!("../README.md")]

#[cfg(not(windows))]
compile_error!("winshot-upload stores credentials with Windows DPAPI");

mod cancel;
mod drive;
mod encode;
mod error;
mod imgbb;
mod payload;
mod proxy;
mod s3;
mod secrets;
#[cfg(test)]
mod testing;
mod transport;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use cancel::Scope;
use drive::Drive;
use secrets::Vault;
use transport::{HttpTransport, Transport};

pub use cancel::CancelToken;
pub use drive::DEFAULT_FOLDER_NAME;
pub use error::{Error, Result};
pub use payload::{Payload, Upload, mime_type_for, validate_filename};
pub use s3::preview_path_prefix;
pub use secrets::{Credential, FileSecretStore, MemorySecretStore, SecretStore};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub enum Provider {
    /// Images only.
    #[default]
    Imgbb,
    GoogleDrive,
    S3,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Imgbb, Self::GoogleDrive, Self::S3];

    /// The saved value, the same as in the C# app's settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Imgbb => "imgbb",
            Self::GoogleDrive => "gdrive",
            Self::S3 => "s3",
        }
    }

    pub fn supports_video(self) -> bool {
        self != Self::Imgbb
    }
}

impl From<String> for Provider {
    /// Unknown values fall back to imgbb, as in the C# app.
    fn from(id: String) -> Self {
        Self::ALL
            .into_iter()
            .find(|provider| provider.id() == id)
            .unwrap_or_default()
    }
}

impl From<Provider> for &'static str {
    fn from(provider: Provider) -> Self {
        provider.id()
    }
}

/// Upload preferences without secrets. Field names match the C# app's `settings.json`,
/// so this can be read from that file or flattened into another settings struct.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UploadSettings {
    #[serde(rename = "uploadProvider")]
    pub provider: Provider,
    /// Empty means [`DEFAULT_FOLDER_NAME`].
    #[serde(rename = "gdriveFolderName")]
    pub drive_folder_name: String,
    #[serde(rename = "s3Endpoint")]
    pub s3_endpoint: String,
    /// Empty means `auto`.
    #[serde(rename = "s3Region")]
    pub s3_region: String,
    #[serde(rename = "s3Bucket")]
    pub s3_bucket: String,
    /// Empty means links use the endpoint.
    #[serde(rename = "s3PublicURLBase")]
    pub s3_public_url_base: String,
    /// May contain `{year}`, `{month}` and `{day}`.
    #[serde(rename = "s3PathPrefix")]
    pub s3_path_prefix: String,
    /// Sends the `public-read` ACL.
    #[serde(rename = "s3PublicRead")]
    pub s3_public_read: bool,
}

impl Default for UploadSettings {
    fn default() -> Self {
        Self {
            provider: Provider::default(),
            drive_folder_name: String::new(),
            s3_endpoint: String::new(),
            s3_region: "auto".into(),
            s3_bucket: String::new(),
            s3_public_url_base: String::new(),
            s3_path_prefix: String::new(),
            s3_public_read: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub link: String,
    /// Only imgbb returns one.
    pub delete_link: Option<String>,
}

/// Uploads files and manages the credentials for it. Clones share one state, so create it once per process.
/// Creating it reads and sends nothing.
#[derive(Clone)]
pub struct Uploader {
    transport: Arc<dyn Transport>,
    vault: Vault,
    drive: Drive,
    temp_dir: PathBuf,
}

impl Uploader {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self::with_transport(
            store,
            Arc::new(HttpTransport::new()),
            Duration::from_secs(2),
        )
    }

    fn with_transport(
        store: Arc<dyn SecretStore>,
        transport: Arc<dyn Transport>,
        retry_delay: Duration,
    ) -> Self {
        let vault = Vault(store);
        Self {
            drive: Drive::new(transport.clone(), vault.clone(), retry_delay),
            transport,
            vault,
            temp_dir: std::env::temp_dir().join("Winshot"),
        }
    }

    /// Changes where `winshot_upload_*.tmp` copies go. The default is `%TEMP%\Winshot`.
    pub fn with_temp_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.temp_dir = directory.into();
        self
    }

    pub fn credential(&self, credential: Credential) -> Result<Option<String>> {
        let value = self.vault.get(credential.key())?;
        Ok(value.map(|value| value.to_string()))
    }

    /// Saves a credential without surrounding spaces. An empty value removes it.
    pub fn set_credential(&self, credential: Credential, value: &str) -> Result<()> {
        self.vault.set(credential.key(), value.trim())
    }

    /// Copies credentials from the C# app's parsed `settings.json` where none are saved yet.
    /// Returns how many were copied. Google Drive stays signed in.
    pub fn import_credentials(&self, settings: &serde_json::Value) -> Result<usize> {
        self.vault.import(settings)
    }

    pub fn is_drive_signed_in(&self) -> bool {
        self.drive.is_signed_in()
    }

    pub fn drive_email(&self) -> Option<String> {
        self.drive.email()
    }

    /// Signs in to Google Drive and blocks for up to five minutes while the user is in the browser.
    /// `open_browser` gets the address to open. Uploads of the previous account stop.
    pub fn sign_in_to_drive(
        &self,
        cancel: &CancelToken,
        open_browser: impl FnOnce(&str) -> io::Result<()>,
    ) -> Result<()> {
        self.drive.sign_in(cancel, open_browser)
    }

    /// Deletes the saved sign-in and stops running Drive operations. Sends nothing.
    pub fn sign_out_of_drive(&self) -> Result<()> {
        self.drive.sign_out()
    }

    /// Whether the selected provider can be used. Sends nothing.
    pub fn check_ready(&self, settings: &UploadSettings) -> Result<()> {
        match settings.provider {
            Provider::Imgbb => Ok(()),
            Provider::GoogleDrive if self.drive.is_signed_in() => Ok(()),
            Provider::GoogleDrive => Err(Error::NotSignedIn),
            Provider::S3 => self.s3_config(settings).map(drop),
        }
    }

    /// Uploads to the selected provider and blocks until there is a link.
    /// `progress` runs on this thread with values up to 1, starting over when an attempt is repeated.
    pub fn upload(
        &self,
        settings: &UploadSettings,
        file: Upload,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(f64),
    ) -> Result<Uploaded> {
        file.validate()?;
        let transport = self.transport.clone();
        let temp_dir = self.temp_dir.clone();
        let scope = Scope {
            user: cancel.clone(),
            account: None,
        };
        let work_scope = scope.clone();
        match settings.provider {
            Provider::Imgbb => {
                let key = self.vault.get(Credential::ImgbbApiKey.key())?;
                cancel::run(&scope, progress, move |report| {
                    let key = key.as_ref().map(|key| key.as_str());
                    imgbb::upload(&*transport, key, &file, &temp_dir, &work_scope, report)
                })
                .map(|links| Uploaded {
                    link: links.view,
                    delete_link: Some(links.delete),
                })
            }
            Provider::GoogleDrive => self
                .drive
                .upload(
                    &settings.drive_folder_name,
                    file,
                    temp_dir,
                    cancel,
                    progress,
                )
                .map(Uploaded::link),
            Provider::S3 => {
                let config = self.s3_config(settings)?;
                cancel::run(&scope, progress, move |report| {
                    s3::upload(&*transport, &config, &file, &temp_dir, &work_scope, report)
                })
                .map(Uploaded::link)
            }
        }
    }

    /// Uploads a small text file named `.winshot_test_*.txt` to the S3 bucket, whichever provider is selected.
    /// The file stays there, since the keys may not be allowed to delete.
    pub fn test_s3(&self, settings: &UploadSettings, cancel: &CancelToken) -> Result<()> {
        let settings = UploadSettings {
            provider: Provider::S3,
            ..settings.clone()
        };
        let name = format!(".winshot_test_{}.txt", encode::hex(&encode::random::<4>()));
        let file = Upload::bytes(&b"Winshot connection test"[..], name, "text/plain");
        self.upload(&settings, file, cancel, &mut |_| {}).map(drop)
    }

    fn s3_config(&self, settings: &UploadSettings) -> Result<s3::Config> {
        s3::Config::new(
            settings,
            self.vault.get(Credential::S3AccessKeyId.key())?,
            self.vault.get(Credential::S3SecretAccessKey.key())?,
        )
    }
}

impl Uploaded {
    fn link(link: String) -> Self {
        Self {
            link,
            delete_link: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeTransport, Seen, reply};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn uploader(
        server: impl Fn(Seen) -> Result<transport::Response> + Send + Sync + 'static,
    ) -> Uploader {
        Uploader::with_transport(
            Arc::new(MemorySecretStore::default()),
            Arc::new(FakeTransport(server)),
            Duration::ZERO,
        )
    }

    fn image() -> Upload {
        Upload::bytes(vec![1, 2, 3], "shot.png", "image/png")
    }

    fn s3_settings() -> UploadSettings {
        UploadSettings {
            provider: Provider::S3,
            s3_endpoint: "https://upload.example".into(),
            s3_bucket: "shots".into(),
            ..UploadSettings::default()
        }
    }

    #[test]
    fn settings_read_the_csharp_format_and_round_trip() {
        let settings: UploadSettings = serde_json::from_str(
            r#"{"uploadProvider":"s3","gdriveFolderName":"Shots","s3Endpoint":"https://e","s3PublicURLBase":"https://c","s3PublicRead":true,"captureSound":false}"#,
        )
        .unwrap();
        assert_eq!(
            settings,
            UploadSettings {
                provider: Provider::S3,
                drive_folder_name: "Shots".into(),
                s3_endpoint: "https://e".into(),
                s3_public_url_base: "https://c".into(),
                s3_public_read: true,
                ..UploadSettings::default()
            }
        );
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["uploadProvider"], "s3");
        assert_eq!(json["s3Region"], "auto");
        assert_eq!(
            serde_json::from_value::<UploadSettings>(json).unwrap(),
            settings
        );
        let unknown: UploadSettings =
            serde_json::from_str(r#"{"uploadProvider":"retired"}"#).unwrap();
        assert_eq!(unknown.provider, Provider::Imgbb);
    }

    #[test]
    fn setup_and_readiness_checks_send_nothing() {
        let uploader = uploader(|_| panic!("nothing may be sent"));
        let drive = UploadSettings {
            provider: Provider::GoogleDrive,
            ..UploadSettings::default()
        };
        assert!(uploader.check_ready(&UploadSettings::default()).is_ok());
        assert!(matches!(
            uploader.check_ready(&drive),
            Err(Error::NotSignedIn)
        ));
        assert!(matches!(
            uploader.check_ready(&s3_settings()),
            Err(Error::S3NotConfigured)
        ));
        for settings in [drive, s3_settings()] {
            assert!(
                uploader
                    .upload(&settings, image(), &CancelToken::new(), &mut |_| {})
                    .is_err()
            );
        }
        uploader
            .set_credential(Credential::S3AccessKeyId, " id\n")
            .unwrap();
        uploader
            .set_credential(Credential::S3SecretAccessKey, "key")
            .unwrap();
        assert_eq!(
            uploader
                .credential(Credential::S3AccessKeyId)
                .unwrap()
                .as_deref(),
            Some("id")
        );
        assert!(uploader.check_ready(&s3_settings()).is_ok());
        uploader
            .set_credential(Credential::S3AccessKeyId, " ")
            .unwrap();
        assert!(uploader.check_ready(&s3_settings()).is_err());
        assert!(!uploader.is_drive_signed_in());
        uploader.sign_out_of_drive().unwrap();
    }

    #[test]
    fn imgbb_uses_the_saved_key_and_returns_both_links() {
        let uploader = uploader(|request| {
            assert_eq!(request.query("key").as_deref(), Some("personal"));
            reply(
                200,
                r#"{"success":true,"data":{"url":"https://i/a","delete_url":"https://i/d"}}"#,
            )
        });
        uploader
            .set_credential(Credential::ImgbbApiKey, "personal")
            .unwrap();
        let mut progress = Vec::new();
        let result = uploader
            .upload(
                &UploadSettings::default(),
                image(),
                &CancelToken::new(),
                &mut |value| progress.push(value),
            )
            .unwrap();
        assert_eq!(
            result,
            Uploaded {
                link: "https://i/a".into(),
                delete_link: Some("https://i/d".into())
            }
        );
        assert_eq!(progress.last(), Some(&1.0));
    }

    #[test]
    fn the_s3_test_uploads_a_marked_file_with_any_provider_selected() {
        let uploads = Arc::new(AtomicUsize::new(0));
        let count = uploads.clone();
        let uploader = uploader(move |request| {
            count.fetch_add(1, Ordering::SeqCst);
            assert!(request.path().starts_with("/shots/.winshot_test_"));
            assert_eq!(request.body, b"Winshot connection test");
            reply(200, "")
        });
        for credential in [Credential::S3AccessKeyId, Credential::S3SecretAccessKey] {
            uploader.set_credential(credential, "fixture").unwrap();
        }
        let settings = UploadSettings {
            provider: Provider::Imgbb,
            ..s3_settings()
        };
        uploader.test_s3(&settings, &CancelToken::new()).unwrap();
        assert_eq!(uploads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn invalid_or_already_cancelled_uploads_send_nothing() {
        let uploader = uploader(|_| panic!("nothing may be sent"));
        let settings = UploadSettings::default();
        let cancel = CancelToken::new();
        for file in [
            Upload::bytes(vec![1], "a/b.png", "image/png"),
            Upload::bytes(vec![1], "a.png", "png"),
            Upload::bytes(vec![], "a.png", "image/png"),
        ] {
            assert!(matches!(
                uploader.upload(&settings, file, &cancel, &mut |_| {}),
                Err(Error::InvalidFile(_))
            ));
        }
        cancel.cancel();
        assert!(matches!(
            uploader.upload(&settings, image(), &cancel, &mut |_| {}),
            Err(Error::Cancelled)
        ));
    }
}
