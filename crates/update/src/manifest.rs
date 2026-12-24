use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::crypto::{TrustedKeys, hash_bytes};
use crate::error::{IoContext, Result, UpdateError, invalid, untrusted};
use crate::version::{parse_tag, parse_version};
use crate::{
    APP_EXE, APPLIER_NAME, FILE_LIST_NAME, PRODUCT, REPOSITORY, Version, download_url,
    installer_name,
};

pub(crate) const FORMAT: u32 = 1;
pub(crate) const MAX_MANIFEST_BYTES: u64 = 8 << 20;
/// Names the applier's own folders inside the install folder.
pub(crate) const RESERVED_PREFIX: &str = ".winshot-rust-update";

/// An installed file: a relative path with '/' separators and the part it ships in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub component: String,
}

/// [`FILE_LIST_NAME`]: what is installed, so an update knows which files to delete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileList {
    pub format: u32,
    pub product: String,
    pub version: String,
    pub files: Vec<FileEntry>,
}

/// A part of the app and where its package is. `id` identifies the part's files, `size` and `sha256` the package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    pub id: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// The full installer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installer {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// Everything a release installs. Published as [`crate::MANIFEST_NAME`], signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub product: String,
    pub version: String,
    pub installer: Installer,
    pub files: Vec<FileEntry>,
    pub components: Vec<Component>,
}

/// The published form: the manifest as JSON text and the signature over that text.
#[derive(Serialize, Deserialize)]
struct Envelope {
    manifest: String,
    signature: String,
}

/// Checks and signs `manifest`, returning what to publish.
#[cfg(any(test, feature = "signer"))]
pub fn sign(manifest: &Manifest, key: &p256::ecdsa::SigningKey) -> Result<String> {
    manifest.validate()?;
    let text = to_json(manifest);
    let signature = crate::crypto::sign_text(&text, key);
    Ok(to_json(&Envelope {
        manifest: text,
        signature,
    }))
}

/// Reads a published manifest: the signature is checked before anything in it is looked at, then every field.
pub fn read_signed(json: &str, trusted: &TrustedKeys) -> Result<Manifest> {
    let unreadable =
        |error| UpdateError::Invalid(format!("The update manifest couldn't be read: {error}"));
    let envelope: Envelope = serde_json::from_str(json).map_err(unreadable)?;
    if !trusted.verify(&envelope.manifest, &envelope.signature) {
        return untrusted("The update manifest is improperly signed.");
    }
    let manifest: Manifest = serde_json::from_str(&envelope.manifest).map_err(unreadable)?;
    manifest.validate()?;
    Ok(manifest)
}

pub(crate) fn to_json(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).expect("plain data always serializes")
}

impl Manifest {
    pub fn version(&self) -> Result<Version> {
        parse_version(&self.version).map_or_else(
            || invalid(format!("Invalid update version {:?}.", self.version)),
            Ok,
        )
    }

    pub(crate) fn installer_url(&self) -> Result<String> {
        Ok(download_url(&self.version()?, &self.installer.name))
    }

    pub(crate) fn file_list(&self) -> FileList {
        FileList {
            format: FORMAT,
            product: PRODUCT.into(),
            version: self.version.clone(),
            files: self.files.clone(),
        }
    }

    /// Rejects a manifest this version can't apply safely: another edition or format, unsafe or clashing paths,
    /// packages from outside this edition's releases, or parts whose id doesn't match their files.
    fn validate(&self) -> Result<()> {
        if self.product != PRODUCT {
            return invalid(format!(
                "The update is for {:?}, not {PRODUCT}.",
                self.product
            ));
        }
        if self.format != FORMAT {
            return invalid(format!("Unsupported update format {}.", self.format));
        }
        let version = self.version()?;
        if self.installer.name != installer_name(&version)
            || self.installer.size == 0
            || !is_sha256(&self.installer.sha256)
        {
            return invalid("The update manifest's installer is invalid.");
        }

        let mut components = HashMap::new();
        for component in &self.components {
            if !is_component_name(&component.name)
                || !is_sha256(&component.id)
                || !is_sha256(&component.sha256)
                || component.size == 0
                || package_version(&component.url).is_none()
                || components
                    .insert(component.name.as_str(), component)
                    .is_some()
            {
                return invalid(format!("Invalid update part {:?}.", component.name));
            }
        }

        let mut paths = HashSet::new();
        for file in &self.files {
            if !is_safe_path(&file.path)
                || !is_sha256(&file.sha256)
                || !components.contains_key(file.component.as_str())
                || !paths.insert(file.path.to_ascii_lowercase())
            {
                return invalid(format!("Invalid update file {:?}.", file.path));
            }
        }
        for path in &paths {
            if path
                .match_indices('/')
                .any(|(end, _)| paths.contains(&path[..end]))
            {
                return invalid(format!("Update file {path:?} is inside another file."));
            }
        }
        for required in [APP_EXE, APPLIER_NAME] {
            if !self.files.iter().any(|file| file.path == required) {
                return invalid(format!("The update has no {required}."));
            }
        }

        let groups = by_component(&self.files);
        for component in &self.components {
            if groups
                .get(component.name.as_str())
                .is_none_or(|files| component_id(files) != component.id)
            {
                return invalid(format!(
                    "Update part {:?} doesn't match its files.",
                    component.name
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn by_component(files: &[FileEntry]) -> BTreeMap<&str, Vec<&FileEntry>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for file in files {
        groups
            .entry(file.component.as_str())
            .or_default()
            .push(file);
    }
    groups
}

/// Identifies a part by its files, so an unchanged part keeps its id from release to release.
pub(crate) fn component_id(files: &[&FileEntry]) -> String {
    let lines: BTreeSet<_> = files
        .iter()
        .map(|file| {
            (
                &file.path,
                format!("{}\t{}\t{}\n", file.path, file.size, file.sha256),
            )
        })
        .collect();
    hash_bytes(
        lines
            .into_iter()
            .map(|(_, line)| line)
            .collect::<String>()
            .as_bytes(),
    )
}

/// The release a package URL belongs to, or None if it isn't a package of this edition.
pub(crate) fn package_version(url: &str) -> Option<Version> {
    let rest = url.strip_prefix(&format!(
        "https://github.com/{REPOSITORY}/releases/download/"
    ))?;
    let (tag, name) = rest.split_once('/')?;
    let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_');
    if !name.starts_with("rust-") || !name.ends_with(".pkg") || !name.bytes().all(plain) {
        return None;
    }
    parse_tag(tag)
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn is_component_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// A relative path that stays inside the folder it is joined to and means the same file to everything on Windows.
/// ASCII only, so that ignoring case is unambiguous. The updater's own names are refused.
pub(crate) fn is_safe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.len() <= 200
        && lower != FILE_LIST_NAME
        && !lower.starts_with(RESERVED_PREFIX)
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.ends_with(['.', ' '])
                && segment
                    .bytes()
                    .all(|c| matches!(c, b' '..=b'~') && !br#"<>:"\|?*"#.contains(&c))
                && !is_device_name(segment)
        })
}

fn is_device_name(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}

/// `path` under `root`. Fails if a link or junction could lead it elsewhere.
pub(crate) fn local_path(root: &Path, path: &str) -> Result<PathBuf> {
    if !is_safe_path(path) && path != FILE_LIST_NAME {
        return invalid(format!("Unsafe path in update: {path:?}"));
    }
    let mut target = root.to_owned();
    for segment in path.split('/') {
        target.push(segment);
        match target.symlink_metadata() {
            Ok(info) if info.is_symlink() => {
                return invalid(format!("{} is a link.", target.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).at("look up", &target),
        }
    }
    Ok(target)
}

/// The file list of the copy in `install`; an error if there is none of this edition.
pub(crate) fn read_file_list(install: &Path) -> Result<FileList> {
    let path = install.join(FILE_LIST_NAME);
    let text = std::fs::read_to_string(&path).at("read", &path)?;
    match serde_json::from_str::<FileList>(&text) {
        Ok(list) if list.format == FORMAT && list.product == PRODUCT => Ok(list),
        _ => invalid(format!(
            "{} isn't a file list of this edition.",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{entry, manifest, signing_key, trusted};

    fn rejected(change: impl FnOnce(&mut Manifest)) {
        let mut changed = manifest("2.0.0", &[entry("lib/a.dll", "libraries", "a")]);
        changed.validate().unwrap();
        change(&mut changed);
        assert!(matches!(changed.validate(), Err(UpdateError::Invalid(_))));
    }

    #[test]
    fn a_signed_manifest_round_trips_and_tampering_is_rejected() {
        let manifest = manifest("2.0.0", &[entry("lib/a.dll", "libraries", "a")]);
        let signed = sign(&manifest, &signing_key(1)).unwrap();
        assert_eq!(read_signed(&signed, &trusted()).unwrap(), manifest);

        let other =
            TrustedKeys::from_base64(&[&crate::testing::public_key(&signing_key(2))]).unwrap();
        for (json, keys) in [
            (signed.clone(), &other),
            (signed.replace("2.0.0", "3.0.0"), &trusted()),
            (
                signed.replacen("\"signature\": \"", "\"signature\": \"!", 1),
                &trusted(),
            ),
        ] {
            assert!(
                matches!(read_signed(&json, keys), Err(UpdateError::Untrusted(_))),
                "{json}"
            );
        }
        for json in ["", "{}", "[]", r#"{"manifest": "{}"}"#] {
            assert!(read_signed(json, &trusted()).is_err());
        }
    }

    #[test]
    fn a_signature_without_this_editions_context_is_rejected() {
        use p256::ecdsa::{Signature, signature::Signer};
        // How the WPF edition signs, with the very key this edition trusts.
        let text = to_json(&manifest("2.0.0", &[]));
        let signature: Signature = signing_key(1).sign(text.as_bytes());
        let signature = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            signature.to_bytes(),
        );
        let json = to_json(&Envelope {
            manifest: text,
            signature,
        });
        assert!(matches!(
            read_signed(&json, &trusted()),
            Err(UpdateError::Untrusted(_))
        ));
    }

    #[test]
    fn a_dotnet_signature_verifies() {
        // Made by .NET's ECDsa with a throwaway key, as the WPF edition's tools sign.
        let key = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEmexI6uHii28rMz+V84WYvw/3EF0mNXiGVZ8ritWmJMB916F+hUVOD6gxMXErqEXHr+GNU0Zj/1RcpDR30qLQZA==";
        let signature = "YgMTC8fGclm6fBpoZX8sxNOe5HlkauVuXdWJuOn8v2TYQRxWQYkxb/f04qYChi7t7y40jLUsyLO1jG1gPQeg0g==";
        let keys = TrustedKeys::from_base64(&[key]).unwrap();
        assert!(keys.verify("fixture", signature));
        assert!(!keys.verify("fixture2", signature));
        TrustedKeys::embedded();
    }

    #[test]
    fn unsafe_paths_are_rejected() {
        for path in [
            "",
            "../x",
            "/x",
            "C:/x",
            "a\\b",
            "a/./b",
            "a//b",
            "a/b.",
            "a/b ",
            "a/",
            "NUL",
            "a/com1.txt",
            "a:b",
            "a\nb",
            "caf\u{e9}",
            "winshot-rust-files.json",
            "Winshot-Rust-Files.JSON",
            ".winshot-rust-update-1/x",
        ] {
            rejected(|m| {
                m.files[2].path = path.into();
                m.components[2].id = component_id(&[&m.files[2]]);
            });
        }
        assert!(is_safe_path("Resources/Models/m-1_x (2).onnx"));
    }

    #[test]
    fn inconsistent_manifests_are_rejected() {
        rejected(|m| m.product = "winshot".into());
        rejected(|m| m.format = 2);
        rejected(|m| m.version = "2.0".into());
        rejected(|m| m.version = "2.0.1".into());
        rejected(|m| m.installer.name = "Winshot-Setup-2.0.0.exe".into());
        rejected(|m| m.installer.sha256 = "abcdef".into());
        rejected(|m| m.installer.size = 0);
        rejected(|m| m.files.push(entry("LIB/A.dll", "libraries", "b")));
        rejected(|m| m.files.push(entry("lib", "libraries", "b")));
        rejected(|m| m.files.push(entry("model.onnx", "unlisted", "m")));
        rejected(|m| m.files[2].sha256 = m.files[2].sha256.to_uppercase());
        rejected(|m| m.components[0].id = component_id(&[]));
        rejected(|m| m.components[0].size = 0);
        rejected(|m| m.components[0].name = "../app".into());
        rejected(|m| m.components.push(m.components[0].clone()));
        rejected(|m| {
            m.components.push(Component {
                name: "empty".into(),
                id: component_id(&[]),
                ..m.components[0].clone()
            })
        });
        rejected(|m| {
            m.files.remove(0);
            m.components.remove(0);
        });
    }

    #[test]
    fn packages_must_come_from_this_editions_releases() {
        assert!(package_version("https://github.com/neoyarus/Winshot/releases/download/rust-v1.0.0/rust-app-1.0.0.pkg").is_some());
        for url in [
            "https://example.com/neoyarus/Winshot/releases/download/rust-v1.0.0/rust-app-1.0.0.pkg",
            "https://github.com/someone/Winshot/releases/download/rust-v1.0.0/rust-app-1.0.0.pkg",
            "http://github.com/neoyarus/Winshot/releases/download/rust-v1.0.0/rust-app-1.0.0.pkg",
            "https://github.com/neoyarus/Winshot/releases/download/v1.0.0/rust-app-1.0.0.pkg",
            "https://github.com/neoyarus/Winshot/releases/download/rust-v1.0.0/app-1.0.0.pkg",
            "https://github.com/neoyarus/Winshot/releases/download/rust-v1.0.0/rust-x/../../v1.0.0/app.pkg",
            "https://github.com/neoyarus/Winshot/releases/download/rust-v1.0.0/rust-app.pkg?x=.pkg",
        ] {
            assert!(package_version(url).is_none(), "{url}");
            rejected(|m| m.components[0].url = url.into());
        }
    }

    #[test]
    fn a_component_id_covers_path_size_and_hash_in_any_order() {
        let (a, b) = (
            entry("m.onnx", "models", "model"),
            entry("empty.bin", "models", ""),
        );
        let id = component_id(&[&a, &b]);
        assert_eq!(id, component_id(&[&b, &a]));
        assert_ne!(
            id,
            component_id(&[
                &FileEntry {
                    path: "n.onnx".into(),
                    ..a.clone()
                },
                &b
            ])
        );
        assert_ne!(
            id,
            component_id(&[
                &FileEntry {
                    size: 9,
                    ..a.clone()
                },
                &b
            ])
        );
        assert_ne!(
            id,
            component_id(&[
                &FileEntry {
                    sha256: hash_bytes(b"x"),
                    ..a.clone()
                },
                &b
            ])
        );
    }
}
