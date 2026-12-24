//! Shared test fixtures. Keys here are throwaway ones made from fixed bytes; nothing reads the real key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::SigningKey;
use p256::pkcs8::EncodePublicKey;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::crypto::hash_bytes;
use crate::error::{Result, UpdateError};
use crate::manifest::{by_component, component_id, to_json};
use crate::stage::{plan, stage_components};
use crate::*;

pub fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

pub fn signing_key(seed: u8) -> SigningKey {
    SigningKey::from_slice(&[seed; 32]).unwrap()
}

pub fn public_key(key: &SigningKey) -> String {
    STANDARD.encode(key.verifying_key().to_public_key_der().unwrap().as_bytes())
}

/// Trusts `signing_key(1)`.
pub fn trusted() -> TrustedKeys {
    TrustedKeys::from_base64(&[&public_key(&signing_key(1))]).unwrap()
}

pub fn entry(path: &str, component: &str, text: &str) -> FileEntry {
    FileEntry {
        path: path.into(),
        size: text.len() as u64,
        sha256: hash_bytes(text.as_bytes()),
        component: component.into(),
    }
}

pub fn write_file(root: &Path, path: &str, component: &str, text: &str) -> FileEntry {
    let target = root.join(path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(target, text).unwrap();
    entry(path, component, text)
}

pub fn write_install(install: &Path, version: &str, files: &[FileEntry]) {
    let list = FileList {
        format: 1,
        product: PRODUCT.into(),
        version: version.into(),
        files: files.to_vec(),
    };
    std::fs::create_dir_all(install).unwrap();
    std::fs::write(install.join(FILE_LIST_NAME), to_json(&list)).unwrap();
}

/// A valid manifest with the app, the applier and `files`; its packages are placeholders.
pub fn manifest(version: &str, files: &[FileEntry]) -> Manifest {
    let mut all = vec![
        entry(APP_EXE, "app", &format!("app {version}")),
        entry(APPLIER_NAME, "updater", "applier"),
    ];
    all.extend_from_slice(files);
    let mut components: Vec<_> = Vec::new();
    for file in &all {
        if !components
            .iter()
            .any(|component: &Component| component.name == file.component)
        {
            components.push(Component {
                name: file.component.clone(),
                id: component_id(&by_component(&all)[file.component.as_str()]),
                url: download_url(
                    &v(version),
                    &format!("rust-{}-{version}.pkg", file.component),
                ),
                size: 1,
                sha256: hash_bytes(b""),
            });
        }
    }
    Manifest {
        format: 1,
        product: PRODUCT.into(),
        version: version.into(),
        installer: Installer {
            name: installer_name(&v(version)),
            size: 1,
            sha256: hash_bytes(b""),
        },
        files: all,
        components,
    }
}

/// Every file under `root` with its contents, by relative path.
pub fn files_in(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                let path = entry
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                files.push((path, std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    files.sort();
    files
}

pub fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(status.status.success());
}

pub fn github_release(tag: &str) -> Value {
    let version = tag.trim_start_matches("rust-v");
    let asset = |name: String| json!({"name": name, "browser_download_url": format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}")});
    json!({
        "tag_name": tag,
        "html_url": format!("https://github.com/{REPOSITORY}/releases/tag/{tag}"),
        "draft": false,
        "prerelease": true,
        "body": "### New\n- Notes",
        "assets": [asset(MANIFEST_NAME.into()), asset(format!("WinshotRust-Setup-{version}.exe"))],
    })
}

/// Serves files from memory and remembers what was asked for. Clones share both.
#[derive(Clone, Default)]
pub struct FakeTransport {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    requested: Arc<Mutex<Vec<String>>>,
}

impl FakeTransport {
    pub fn with_releases(releases: Value) -> Self {
        let transport = Self::default();
        transport.releases_page(1, releases);
        transport
    }

    pub fn releases_page(&self, page: usize, releases: Value) {
        let url =
            format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=100&page={page}");
        self.serve(&url, releases.to_string());
    }

    pub fn serve(&self, url: &str, data: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(url.into(), data.into());
    }

    pub fn change(&self, url: &str, change: impl FnOnce(&mut Vec<u8>)) {
        change(self.files.lock().unwrap().get_mut(url).unwrap());
    }

    pub fn remove(&self, url: &str) {
        self.files.lock().unwrap().remove(url).unwrap();
    }

    pub fn requested(&self) -> Vec<String> {
        self.requested.lock().unwrap().clone()
    }
}

impl Transport for FakeTransport {
    fn get(&self, url: &str) -> Result<Response> {
        self.requested.lock().unwrap().push(url.into());
        match self.files.lock().unwrap().get(url) {
            Some(data) => Ok(Response {
                body: Box::new(std::io::Cursor::new(data.clone())),
            }),
            None => Err(UpdateError::Network(format!("404 {url}"))),
        }
    }
}

/// An installed 1.0.0 and a published 2.0.0 that changes the app, adds a file and drops one.
pub struct Fixture {
    pub root: TempDir,
    pub install: PathBuf,
    /// 2.0.0's files, without the file list.
    pub publish: PathBuf,
    pub work: PathBuf,
    pub manifest: Manifest,
    pub installer: Vec<u8>,
    pub transport: FakeTransport,
}

impl Fixture {
    pub fn new() -> Self {
        Self::with(vec![7; 100_000])
    }

    pub fn with(installer: Vec<u8>) -> Self {
        let root = tempfile::tempdir().unwrap();
        // A space and other letters, as in some people's profile folders.
        let [install, publish, work] =
            ["Яна Test\\install", "publish", "Яна Test\\work"].map(|name| root.path().join(name));
        std::fs::create_dir_all(&work).unwrap();

        let installed = [
            write_file(&install, APP_EXE, "app", "app 1.0.0"),
            write_file(&install, APPLIER_NAME, "updater", "applier"),
            write_file(&install, "lib/same.dll", "libraries", "same"),
            write_file(&install, "obsolete.txt", "app", "obsolete"),
        ];
        write_install(&install, "1.0.0", &installed);

        write_file(&publish, APP_EXE, "app", "app 2.0.0");
        write_file(&publish, APPLIER_NAME, "updater", "applier");
        let files = [
            write_file(&publish, "Resources/new.txt", "app", "new"),
            write_file(&publish, "lib/same.dll", "libraries", "same"),
        ];
        let transport = FakeTransport::default();
        let mut manifest = manifest("2.0.0", &files);
        for component in &mut manifest.components {
            let package = root.path().join(&component.name);
            write_package(
                &publish,
                &by_component(&manifest.files)[component.name.as_str()],
                &package,
            )
            .unwrap();
            (component.size, component.sha256) = hash_file(&package).unwrap();
            transport.serve(&component.url, std::fs::read(package).unwrap());
        }
        manifest.installer.size = installer.len() as u64;
        manifest.installer.sha256 = hash_bytes(&installer);
        transport.serve(&manifest.installer_url().unwrap(), installer.clone());
        let signed = sign(&manifest, &signing_key(1)).unwrap();
        transport.serve(&download_url(&v("2.0.0"), MANIFEST_NAME), signed);
        Self {
            root,
            install,
            publish,
            work,
            manifest,
            installer,
            transport,
        }
    }

    pub fn updater(&self) -> Updater {
        let config = Config {
            current_version: "1.0.0".into(),
            install_dir: self.install.clone(),
            work_dir: self.work.clone(),
        };
        Updater::with_transport(config, Box::new(self.transport.clone()), trusted()).unwrap()
    }

    /// A signed manifest for `version` with 2.0.0's kind of contents.
    pub fn sign_as(&self, version: &str) -> String {
        sign(&manifest(version, &[]), &signing_key(1)).unwrap()
    }

    /// Stages 2.0.0's component update for the applier.
    pub fn stage(&self, cancel: &Cancel) -> Result<PathBuf> {
        let stage = self.work.join("update-test");
        let plan = plan(&self.manifest, &self.install, &Cancel::new())?;
        stage_components(
            &self.transport,
            &plan,
            &self.install,
            &stage,
            cancel,
            &mut |_| {},
        )?;
        std::fs::write(
            stage.join(MANIFEST_NAME),
            sign(&self.manifest, &signing_key(1)).unwrap(),
        )
        .unwrap();
        Ok(stage)
    }
}
