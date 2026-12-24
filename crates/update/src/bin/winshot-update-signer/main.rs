//! winshot-update-signer — the Rust edition's release files and their signature. See README.md.

mod key_store;

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use key_store::{KeyStore, from_backup, public_key, to_backup};
use p256::ecdsa::SigningKey;
use winshot_update::release::{self, ReleaseOptions};
use winshot_update::{
    Cancel, Config, MANIFEST_NAME, Response, Transport, TrustedKeys, UpdateError, Updater,
    extract_package, hash_file, read_signed,
};

const USAGE: &str = "\
usage: winshot-update-signer [--key-file <file>] <command>

  init                         create the signing key (once) and print its public key
  public-key                   print the public key (base64 SubjectPublicKeyInfo)
  export-backup                print the private key (base64 PKCS#8); pipe it straight into `gh secret set`
  import-backup <file>         restore the key from such a backup
  files <publish> <version>    write winshot-rust-files.json into the publish folder, before building the installer
  release --publish <dir> --version <v> --installer <exe> --out <new dir> [--previous <manifest>]...
                               package the changed parts and write the signed manifest
  verify --manifest <file> [--installer <exe>] [--packages <dir>]...
                               check release files the way installed copies do
  stage --install <dir> --work <dir> --version <v> --files <dir>...
                               prepare an update of <install> from local release files and print its command";

fn main() -> std::process::ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(mut arguments: Vec<String>) -> Result<()> {
    let file = if arguments
        .first()
        .is_some_and(|argument| argument == "--key-file")
    {
        if arguments.len() < 2 {
            bail!(USAGE);
        }
        arguments
            .drain(..2)
            .nth(1)
            .map(PathBuf::from)
            .context(USAGE)?
    } else {
        KeyStore::default_file()?
    };
    let store = KeyStore { file };
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["init"] => {
            let key = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
            store.save(&key)?;
            println!("{}", public_key(&key)?);
        }
        ["public-key"] => println!("{}", public_key(&store.load()?)?),
        ["export-backup"] => print!("{}", *to_backup(&store.load()?)?),
        ["import-backup", backup] => {
            let text = zeroize::Zeroizing::new(
                std::fs::read_to_string(backup).with_context(|| backup.to_owned())?,
            );
            let key = from_backup(&text)?;
            store.save(&key)?;
            println!("{}", public_key(&key)?);
        }
        ["files", publish, version] => {
            let list = release::write_file_list(Path::new(publish), version)?;
            println!(
                "{} files, {:.1} MB",
                list.files.len(),
                megabytes(list.files.iter().map(|file| file.size).sum())
            );
        }
        ["release", ref options @ ..] => build_release(options, &store)?,
        ["verify", ref options @ ..] => verify(options)?,
        ["stage", ref options @ ..] => stage(options)?,
        ["sign", ..] => bail!(
            "This edition has no separate installer signature: `release` puts the installer's hash in the signed manifest."
        ),
        _ => bail!(USAGE),
    }
    Ok(())
}

/// `--name value` pairs, refusing unknown names and repeats of all but `repeatable`.
struct Options<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Options<'a> {
    fn parse(arguments: &[&'a str], names: &[&str], repeatable: &str) -> Result<Self> {
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        for pair in arguments.chunks(2) {
            let &[name, value] = pair else {
                bail!("{} needs a value", pair[0])
            };
            if name != repeatable
                && (!names.contains(&name) || pairs.iter().any(|(seen, _)| *seen == name))
            {
                bail!("Unexpected option {name}");
            }
            pairs.push((name, value));
        }
        Ok(Self(pairs))
    }

    fn all(&self, name: &str) -> Vec<PathBuf> {
        self.0
            .iter()
            .filter(|(option, _)| *option == name)
            .map(|(_, value)| value.into())
            .collect()
    }

    fn optional(&self, name: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find(|(option, _)| *option == name)
            .map(|(_, value)| *value)
    }

    fn required(&self, name: &str) -> Result<&'a str> {
        self.optional(name)
            .with_context(|| format!("{name} is missing"))
    }
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1048576.0
}

fn build_release(arguments: &[&str], store: &KeyStore) -> Result<()> {
    let options = Options::parse(
        arguments,
        &["--publish", "--version", "--installer", "--out"],
        "--previous",
    )?;
    let options = ReleaseOptions {
        publish: options.required("--publish")?.into(),
        version: options.required("--version")?.into(),
        installer: options.required("--installer")?.into(),
        output: options.required("--out")?.into(),
        previous: options.all("--previous"),
    };
    let manifest = release::build(&options, &store.load()?, &TrustedKeys::embedded())?;
    for component in &manifest.components {
        let name = component.url.rsplit('/').next().unwrap_or_default();
        let origin = if options.output.join(name).exists() {
            "new"
        } else {
            &component.url
        };
        println!(
            "  {:<26} {:>8.1} MB  {origin}",
            component.name,
            megabytes(component.size)
        );
    }
    Ok(())
}

fn verify(arguments: &[&str]) -> Result<()> {
    let options = Options::parse(arguments, &["--manifest", "--installer"], "--packages")?;
    let path = options.required("--manifest")?;
    let manifest = read_signed(
        &std::fs::read_to_string(path).with_context(|| path.to_owned())?,
        &TrustedKeys::embedded(),
    )?;
    println!("manifest OK: {} {}", manifest.product, manifest.version);

    if let Some(installer) = options.optional("--installer") {
        let expected = &manifest.installer;
        let named = Path::new(installer).file_name() == Some(expected.name.as_ref());
        if !named || hash_file(Path::new(installer))? != (expected.size, expected.sha256.clone()) {
            bail!("{installer} is not the manifest's installer");
        }
        println!("installer OK: {}", expected.name);
    }
    let folders = options.all("--packages");
    if folders.is_empty() {
        return Ok(());
    }
    for component in &manifest.components {
        let package = find(&folders, &component.url)
            .with_context(|| format!("No local package for {}", component.url))?;
        if hash_file(&package)? != (component.size, component.sha256.clone()) {
            bail!("{} is not the manifest's package", package.display());
        }
        let scratch = tempfile::tempdir()?;
        let files: Vec<_> = manifest
            .files
            .iter()
            .filter(|file| file.component == component.name)
            .collect();
        extract_package(
            File::open(&package)?,
            scratch.path(),
            &files,
            &Cancel::new(),
        )?;
        println!("package OK: {}", component.name);
    }
    Ok(())
}

/// The file a release URL names, in one of `folders`.
fn find(folders: &[PathBuf], url: &str) -> Option<PathBuf> {
    let name = url.rsplit('/').next()?;
    folders
        .iter()
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// Release files in local folders in place of GitHub.
struct LocalFiles(Vec<PathBuf>);

impl Transport for LocalFiles {
    fn get(&self, url: &str) -> winshot_update::Result<Response> {
        let file = find(&self.0, url).and_then(|path| File::open(path).ok());
        match file {
            Some(file) => Ok(Response {
                body: Box::new(file),
            }),
            None => Err(UpdateError::Network(format!("No local file for {url}"))),
        }
    }
}

fn stage(arguments: &[&str]) -> Result<()> {
    let options = Options::parse(arguments, &["--install", "--work", "--version"], "--files")?;
    let install = std::path::absolute(options.required("--install")?)?;
    let list = std::fs::read_to_string(install.join(winshot_update::FILE_LIST_NAME))
        .context("The install folder has no file list")?;
    let list: winshot_update::FileList = serde_json::from_str(&list)?;
    let config = Config {
        current_version: list.version,
        install_dir: install,
        work_dir: std::path::absolute(options.required("--work")?)?,
    };
    let folders = options.all("--files");
    if find(&folders, MANIFEST_NAME).is_none() {
        bail!("No {MANIFEST_NAME} in the --files folders");
    }
    let updater = Updater::with_transport(
        config,
        Box::new(LocalFiles(folders)),
        TrustedKeys::embedded(),
    )?;
    let version = options.required("--version")?.parse()?;
    let update = updater.prepare_version(&version, &Cancel::new(), &mut |_| {})?;
    println!("{:?}", update.kind());
    println!("{}", update.program().display());
    for argument in update.arguments()? {
        // The app is waited for by process id; there is none here.
        println!("  {}", argument.display());
    }
    update.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(arguments: &[&str]) -> Result<()> {
        super::run(
            arguments
                .iter()
                .map(|argument| argument.to_string())
                .collect(),
        )
    }

    #[test]
    fn a_key_the_app_doesnt_trust_cant_make_a_release() {
        let temp = tempfile::tempdir().unwrap();
        let path = |name: &str| temp.path().join(name).to_str().unwrap().to_owned();
        let (key, publish, installer, out) = (
            path("test.dpapi"),
            path("publish"),
            path("WinshotRust-Setup-1.0.0.exe"),
            path("out"),
        );
        std::fs::create_dir(&publish).unwrap();
        for file in ["Winshot.exe", "WinshotRust-Apply.exe"] {
            std::fs::write(Path::new(&publish).join(file), file).unwrap();
        }
        std::fs::write(&installer, "installer").unwrap();

        run(&["--key-file", &key, "init"]).unwrap();
        assert!(run(&["--key-file", &key, "init"]).is_err());
        run(&["--key-file", &key, "files", &publish, "1.0.0"]).unwrap();
        let error = run(&[
            "--key-file",
            &key,
            "release",
            "--publish",
            &publish,
            "--version",
            "1.0.0",
            "--installer",
            &installer,
            "--out",
            &out,
        ])
        .unwrap_err();
        assert!(error.to_string().contains("improperly signed"), "{error}");
        assert!(!Path::new(&out).join(MANIFEST_NAME).exists());
    }

    #[test]
    fn options_are_strict() {
        let parse = |arguments: &[&'static str]| Options::parse(arguments, &["--a"], "--many");
        let options = parse(&["--a", "1", "--many", "2", "--many", "3"]).unwrap();
        assert_eq!(
            (
                options.required("--a").unwrap(),
                options.all("--many").len()
            ),
            ("1", 2)
        );
        for bad in [&["--a"][..], &["--b", "1"], &["--a", "1", "--a", "2"]] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(run(&["sign", "x.exe"]).is_err());
        assert!(run(&["--key-file"]).is_err());
    }
}
