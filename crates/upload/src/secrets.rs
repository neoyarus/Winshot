use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, Result};

pub(crate) const DRIVE_TOKENS: &str = "googleDriveRefreshToken";
pub(crate) const DRIVE_EMAIL: &str = "gdriveUserEmail";

/// Keys the user types into Settings. Google Drive's tokens are managed by signing in and out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential {
    /// Optional. Without it uploads use the shared key that ships with the app.
    ImgbbApiKey,
    S3AccessKeyId,
    S3SecretAccessKey,
}

impl Credential {
    pub const ALL: [Self; 3] = [
        Self::ImgbbApiKey,
        Self::S3AccessKeyId,
        Self::S3SecretAccessKey,
    ];

    /// The storage key, the same as in the C# app's settings.
    pub fn key(self) -> &'static str {
        match self {
            Self::ImgbbApiKey => "imgbbAPIKey",
            Self::S3AccessKeyId => "s3AccessKeyID",
            Self::S3SecretAccessKey => "s3SecretAccessKey",
        }
    }
}

/// Where encrypted credentials are kept. Values are already encrypted for the current Windows user.
/// Methods are called from upload threads and must not call back into the uploader.
pub trait SecretStore: Send + Sync {
    fn load(&self, key: &str) -> io::Result<Option<Vec<u8>>>;
    fn save(&self, key: &str, value: &[u8]) -> io::Result<()>;
    fn remove(&self, key: &str) -> io::Result<()>;
}

/// Keeps credentials for as long as the process runs. For tests.
#[derive(Default)]
pub struct MemorySecretStore(Mutex<BTreeMap<String, Vec<u8>>>);

impl SecretStore for MemorySecretStore {
    fn load(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        Ok(lock(&self.0).get(key).cloned())
    }

    fn save(&self, key: &str, value: &[u8]) -> io::Result<()> {
        lock(&self.0).insert(key.into(), value.into());
        Ok(())
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        lock(&self.0).remove(key);
        Ok(())
    }
}

/// Keeps credentials in one JSON file of base64 values, replaced atomically.
/// Use a single instance per file.
pub struct FileSecretStore {
    path: PathBuf,
    gate: Mutex<()>,
}

impl FileSecretStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            gate: Mutex::new(()),
        }
    }

    fn read(&self) -> io::Result<BTreeMap<String, String>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error),
        }
    }

    fn write(&self, values: &BTreeMap<String, String>) -> io::Result<()> {
        let directory = match self.path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut file, values)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }
}

impl SecretStore for FileSecretStore {
    fn load(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let _gate = lock(&self.gate);
        Ok(self
            .read()?
            .get(key)
            .and_then(|value| STANDARD.decode(value).ok()))
    }

    fn save(&self, key: &str, value: &[u8]) -> io::Result<()> {
        let _gate = lock(&self.gate);
        let mut values = self.read()?;
        values.insert(key.into(), STANDARD.encode(value));
        self.write(&values)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        let _gate = lock(&self.gate);
        let mut values = self.read()?;
        if values.remove(key).is_some() {
            self.write(&values)?;
        }
        Ok(())
    }
}

/// Reads and writes plain values, encrypting everything that reaches the store.
#[derive(Clone)]
pub(crate) struct Vault(pub Arc<dyn SecretStore>);

impl Vault {
    /// Values that belong to another user or are damaged count as missing.
    pub fn get(&self, key: &str) -> Result<Option<Zeroizing<String>>> {
        let stored = self.0.load(key).map_err(Error::Credentials)?;
        Ok(stored.and_then(|blob| unprotect(key, &blob)))
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        if value.is_empty() {
            return self.remove(key);
        }
        protect(key, value)
            .and_then(|blob| self.0.save(key, &blob))
            .map_err(Error::Credentials)
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.0.remove(key).map_err(Error::Credentials)
    }

    /// Copies credentials the C# app saved in its settings, without replacing newer ones.
    pub fn import(&self, settings: &serde_json::Value) -> Result<usize> {
        let mut imported = 0;
        let keys = Credential::ALL.map(Credential::key);
        for key in keys.into_iter().chain([DRIVE_TOKENS]) {
            let blob = settings[key]
                .as_str()
                .and_then(|value| STANDARD.decode(value).ok());
            if let Some(blob) = blob
                && unprotect(key, &blob).is_some()
                && self.get(key)?.is_none()
            {
                self.0.save(key, &blob).map_err(Error::Credentials)?;
                imported += 1;
                if key == DRIVE_TOKENS
                    && let Some(email) = settings[DRIVE_EMAIL].as_str()
                {
                    self.set(DRIVE_EMAIL, email)?;
                }
            }
        }
        Ok(imported)
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).expect("credentials are small"),
        pbData: bytes.as_ptr().cast_mut(),
    }
}

/// Copies DPAPI's result, then wipes and frees its buffer.
///
/// # Safety
/// `output` must come from a successful DPAPI call and must not be used again.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    if output.pbData.is_null() {
        return Zeroizing::default();
    }
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        LocalFree(output.pbData.cast());
        copy
    }
}

/// Encrypts for the current Windows user, with the key name as entropy. The C# app reads the same format.
pub(crate) fn protect(key: &str, value: &str) -> io::Result<Vec<u8>> {
    let (input, entropy) = (blob(value.as_bytes()), blob(key.as_bytes()));
    let mut output = blob(&[]);
    output.pbData = null_mut();
    unsafe {
        if CryptProtectData(
            &input,
            null(),
            &entropy,
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(take(output).to_vec())
    }
}

pub(crate) fn unprotect(key: &str, value: &[u8]) -> Option<Zeroizing<String>> {
    let (input, entropy) = (blob(value), blob(key.as_bytes()));
    let mut output = blob(&[]);
    output.pbData = null_mut();
    let plain = unsafe {
        if CryptUnprotectData(
            &input,
            null_mut(),
            &entropy,
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        ) == 0
        {
            return None;
        }
        take(output)
    };
    std::str::from_utf8(&plain)
        .ok()
        .map(|text| Zeroizing::new(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trips_and_binds_the_value_to_its_key() {
        let blob = protect("fixture", "sécret").unwrap();
        assert!(
            !blob
                .windows(5)
                .any(|part| part == b"cret\0" || part == b"s\xc3\xa9cr")
        );
        assert_eq!(unprotect("fixture", &blob).unwrap().as_str(), "sécret");
        assert!(unprotect("another key", &blob).is_none());
        assert!(unprotect("fixture", b"damaged").is_none());
        assert!(unprotect("fixture", b"").is_none());
    }

    /// Runs .NET's own ProtectedData, which the C# app uses, on both sides of the format.
    #[test]
    fn dotnet_and_rust_read_each_others_values() {
        let ours = STANDARD.encode(protect("imgbbAPIKey", "from rust").unwrap());
        let script = format!(
            "Add-Type -AssemblyName System.Security;\
             $e=[Text.Encoding]::UTF8.GetBytes('imgbbAPIKey');\
             $p=[Security.Cryptography.ProtectedData]::Unprotect([Convert]::FromBase64String('{ours}'),$e,'CurrentUser');\
             [Text.Encoding]::UTF8.GetString($p);\
             [Convert]::ToBase64String([Security.Cryptography.ProtectedData]::Protect([Text.Encoding]::UTF8.GetBytes('from dotnet'),$e,'CurrentUser'))"
        );
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("from rust"));
        let theirs = STANDARD.decode(lines.next().unwrap()).unwrap();
        assert_eq!(
            unprotect("imgbbAPIKey", &theirs).unwrap().as_str(),
            "from dotnet"
        );
    }

    #[test]
    fn file_store_keeps_only_encrypted_values() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("new folder/credentials.json");
        let vault = Vault(Arc::new(FileSecretStore::new(&path)));
        assert!(vault.get("a").unwrap().is_none());
        vault.set("a", "first secret").unwrap();
        vault.set("b", "second secret").unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("first secret")
        );
        let reopened = Vault(Arc::new(FileSecretStore::new(&path)));
        assert_eq!(reopened.get("a").unwrap().unwrap().as_str(), "first secret");
        reopened.set("a", "").unwrap();
        assert!(vault.get("a").unwrap().is_none());
        assert_eq!(vault.get("b").unwrap().unwrap().as_str(), "second secret");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn a_damaged_file_is_reported_and_left_alone() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("credentials.json");
        std::fs::write(&path, "{ damaged").unwrap();
        let vault = Vault(Arc::new(FileSecretStore::new(&path)));
        assert!(matches!(vault.get("a"), Err(Error::Credentials(_))));
        assert!(matches!(vault.set("a", "b"), Err(Error::Credentials(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ damaged");
    }

    #[test]
    fn import_takes_readable_values_and_keeps_existing_ones() {
        let encoded = |key: &str, value: &str| STANDARD.encode(protect(key, value).unwrap());
        let settings = serde_json::json!({
            "imgbbAPIKey": encoded("imgbbAPIKey", "old key"),
            "s3AccessKeyID": encoded("s3AccessKeyID", "old id"),
            "s3SecretAccessKey": encoded("wrong entropy", "unreadable"),
            "googleDriveRefreshToken": encoded(DRIVE_TOKENS, r#"{"RefreshToken":"r"}"#),
            "gdriveUserEmail": "fixture@example.org",
            "unrelated": true,
        });
        let vault = Vault(Arc::new(MemorySecretStore::default()));
        vault.set("s3AccessKeyID", "new id").unwrap();
        assert_eq!(vault.import(&settings).unwrap(), 2);
        let get = |key: &str| vault.get(key).unwrap().map(|value| value.to_string());
        assert_eq!(get("imgbbAPIKey").as_deref(), Some("old key"));
        assert_eq!(get("s3AccessKeyID").as_deref(), Some("new id"));
        assert_eq!(get("s3SecretAccessKey"), None);
        assert_eq!(get(DRIVE_EMAIL).as_deref(), Some("fixture@example.org"));
        assert_eq!(vault.import(&settings).unwrap(), 0);
        assert_eq!(vault.import(&serde_json::Value::Null).unwrap(), 0);
    }
}
