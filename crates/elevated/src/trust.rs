//! The updater is the single source of release identity. The helper checks
//! the envelope again with its own embedded trust roots before doing work.
use crate::{HELPER, identity::wide, wire::MAX_MANIFEST};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_FIXED};
use winshot_update::{APP_EXE, Manifest, TrustedKeys, Version, read_signed};

pub(crate) const MAX_HELPER: u64 = 64 << 20;
const MAX_APP: u64 = 512 << 20;

// All paths used in elevated setup and the task action are absolute,
// unexpanded local paths. Reject devices, network shares and NTFS streams.
pub(crate) fn path_text(path: &Path) -> Result<&str> {
    let text = path.to_str().context("Invalid Winshot path")?;
    let b = text.as_bytes();
    ensure!(
        b.len() > 3
            && b[0].is_ascii_alphabetic()
            && b[1..3] == *b":\\"
            && text.len() < 30000
            && !text[3..].contains([':', '"', '%', '/', '*', '?', '<', '>', '|'])
            && !text.chars().any(char::is_control)
            && text[3..]
                .split('\\')
                .all(|s| !s.is_empty() && !s.ends_with([' ', '.'])),
        "Winshot needs an unambiguous local installation path"
    );
    Ok(text)
}

pub(crate) fn checked_file(path: &Path, limit: u64) -> Result<File> {
    let text = path_text(path)?;
    ensure!(
        unsafe { GetDriveTypeW(wide(&text[..3]).as_ptr()) } == DRIVE_FIXED,
        "Winshot must be installed on a local drive"
    );
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
        .with_context(|| format!("Cannot open {}", path.display()))?;
    let info = file.metadata()?;
    ensure!(
        info.is_file()
            && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && info.len() <= limit,
        "Invalid or oversized Winshot file"
    );
    let mut buffer = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    ensure!(
        n > 0 && n < buffer.len(),
        "Cannot determine the actual installation path"
    );
    let actual = String::from_utf16(&buffer[..n])?;
    ensure!(
        actual
            .strip_prefix(r"\\?\")
            .is_some_and(|p| p.eq_ignore_ascii_case(text)),
        "Redirected Winshot file"
    );
    Ok(file)
}

pub(crate) fn read_envelope(path: &Path) -> Result<String> {
    let mut file = checked_file(path, MAX_MANIFEST as u64)?;
    let mut data = String::new();
    file.read_to_string(&mut data)?;
    Ok(data)
}

fn hash(file: &mut File) -> Result<String> {
    let mut digest = Sha256::new();
    io::copy(file, &mut digest)?;
    file.rewind()?;
    Ok(format!("{:x}", digest.finalize()))
}
pub(crate) fn helper_hash(path: &Path) -> Result<String> {
    hash(&mut checked_file(path, MAX_HELPER)?)
}

// Accounts share the protected copy. Keep the signed envelope beside it
// so an older app can verify a newer helper offline, without downgrading it.
pub(crate) fn receipt(exe: &Path, digest: &str) -> Result<PathBuf> {
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid helper digest"
    );
    Ok(exe.with_file_name(format!("WinshotRust-{digest}.json")))
}
pub(crate) struct Installed {
    pub version: Version,
    pub sha256: String,
}
impl Installed {
    pub fn read(exe: &Path) -> Result<Self> {
        Self::using(exe, &TrustedKeys::embedded())
    }
    pub fn using(exe: &Path, keys: &TrustedKeys) -> Result<Self> {
        let sha256 = helper_hash(exe)?;
        let signed = read_envelope(&receipt(exe, &sha256)?)?;
        let manifest = read_signed(&signed, keys)?;
        ensure!(
            manifest
                .files
                .iter()
                .any(|f| f.path == HELPER && f.component == "app" && f.sha256 == sha256),
            "The installed administrator helper does not match its signed release"
        );
        Ok(Self {
            version: manifest.version()?,
            sha256,
        })
    }
    pub fn compatible(&self, version: &Version, digest: &str) -> bool {
        self.sha256 == digest || self.version.cmp_precedence(version).is_gt()
    }
}

pub(crate) struct Verified {
    pub version: Version,
    pub sha256: String,
    pub helper: File,
    pub signed: String,
    // File sharing denies writes and replacement until authorization ends.
    _app: File,
}

impl Verified {
    pub fn verify(app: &Path, signed: &str, version: Option<&str>) -> Result<Self> {
        Self::using(app, signed, version, &TrustedKeys::embedded())
    }
    pub(crate) fn using(
        app: &Path,
        signed: &str,
        version: Option<&str>,
        trusted: &TrustedKeys,
    ) -> Result<Self> {
        ensure!(
            !signed.is_empty() && signed.len() <= MAX_MANIFEST,
            "Invalid administrator release manifest size"
        );
        ensure!(
            app.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(APP_EXE)),
            "Unexpected Winshot filename"
        );
        let manifest = read_signed(signed, trusted)?;
        ensure!(
            version.is_none_or(|v| v == manifest.version),
            "Winshot and the administrator release manifest have different versions"
        );
        let root = app.parent().context("No application directory")?;
        let (app, _) = verify_file(root, &manifest, APP_EXE, MAX_APP)?;
        let (helper, sha256) = verify_file(root, &manifest, HELPER, MAX_HELPER)?;
        Ok(Self {
            version: manifest.version()?,
            sha256,
            helper,
            signed: signed.to_owned(),
            _app: app,
        })
    }
}
fn verify_file(root: &Path, manifest: &Manifest, name: &str, limit: u64) -> Result<(File, String)> {
    let entry = manifest
        .files
        .iter()
        .find(|f| f.path == name && f.component == "app")
        .with_context(|| format!("This signed release does not include {name}"))?;
    let mut file = checked_file(&root.join(name), limit)?;
    ensure!(
        entry.size != 0 && entry.size == file.metadata()?.len() && entry.sha256 == hash(&mut file)?,
        "{name} does not match the signed Winshot release"
    );
    Ok((file, entry.sha256.clone()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use p256::{ecdsa::SigningKey, pkcs8::EncodePublicKey};
    use std::fs;
    use winshot_update::{
        APPLIER_NAME, MANIFEST_NAME, installer_name,
        release::{self, ReleaseOptions},
    };
    pub(crate) struct Fixture {
        pub _temp: tempfile::TempDir,
        pub app: std::path::PathBuf,
        pub signed: String,
        pub keys: TrustedKeys,
    }
    impl Fixture {
        pub fn new() -> Self {
            Self::build(None, "1.2.3", b"verified helper")
        }
        pub fn build(package: Option<&Path>, version: &str, helper: &[u8]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let publish = root.join("Winshot Rust");
            fs::create_dir(&publish).unwrap();
            let app = publish.join(APP_EXE);
            if let Some(source) = package {
                for name in [APP_EXE, HELPER, APPLIER_NAME] {
                    fs::copy(source.join(name), publish.join(name)).unwrap();
                }
            } else {
                fs::write(&app, b"Winshot").unwrap();
                fs::write(publish.join(HELPER), helper).unwrap();
                fs::write(publish.join(APPLIER_NAME), b"applier").unwrap();
            }
            let installer = root.join(installer_name(&Version::parse(version).unwrap()));
            fs::write(&installer, b"setup").unwrap();
            let signing = SigningKey::from_slice(&[7; 32]).unwrap();
            let key = STANDARD.encode(
                signing
                    .verifying_key()
                    .to_public_key_der()
                    .unwrap()
                    .as_bytes(),
            );
            let keys = TrustedKeys::from_base64(&[&key]).unwrap();
            release::write_file_list(&publish, version).unwrap();
            let output = root.join("release");
            release::build(
                &ReleaseOptions {
                    publish,
                    version: version.into(),
                    installer,
                    output: output.clone(),
                    previous: vec![],
                },
                &signing,
                &keys,
            )
            .unwrap();
            let signed = fs::read_to_string(output.join(MANIFEST_NAME)).unwrap();
            Self {
                _temp: temp,
                app,
                signed,
                keys,
            }
        }
        pub fn verified(&self) -> Result<Verified> {
            Verified::using(&self.app, &self.signed, None, &self.keys)
        }
    }
    #[test]
    fn verifies_signed_app_and_helper_and_locks_the_bytes() {
        let f = Fixture::new();
        let v = f.verified().unwrap();
        let helper = f.app.with_file_name(HELPER);
        assert!(fs::write(&helper, b"replacement").is_err());
        assert!(fs::write(&f.app, b"changed").is_err());
        assert_eq!(v.sha256, helper_hash(&helper).unwrap());
        drop(v);
        fs::write(&helper, b"tampered helper").unwrap();
        assert!(f.verified().is_err());
        fs::write(&helper, b"verified helper").unwrap();
        fs::write(&f.app, b"winshot").unwrap();
        assert!(f.verified().is_err());
    }
    #[test]
    fn rejects_wrong_version_signature_filename_and_missing_helper() {
        let f = Fixture::new();
        assert!(Verified::verify(&f.app, &f.signed, None).is_err());
        assert!(Verified::using(&f.app, &f.signed, Some("1.2.4"), &f.keys).is_err());
        assert!(
            Verified::using(&f.app.with_file_name("Other.exe"), &f.signed, None, &f.keys).is_err()
        );
        assert!(
            Verified::using(&f.app, &f.signed.replace("1.2.3", "1.2.4"), None, &f.keys).is_err()
        );
        fs::remove_file(f.app.with_file_name(HELPER)).unwrap();
        assert!(f.verified().is_err());
    }
    #[test]
    fn task_paths_reject_redirection_and_argument_expansion() {
        assert!(path_text(Path::new(r"C:\Program Files\Winshot Rust\Winshot.exe")).is_ok());
        for path in [
            r"\\server\app\Winshot.exe",
            r"\\?\GLOBALROOT\app.exe",
            r"C:\%tmp%\Winshot.exe",
            r"C:\dir\..\Winshot.exe",
            r"C:\x:y",
            r"C:app",
            r#"D:\x" --install"#,
            r"D:\x. \a",
        ] {
            assert!(path_text(Path::new(path)).is_err(), "{path}");
        }
    }
}
