//! Building a release's update files. For winshot-update-signer on the release PC; the app never calls this.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use p256::ecdsa::SigningKey;

use crate::crypto::{TrustedKeys, hash_file, sign_file};
use crate::error::{IoContext, Result, invalid};
use crate::manifest::{
    Component, FORMAT, FileEntry, FileList, Installer, Manifest, by_component, component_id,
    is_component_name, is_safe_path, package_version, read_file_list, read_signed, sign, to_json,
};
use crate::version::parse_version;
use crate::{
    APP_EXE, APPLIER_NAME, Cancel, FILE_LIST_NAME, MANIFEST_NAME, PRODUCT, Version, download_url,
    installer_name,
};

/// Writes [`FILE_LIST_NAME`] into `publish`: every file in it with its size, hash and part. Run it before building the
/// installer, which must install that file too.
pub fn write_file_list(publish: &Path, version: &str) -> Result<FileList> {
    if parse_version(version).is_none() {
        return invalid(format!("Invalid version {version:?}."));
    }
    let list = FileList {
        format: FORMAT,
        product: PRODUCT.into(),
        version: version.into(),
        files: list_files(publish)?,
    };
    let path = publish.join(FILE_LIST_NAME);
    std::fs::write(&path, to_json(&list)).at("write", &path)?;
    Ok(list)
}

fn list_files(publish: &Path) -> Result<Vec<FileEntry>> {
    let mut files = Vec::new();
    let mut folders = vec![(publish.to_owned(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).at("list", &folder)? {
            let entry = entry.at("list", &folder)?;
            let kind = entry.file_type().at("look up", &entry.path())?;
            let path = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if path.eq_ignore_ascii_case(FILE_LIST_NAME) {
                continue;
            }
            if !is_safe_path(&path) || kind.is_symlink() {
                return invalid(format!("Updates can't carry {}.", entry.path().display()));
            }
            if kind.is_dir() {
                folders.push((entry.path(), format!("{path}/")));
                continue;
            }
            let (size, sha256) = hash_file(&entry.path())?;
            files.push(FileEntry {
                component: component_of(&path)?,
                path,
                size,
                sha256,
            });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    for required in [APP_EXE, APPLIER_NAME] {
        if !files.iter().any(|file| file.path == required) {
            return invalid(format!("{} has no {required}.", publish.display()));
        }
    }
    Ok(files)
}

/// Which part a file ships in. Models are large and change rarely, so each is its own part; the applier and the DLLs
/// change less often than the app.
fn component_of(path: &str) -> Result<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let component = if path.to_ascii_lowercase().starts_with("resources/models/") {
        format!(
            "model-{}",
            stem.to_ascii_lowercase().replace(['_', '.', ' '], "-")
        )
    } else if path.to_ascii_lowercase().starts_with("ffmpeg/") {
        "ffmpeg".into()
    } else if path == APPLIER_NAME {
        "updater".into()
    } else if extension.eq_ignore_ascii_case("dll") {
        "libraries".into()
    } else {
        "app".into()
    };
    if is_component_name(&component) {
        Ok(component)
    } else {
        invalid(format!("{path} needs a simpler name."))
    }
}

pub struct ReleaseOptions {
    /// The folder the installer was made from, with its [`FILE_LIST_NAME`].
    pub publish: PathBuf,
    pub version: String,
    /// `Winshot-Setup-<version>.exe`.
    pub installer: PathBuf,
    /// A folder that doesn't exist yet. Everything written there is to be uploaded.
    pub output: PathBuf,
    /// Signed manifests of earlier releases, whose unchanged parts are used again.
    pub previous: Vec<PathBuf>,
}

/// Packages the parts no previous manifest has, and writes the signed manifest and the installer's signature. The
/// manifest is read back with `trusted`, so a key that installed copies would refuse fails here.
pub fn build(
    options: &ReleaseOptions,
    key: &SigningKey,
    trusted: &TrustedKeys,
) -> Result<Manifest> {
    let Some(version) = parse_version(&options.version) else {
        return invalid(format!("Invalid version {:?}.", options.version));
    };
    if options.installer.file_name() != Some(installer_name(&version).as_ref()) {
        return invalid(format!(
            "The installer must be named {}.",
            installer_name(&version)
        ));
    }
    // The installer holds this list, and installed copies compare against it, so it must describe this exact folder.
    let listed = read_file_list(&options.publish)?;
    if listed.version != options.version {
        return invalid(format!(
            "{FILE_LIST_NAME} is for {}, not {}.",
            listed.version, options.version
        ));
    }
    let files = list_files(&options.publish)?;
    if files != listed.files {
        return invalid(format!(
            "{} changed after {FILE_LIST_NAME} was written.",
            options.publish.display()
        ));
    }
    let published = published_components(&options.previous, &version, trusted)?;

    std::fs::create_dir(&options.output).at("create", &options.output)?;
    let mut components = Vec::new();
    std::thread::scope(|scope| {
        let tasks: Vec<_> = by_component(&files)
            .into_iter()
            .map(|(name, files)| {
                let (published, version) = (&published, &version);
                scope.spawn(
                    move || match published.get(&(name.to_owned(), component_id(&files))) {
                        Some(component) => Ok(component.clone()),
                        None => package(options, version, name, &files),
                    },
                )
            })
            .collect();
        for task in tasks {
            components.push(task.join().expect("packaging doesn't panic")?);
        }
        Ok::<_, crate::UpdateError>(())
    })?;

    let (size, sha256) = hash_file(&options.installer)?;
    let manifest = Manifest {
        format: FORMAT,
        product: PRODUCT.into(),
        version: options.version.clone(),
        installer: Installer {
            name: installer_name(&version),
            size,
            sha256,
        },
        files,
        components,
    };
    let signed = sign(&manifest, key)?;
    read_signed(&signed, trusted)?;
    let path = options.output.join(MANIFEST_NAME);
    std::fs::write(&path, signed).at("write", &path)?;
    let path = options
        .output
        .join(format!("{}.sig", manifest.installer.name));
    std::fs::write(&path, sign_file(&options.installer, key)?).at("write", &path)?;
    Ok(manifest)
}

fn package(
    options: &ReleaseOptions,
    version: &Version,
    name: &str,
    files: &[&FileEntry],
) -> Result<Component> {
    let file_name = format!("{name}-{version}.pkg");
    let path = options.output.join(&file_name);
    crate::write_package(&options.publish, files, &path)?;
    // Unpack it with the app's own checks.
    let scratch = tempfile::tempdir().at("create a folder in", &std::env::temp_dir())?;
    let package = std::fs::File::open(&path).at("open", &path)?;
    crate::extract_package(package, scratch.path(), files, &Cancel::new())?;
    let (size, sha256) = hash_file(&path)?;
    Ok(Component {
        name: name.into(),
        id: component_id(files),
        url: download_url(version, &file_name),
        size,
        sha256,
    })
}

fn published_components(
    manifests: &[PathBuf],
    version: &Version,
    trusted: &TrustedKeys,
) -> Result<HashMap<(String, String), Component>> {
    let mut published = HashMap::new();
    for path in manifests {
        let manifest = read_signed(&std::fs::read_to_string(path).at("read", path)?, trusted)?;
        if manifest.version()? >= *version {
            return invalid(format!("{} isn't from before {version}.", path.display()));
        }
        for component in manifest.components {
            // Stable releases point only at stable releases, so betas can be deleted.
            let from_beta = package_version(&component.url).is_none_or(|from| !from.pre.is_empty());
            if version.pre.is_empty() && from_beta {
                continue;
            }
            published
                .entry((component.name.clone(), component.id.clone()))
                .or_insert(component);
        }
    }
    Ok(published)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{files_in, signing_key, trusted, write_file};

    #[test]
    fn ffmpeg_is_reused_independently_of_app_and_runtime_changes() {
        for file in [
            "ffmpeg/ffmpeg.exe",
            "ffmpeg/ffprobe.exe",
            "FFmpeg/avcodec.dll",
        ] {
            assert_eq!(component_of(file).unwrap(), "ffmpeg");
        }
        assert_eq!(component_of("Winshot.exe").unwrap(), "app");
        assert_eq!(component_of("onnxruntime.dll").unwrap(), "libraries");
    }

    struct Build(tempfile::TempDir);

    impl Build {
        fn new() -> Self {
            let build = Self(tempfile::tempdir().unwrap());
            for (path, text) in [
                ("Winshot.exe", "app"),
                ("Winshot-Apply.exe", "applier"),
                ("onnxruntime.dll", "onnx"),
                ("Resources/Models/yunet_2023.onnx", "faces"),
                ("LICENSE.txt", "GPL"),
            ] {
                write_file(&build.publish(), path, "", text);
            }
            build
        }

        fn publish(&self) -> PathBuf {
            self.0.path().join("publish")
        }

        fn output(&self, version: &str) -> PathBuf {
            self.0.path().join(format!("update-{version}"))
        }

        fn options(&self, version: &str, previous: &[&str]) -> ReleaseOptions {
            let installer = self.0.path().join(format!("Winshot-Setup-{version}.exe"));
            std::fs::write(&installer, "installer").unwrap();
            ReleaseOptions {
                publish: self.publish(),
                version: version.into(),
                installer,
                output: self.output(version),
                previous: previous
                    .iter()
                    .map(|version| self.output(version).join(MANIFEST_NAME))
                    .collect(),
            }
        }

        fn release(&self, version: &str, previous: &[&str]) -> Manifest {
            write_file_list(&self.publish(), version).unwrap();
            build(
                &self.options(version, previous),
                &signing_key(1),
                &trusted(),
            )
            .unwrap()
        }

        fn packages(&self, version: &str) -> Vec<String> {
            files_in(&self.output(version))
                .into_iter()
                .map(|(path, _)| path)
                .filter(|p| p.ends_with(".pkg"))
                .collect()
        }
    }

    #[test]
    fn unchanged_parts_are_reused() {
        let build = Build::new();
        let first = build.release("1.0.0", &[]);
        let names: Vec<_> = first.components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["app", "libraries", "model-yunet-2023", "updater"]);
        assert_eq!(build.packages("1.0.0").len(), 4);
        // What Winshot up to 1.0.14 checks: 64 bytes over the installer's own.
        let signature = build.output("1.0.0").join("Winshot-Setup-1.0.0.exe.sig");
        let signature = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            std::fs::read(signature).unwrap(),
        );
        let signature = p256::ecdsa::Signature::from_slice(&signature.unwrap()).unwrap();
        let public = p256::ecdsa::VerifyingKey::from(&signing_key(1));
        p256::ecdsa::signature::Verifier::verify(&public, b"installer", &signature).unwrap();

        std::fs::write(build.publish().join("Winshot.exe"), "app 2").unwrap();
        let second = build.release("1.1.0", &["1.0.0"]);
        assert_eq!(build.packages("1.1.0"), ["app-1.1.0.pkg"]);
        assert_eq!(second.components[1..], first.components[1..]);
    }

    #[test]
    fn adding_the_administrator_helper_only_replaces_the_app_package() {
        let build = Build::new();
        let first = build.release("1.0.0", &[]);
        let helper = "Winshot-Elevated.exe";
        write_file(&build.publish(), helper, "", "administrator helper");
        let second = build.release("1.1.0", &["1.0.0"]);
        let entry = second
            .files
            .iter()
            .find(|file| file.path == helper)
            .unwrap();
        assert_eq!(entry.component, "app");
        assert_eq!(build.packages("1.1.0"), ["app-1.1.0.pkg"]);
        assert_eq!(second.components[1..], first.components[1..]);
    }

    #[test]
    fn stable_releases_never_point_at_betas() {
        let build = Build::new();
        build.release("1.0.0-beta.1", &[]);
        build.release("1.0.0-beta.2", &["1.0.0-beta.1"]);
        assert!(build.packages("1.0.0-beta.2").is_empty());
        let stable = build.release("1.0.0", &["1.0.0-beta.2"]);
        assert!(stable.components.iter().all(|c| c.url.contains("/v1.0.0/")));
    }

    #[test]
    fn mistakes_stop_a_release() {
        let build_one = |change: fn(&Build, &mut ReleaseOptions), key: u8| {
            let build = Build::new();
            write_file_list(&build.publish(), "1.0.0").unwrap();
            let mut options = build.options("1.0.0", &[]);
            change(&build, &mut options);
            let result = super::build(&options, &signing_key(key), &trusted());
            assert_eq!(result.is_ok(), options.output.join(MANIFEST_NAME).exists());
            result
        };
        build_one(|_, _| {}, 1).unwrap();
        assert!(
            build_one(|_, _| {}, 2).is_err(),
            "a key the app doesn't trust"
        );
        assert!(
            build_one(
                |b, _| std::fs::write(b.publish().join("Winshot.exe"), "late").unwrap(),
                1
            )
            .is_err()
        );
        assert!(
            build_one(
                |b, _| std::fs::remove_file(b.publish().join(FILE_LIST_NAME)).unwrap(),
                1
            )
            .is_err()
        );
        assert!(build_one(|_, o| o.version = "1.0.1".into(), 1).is_err());
        assert!(build_one(|_, o| o.installer = "Setup-1.0.0.exe".into(), 1).is_err());

        let build = Build::new();
        build.release("1.1.0", &[]);
        write_file_list(&build.publish(), "1.0.0").unwrap();
        assert!(
            super::build(
                &build.options("1.0.0", &["1.1.0"]),
                &signing_key(1),
                &trusted()
            )
            .is_err()
        );
        std::fs::remove_file(build.publish().join(APPLIER_NAME)).unwrap();
        assert!(write_file_list(&build.publish(), "1.0.0").is_err());
    }
}
