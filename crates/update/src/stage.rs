use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::APPLIER_NAME;
use crate::crypto::{hash_file, hex};
use crate::error::{IoContext, Result, invalid, untrusted};
use crate::manifest::{Component, FileEntry, Manifest, is_safe_path, local_path, read_file_list};
use crate::transport::{Transport, copy_limited};
use crate::updater::{Cancel, Progress};
use crate::version::parse_version;

pub(crate) const STAGED_FILES: &str = "files";

/// What turns the copy in the install folder into the manifest's version.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The packages to download.
    pub components: Vec<Component>,
    /// The files to take from them.
    pub files: Vec<FileEntry>,
    /// Files the installed version listed and the new one doesn't have.
    pub removals: Vec<String>,
}

impl Plan {
    pub fn download_size(&self) -> u64 {
        self.components.iter().map(|component| component.size).sum()
    }
}

/// Hashes the files in `install` and lists what differs. Fails unless a listed, older copy of this edition is there.
pub(crate) fn plan(manifest: &Manifest, install: &Path, cancel: &Cancel) -> Result<Plan> {
    let installed = read_file_list(install)?;
    let version = manifest.version()?;
    if parse_version(&installed.version).is_none_or(|installed| installed >= version) {
        return invalid(format!(
            "Version {} can't be updated to {}.",
            installed.version, manifest.version
        ));
    }

    let mut files = Vec::new();
    for file in &manifest.files {
        cancel.check()?;
        let path = local_path(install, &file.path)?;
        if path.is_dir() {
            return invalid(format!("{} is a folder.", path.display()));
        }
        let same = path
            .metadata()
            .is_ok_and(|info| info.is_file() && info.len() == file.size)
            && hash_file(&path).is_ok_and(|(_, sha256)| sha256 == file.sha256);
        if !same {
            files.push(file.clone());
        }
    }
    let needed: HashSet<_> = files.iter().map(|file| file.component.as_str()).collect();
    let components = manifest
        .components
        .iter()
        .filter(|c| needed.contains(c.name.as_str()))
        .cloned()
        .collect();

    let mut known: HashSet<_> = manifest
        .files
        .iter()
        .map(|file| file.path.to_ascii_lowercase())
        .collect();
    let removals = installed
        .files
        .into_iter()
        .map(|file| file.path)
        .filter(|path| is_safe_path(path) && known.insert(path.to_ascii_lowercase()))
        .collect();
    Ok(Plan {
        components,
        files,
        removals,
    })
}

/// Downloads the plan's packages and unpacks what the install needs into `stage`, next to the new version's applier.
/// Every package and file is checked against the manifest. Returns the applier's path.
pub(crate) fn stage_components(
    transport: &dyn Transport,
    plan: &Plan,
    install: &Path,
    stage: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf> {
    let files = stage.join(STAGED_FILES);
    std::fs::create_dir_all(&files).at("create", &files)?;
    let total = plan.download_size();
    let mut done = 0;
    for component in &plan.components {
        let package = stage.join(format!("{}.pkg", component.name));
        let expected = Download {
            url: &component.url,
            size: component.size,
            sha256: &component.sha256,
        };
        expected.fetch(transport, &package, cancel, &mut |received| {
            progress(Progress {
                done: done + received,
                total,
            })
        })?;
        done += component.size;

        let wanted: Vec<_> = plan
            .files
            .iter()
            .filter(|file| file.component == component.name)
            .collect();
        crate::extract_package(
            File::open(&package).at("open", &package)?,
            &files,
            &wanted,
            cancel,
        )?;
        std::fs::remove_file(&package).at("delete", &package)?;
    }
    cancel.check()?;

    // It runs from here because it replaces files in the install folder. The new one if it changed, else the
    // installed one; plan() found that one identical to the manifest's, and launching checks it again.
    let applier = stage.join(APPLIER_NAME);
    let changed = plan.files.iter().any(|file| file.path == APPLIER_NAME);
    let source = if changed {
        files.join(APPLIER_NAME)
    } else {
        install.join(APPLIER_NAME)
    };
    std::fs::copy(&source, &applier).at("copy", &source)?;
    Ok(applier)
}

/// A file to download and what it must turn out to be.
pub(crate) struct Download<'a> {
    pub url: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

impl Download<'_> {
    pub fn fetch(
        &self,
        transport: &dyn Transport,
        target: &Path,
        cancel: &Cancel,
        received: &mut dyn FnMut(u64),
    ) -> Result<()> {
        cancel.check()?;
        let response = transport.get(self.url)?;
        let mut file = File::create_new(target).at("create", target)?;
        let mut hash = Sha256::new();
        let mut done = 0;
        let size = copy_limited(response.body, self.size, cancel, |chunk| {
            hash.update(chunk);
            file.write_all(chunk).at("write", target)?;
            done += chunk.len() as u64;
            received(done);
            Ok(())
        })?;
        file.sync_all().at("write", target)?;
        if size != self.size || hex(&hash.finalize()) != self.sha256 {
            return untrusted(format!("{} failed verification.", self.url));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::UpdateError;
    use crate::testing::{Fixture, entry, manifest, write_file, write_install};

    #[test]
    fn a_plan_has_only_changed_parts_and_dropped_files() {
        let temp = tempfile::tempdir().unwrap();
        let old = entry("Resources/Models/old.onnx", "models", "old model");
        write_install(
            temp.path(),
            "1.0.0",
            &[entry("lib/same.dll", "libraries", "same"), old],
        );
        for (path, text) in [
            ("Winshot.exe", "app 1.0.0"),
            ("lib/same.dll", "same"),
            ("Resources/Models/old.onnx", "old model"),
        ] {
            write_file(temp.path(), path, "", text);
        }
        write_file(temp.path(), "WinshotRust-Apply.exe", "", "applier");

        let new = entry("Resources/Models/new.onnx", "models", "new model");
        let manifest = manifest(
            "2.0.0",
            &[entry("lib/same.dll", "libraries", "same"), new.clone()],
        );
        let plan = plan(&manifest, temp.path(), &Cancel::new()).unwrap();
        assert_eq!(plan.files, [manifest.files[0].clone(), new]);
        assert_eq!(
            plan.components
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["app", "models"]
        );
        assert_eq!(plan.removals, ["Resources/Models/old.onnx"]);
        assert_eq!(plan.download_size(), 2);
    }

    #[test]
    fn a_plan_needs_an_older_listed_copy_of_this_edition() {
        let temp = tempfile::tempdir().unwrap();
        let new = manifest("2.0.0", &[]);
        assert!(plan(&new, temp.path(), &Cancel::new()).is_err());
        for version in ["2.0.0", "3.0.0", "what"] {
            write_install(temp.path(), version, &[]);
            assert!(
                plan(&new, temp.path(), &Cancel::new()).is_err(),
                "{version}"
            );
        }
        write_install(temp.path(), "1.0.0", &[]);
        plan(&new, temp.path(), &Cancel::new()).unwrap();
        let list = temp.path().join(crate::FILE_LIST_NAME);
        let text = std::fs::read_to_string(&list)
            .unwrap()
            .replace("winshot-rust", "winshot");
        std::fs::write(&list, text).unwrap();
        assert!(plan(&new, temp.path(), &Cancel::new()).is_err());
    }

    #[test]
    fn unsafe_removals_are_ignored() {
        let temp = tempfile::tempdir().unwrap();
        write_install(
            temp.path(),
            "1.0.0",
            &[
                entry("../outside", "app", ""),
                entry("ok.dll", "app", ""),
                entry("OK.dll", "app", ""),
            ],
        );
        let plan = plan(&manifest("2.0.0", &[]), temp.path(), &Cancel::new()).unwrap();
        assert_eq!(plan.removals, ["ok.dll"]);
    }

    #[test]
    fn damaged_packages_are_rejected() {
        for damage in [
            |package: &mut Vec<u8>| package[0] ^= 1,
            |package: &mut Vec<u8>| package.push(0),
            |package: &mut Vec<u8>| package.truncate(package.len() - 1),
        ] {
            let fixture = Fixture::new();
            fixture
                .transport
                .change(&fixture.manifest.components[0].url, damage);
            let error = fixture.stage(&Cancel::new()).unwrap_err();
            assert!(matches!(error, UpdateError::Untrusted(_)), "{error}");
        }
    }

    #[test]
    fn a_cancelled_download_stops() {
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(matches!(
            Fixture::new().stage(&cancel),
            Err(UpdateError::Cancelled)
        ));
    }
}
