//! Shared I/O rules. Never stage exports in the system temp directory since
//! publishing across volumes can degenerate into a copy.

use anyhow::{Context, Result, ensure};
use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub(crate) fn bounded(mut source: impl Read, size: u64, limit: u64) -> Result<Vec<u8>> {
    ensure!(size <= limit, "The file exceeds the {limit} byte limit.");
    // Do not preallocate the advertised size of an untrusted ZIP entry.
    let mut bytes = Vec::with_capacity(size.min(64 * 1024) as usize);
    source.by_ref().take(size + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == size, "Invalid file length.");
    Ok(bytes)
}

pub(crate) fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a regular file.");
    bounded(file, metadata.len(), limit)
}

fn stage(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<NamedTempFile> {
    let parent = path
        .parent()
        .context("The output path has no parent directory.")?;
    let mut staged = tempfile::Builder::new()
        .prefix(".winshot-stage-")
        .tempfile_in(parent)?;
    write(staged.as_file_mut())?;
    staged.flush()?;
    ensure!(
        staged.as_file().metadata()?.len() != 0,
        "Cannot publish an empty file."
    );
    staged.as_file().sync_all()?;
    Ok(staged)
}

pub(crate) fn replace(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    stage(path, write)?.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Use a no-replace rename for each candidate. Checking existence before a
/// normal rename would allow concurrent captures to overwrite one another.
pub(crate) fn publish_unique(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let mut file = stage(path, |output| Ok(output.write_all(bytes)?))?;
    let mut candidate = path.to_owned();
    let stem = path.file_stem().context("Missing image filename.")?;
    let extension = path.extension().context("Missing image extension.")?;
    for n in 2.. {
        match file.persist_noclobber(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists || candidate.is_dir() => {
                file = e.file
            }
            Err(e) => return Err(e.error.into()),
        }
        let mut name = stem.to_owned();
        let suffix = if n < 1000 {
            format!(" ({n}).")
        } else {
            format!(" {}.", Uuid::new_v4())
        };
        name.push(suffix);
        name.push(extension);
        candidate = path.with_file_name(name);
    }
    unreachable!()
}

pub(crate) fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) fn check_dir(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !is_link(&metadata),
        "Unsafe capture folder: {}",
        path.display()
    );
    Ok(())
}

/// Create only ordinary template subdirectories below an existing save root.
pub fn create_subdirs(root: &Path, relative: &Path) -> Result<()> {
    ensure!(root.is_dir(), "The save folder does not exist.");
    let mut path = root.to_owned();
    for component in relative.components() {
        ensure!(
            matches!(component, Component::Normal(_)),
            "Invalid capture subfolder."
        );
        path.push(component);
        match fs::create_dir(&path) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
            _ => check_dir(&path)?,
        }
    }
    Ok(())
}
