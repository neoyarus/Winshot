//! The optional helper needs the signed release envelope even after update
//! staging has been cleaned up. Cache by exact version, and treat local files
//! as untrusted on every read.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use crate::error::{IoContext, Result, UpdateError, invalid, untrusted};
use crate::manifest::{MAX_MANIFEST_BYTES, Manifest, local_path, read_signed};
use crate::version::parse_version;
use crate::{
    Cancel, HttpTransport, MANIFEST_NAME, Transport, TrustedKeys, Version, download_url,
    release_tag,
};

/// Path of the signed release envelope for an installed Rust version. The
/// path itself proves nothing. A consumer must check the bytes it opens.
pub fn installed_manifest_path(work_dir: &Path, version: &str) -> Result<PathBuf> {
    cache_path(work_dir, &release_version(version)?)
}

fn release_version(version: &str) -> Result<Version> {
    parse_version(version).ok_or_else(|| UpdateError::Invalid("Invalid release version.".into()))
}

fn cache_path(work_dir: &Path, version: &Version) -> Result<PathBuf> {
    if !work_dir.is_absolute() || work_dir.parent().is_none() {
        return invalid("Expected an absolute update work folder.");
    }
    local_path(
        work_dir,
        &format!("manifest-cache/{}.json", release_tag(version)),
    )
}

/// Validates the release signature and saves the original envelope atomically.
/// Never uses the installed file list as a substitute for the signed release.
pub fn cache_manifest(work_dir: &Path, signed: &str) -> Result<()> {
    let manifest = verified(signed, &TrustedKeys::embedded(), None)?;
    save_verified(work_dir, &manifest.version()?, signed)
}

/// Returns the signed envelope for exactly this version. With `fetch` set,
/// a missing or invalid cache entry is replaced from that release on GitHub.
/// Call on a worker thread. A cache hit requires no network access.
pub fn installed_manifest(work_dir: &Path, version: &str, fetch: bool) -> Result<String> {
    load(
        work_dir,
        version,
        &TrustedKeys::embedded(),
        fetch,
        HttpTransport::new,
    )
}

fn load<T: Transport>(
    work_dir: &Path,
    version: &str,
    trusted: &TrustedKeys,
    fetch: bool,
    transport: impl FnOnce() -> Result<T>,
) -> Result<String> {
    let version = release_version(version)?;
    let path = cache_path(work_dir, &version)?;
    let cached = read_cached(&path, trusted, &version);
    if !fetch || cached.is_ok() {
        return cached;
    }
    let (signed, _) = download(&transport()?, &version, &Cancel::new(), trusted)?;
    save_verified(work_dir, &version, &signed)?;
    Ok(signed)
}

fn read_cached(path: &Path, trusted: &TrustedKeys, version: &Version) -> Result<String> {
    let mut signed = String::new();
    File::open(path)
        .at("open", path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut signed)
        .at("read", path)?;
    verified(&signed, trusted, Some(version))?;
    Ok(signed)
}

fn verified(signed: &str, trusted: &TrustedKeys, expected: Option<&Version>) -> Result<Manifest> {
    if signed.len() as u64 > MAX_MANIFEST_BYTES {
        return untrusted("The signed release manifest is too large.");
    }
    let manifest = read_signed(signed, trusted)?;
    if let Some(version) = expected
        && manifest.version()? != *version
    {
        return untrusted(format!(
            "The update manifest is for {}, not {version}.",
            manifest.version
        ));
    }
    Ok(manifest)
}

pub(crate) fn download(
    transport: &dyn Transport,
    version: &Version,
    cancel: &Cancel,
    trusted: &TrustedKeys,
) -> Result<(String, Manifest)> {
    let signed = transport
        .get(&download_url(version, MANIFEST_NAME))?
        .text(MAX_MANIFEST_BYTES, cancel)?;
    let manifest = verified(&signed, trusted, Some(version))?;
    Ok((signed, manifest))
}

/// The caller has verified both the signature and the release version.
pub(crate) fn save_verified(work_dir: &Path, version: &Version, signed: &str) -> Result<()> {
    let path = cache_path(work_dir, version)?;
    let dir = path.parent().expect("cache path includes a folder");
    fs::create_dir_all(dir).at("create", dir)?;
    let mut temp = NamedTempFile::new_in(dir).at("create a temporary file in", dir)?;
    temp.write_all(signed.as_bytes()).at("write", &path)?;
    temp.as_file().sync_all().at("flush", &path)?;
    temp.persist(&path).map_err(|e| e.error).at("save", &path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeTransport, Fixture, files_in, manifest, signing_key, trusted, v};
    use crate::{UpdateKind, sign};

    fn offline() -> Result<FakeTransport> {
        panic!("the cache lookup must not initialize a network client")
    }

    #[test]
    fn validates_paths_and_never_fetches_without_permission() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        for version in [
            "",
            "v1.0.0",
            "../1.0.0",
            "1.0.0+test",
            "rust-v1.2.3",
            "1.2.3/x",
        ] {
            assert!(installed_manifest_path(&work, version).is_err());
            assert!(load(&work, version, &trusted(), true, offline).is_err());
        }
        assert!(installed_manifest_path(Path::new("relative"), "1.0.0").is_err());
        assert!(load(&work, "1.0.0", &trusted(), false, offline).is_err());
        assert!(!work.exists());
    }

    #[test]
    fn fetches_only_the_exact_release_and_keeps_its_original_envelope() {
        let fixture = Fixture::new();
        let work = &fixture.work;
        let version = "1.2.3-beta.4";
        let signed = format!("{}\r\n", fixture.sign_as(version));
        let url = "https://github.com/neoyarus/Winshot/releases/download/rust-v1.2.3-beta.4/winshot-rust-update.json";
        fixture.transport.serve(url, signed.clone());
        let fetch = || Ok(fixture.transport.clone());
        assert_eq!(
            load(work, version, &trusted(), true, fetch).unwrap(),
            signed
        );
        assert_eq!(fixture.transport.requested(), [url]);
        let path = installed_manifest_path(work, version).unwrap();
        assert_eq!(
            path,
            work.join("manifest-cache").join("rust-v1.2.3-beta.4.json")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), signed);
        assert_eq!(
            load(work, version, &trusted(), true, offline).unwrap(),
            signed
        );
        assert!(load(work, "1.2.3", &trusted(), false, offline).is_err());

        // Public APIs only trust embedded keys, even when the cache was primed.
        assert!(installed_manifest(work, version, false).is_err());
        assert!(cache_manifest(work, &fixture.sign_as("1.2.3")).is_err());
        assert!(!installed_manifest_path(work, "1.2.3").unwrap().exists());
    }

    #[test]
    fn rechecks_signature_version_and_size_before_use_or_replacement() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path();
        let version = "2.0.0";
        let path = installed_manifest_path(work, version).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let transport = FakeTransport::default();
        let fetch = || Ok(transport.clone());
        let url = download_url(&v(version), MANIFEST_NAME);
        let valid = sign(&manifest(version, &[]), &signing_key(1)).unwrap();
        let mut oversized = valid.clone().into_bytes();
        oversized.resize(MAX_MANIFEST_BYTES as usize + 1, b' ');
        for bad in [
            vec![0xff],
            b"{}".to_vec(),
            sign(&manifest("2.0.0-beta.1", &[]), &signing_key(1))
                .unwrap()
                .into_bytes(),
            sign(&manifest(version, &[]), &signing_key(2))
                .unwrap()
                .into_bytes(),
            oversized,
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(load(work, version, &trusted(), false, offline).is_err());
            transport.serve(&url, bad.clone());
            assert!(load(work, version, &trusted(), true, fetch).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
            transport.serve(&url, valid.clone());
            assert_eq!(load(work, version, &trusted(), true, fetch).unwrap(), valid);
            assert_eq!(
                load(work, version, &trusted(), false, offline).unwrap(),
                valid
            );
        }
        assert_eq!(files_in(work).len(), 1);
    }

    #[test]
    fn both_update_paths_keep_a_verified_copy_outside_staging() {
        for (fixture, components) in [(Fixture::new(), true), (Fixture::with(vec![1]), false)] {
            let updater = fixture.updater();
            let update = updater
                .prepare_version(&v("2.0.0"), &Cancel::new(), &mut |_| {})
                .unwrap();
            assert_eq!(matches!(update.kind(), UpdateKind::Components), components);
            drop(update);
            updater.clean_up();
            let signed = load(&fixture.work, "2.0.0", &trusted(), false, offline).unwrap();
            assert_eq!(signed, sign(&fixture.manifest, &signing_key(1)).unwrap());
            assert_eq!(files_in(&fixture.work).len(), 1);
        }
    }

    #[test]
    fn an_unwritable_cache_does_not_break_an_update() {
        let fixture = Fixture::new();
        let blocked = fixture.work.join("manifest-cache");
        fs::write(&blocked, b"occupied").unwrap();
        let update = fixture
            .updater()
            .prepare_version(&v("2.0.0"), &Cancel::new(), &mut |_| {})
            .unwrap();
        assert_eq!(*update.kind(), UpdateKind::Components);
        assert_eq!(fs::read(blocked).unwrap(), b"occupied");
    }
}
