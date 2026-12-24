use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::crypto::{hash_bytes, hex};
use crate::error::{IoContext, Result, UpdateError, invalid, untrusted};
use crate::manifest::{FileEntry, local_path};
use crate::updater::Cancel;

/// Writes a part's package: a tar archive with one Brotli-compressed entry per file, named by its path.
/// Fails if a file is no longer what its entry says.
pub fn write_package(root: &Path, files: &[&FileEntry], output: &Path) -> Result<()> {
    let mut files = files.to_vec();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut archive = tar::Builder::new(File::create_new(output).at("create", output)?);
    for file in files {
        let source = local_path(root, &file.path)?;
        let data = std::fs::read(&source).at("read", &source)?;
        if data.len() as u64 != file.size || hash_bytes(&data) != file.sha256 {
            return invalid(format!(
                "{} changed while it was being packaged.",
                source.display()
            ));
        }
        // Quality 11 is the smallest; above 32 MB it takes minutes per file for under 1% gain, so those use 10.
        let quality = if data.len() > 32 << 20 { 10 } else { 11 };
        let mut compressed = Vec::new();
        let params = brotli::enc::BrotliEncoderParams {
            quality,
            lgwin: 24,
            ..Default::default()
        };
        brotli::BrotliCompress(&mut data.as_slice(), &mut compressed, &params)
            .at("compress", &source)?;

        // No dates, users or modes, so the same files always make the same package.
        let mut header = tar::Header::new_gnu();
        header.set_size(compressed.len() as u64);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, &file.path, compressed.as_slice())
            .at("write", output)?;
    }
    archive
        .into_inner()
        .and_then(|file| file.sync_all())
        .at("write", output)
}

/// Unpacks `wanted` from a package into `destination`, checking each file's size and SHA-256, and ignores every other
/// entry. Fails if a wanted file is missing, different, repeated or already there.
pub fn extract_package(
    package: impl Read,
    destination: &Path,
    wanted: &[&FileEntry],
    cancel: &Cancel,
) -> Result<()> {
    let broken = |error: std::io::Error| {
        UpdateError::Invalid(format!("The update package couldn't be read: {error}"))
    };
    let by_path: HashMap<&[u8], &FileEntry> = wanted
        .iter()
        .map(|file| (file.path.as_bytes(), *file))
        .collect();
    let mut extracted = HashSet::new();
    let mut archive = tar::Archive::new(package);
    for entry in archive.entries().map_err(broken)? {
        cancel.check()?;
        let entry = entry.map_err(broken)?;
        let Some(file) = by_path
            .get(&*entry.path_bytes())
            .copied()
            .filter(|_| entry.header().entry_type().is_file())
        else {
            continue;
        };
        if !extracted.insert(file.path.as_str()) {
            return invalid(format!("Update file {} appears twice.", file.path));
        }
        let target = local_path(destination, &file.path)?;
        let folder = target.parent().expect("joined to destination");
        std::fs::create_dir_all(folder).at("create", folder)?;
        let mut output = File::create_new(&target).at("create", &target)?;

        // One byte past the expected size is enough to know the file is wrong.
        let mut source =
            brotli::Decompressor::new(entry, 1 << 16).take(file.size.saturating_add(1));
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let mut size = 0;
        loop {
            cancel.check()?;
            let read = source.read(&mut buffer).map_err(broken)?;
            if read == 0 {
                break;
            }
            hash.update(&buffer[..read]);
            output.write_all(&buffer[..read]).at("write", &target)?;
            size += read as u64;
        }
        if size != file.size || hex(&hash.finalize()) != file.sha256 {
            return untrusted(format!("Update file {} failed verification.", file.path));
        }
    }
    match wanted
        .iter()
        .find(|file| !extracted.contains(file.path.as_str()))
    {
        Some(file) => invalid(format!(
            "Update file {} is missing from its package.",
            file.path
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{entry, files_in, write_file};

    fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        for (path, data) in entries {
            let mut compressed = Vec::new();
            brotli::BrotliCompress(&mut &data[..], &mut compressed, &Default::default()).unwrap();
            let mut header = tar::Header::new_gnu();
            // Written straight into the header because the library refuses "..".
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_size(compressed.len() as u64);
            header.set_cksum();
            archive.append(&header, compressed.as_slice()).unwrap();
        }
        archive.into_inner().unwrap()
    }

    #[test]
    fn a_package_round_trips_and_is_reproducible() {
        let temp = tempfile::tempdir().unwrap();
        let (source, out) = (temp.path().join("in"), temp.path().join("out"));
        let long = format!("Resources/{}/m.onnx", "d".repeat(120));
        let files = [
            write_file(&source, &long, "models", &"model ".repeat(40_000)),
            write_file(&source, "Resources/empty.bin", "models", ""),
        ];
        let files: Vec<_> = files.iter().collect();
        let (one, two) = (temp.path().join("1.pkg"), temp.path().join("2.pkg"));
        write_package(&source, &files, &one).unwrap();
        write_package(&source, &[files[1], files[0]], &two).unwrap();
        assert_eq!(std::fs::read(&one).unwrap(), std::fs::read(&two).unwrap());

        extract_package(File::open(&one).unwrap(), &out, &files, &Cancel::new()).unwrap();
        assert_eq!(files_in(&out), files_in(&source));

        std::fs::write(source.join("Resources/empty.bin"), "x").unwrap();
        assert!(write_package(&source, &files, &temp.path().join("3.pkg")).is_err());
    }

    #[test]
    fn unrequested_entries_are_ignored_including_ones_that_escape() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let wanted = entry("Resources/m.onnx", "models", "model");
        let package = tar_of(&[
            ("../evil", b"evil"),
            ("other.txt", b"other"),
            ("Resources/m.onnx", b"model"),
        ]);
        extract_package(package.as_slice(), &out, &[&wanted], &Cancel::new()).unwrap();
        assert_eq!(
            files_in(temp.path()),
            [("out/Resources/m.onnx".to_owned(), b"model".to_vec())]
        );
    }

    #[test]
    fn wrong_missing_repeated_and_oversized_files_are_rejected() {
        let wanted = entry("a.dll", "app", "good");
        let bomb = vec![0; 4 << 20];
        for (entries, reason) in [
            (&[("a.dll", &b"evil"[..])][..], "failed verification"),
            (&[("b.dll", b"good")], "missing"),
            (&[("a.dll", b"good"), ("a.dll", b"good")], "twice"),
            (&[("a.dll", &bomb)], "failed verification"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let error = extract_package(
                tar_of(entries).as_slice(),
                temp.path(),
                &[&wanted],
                &Cancel::new(),
            )
            .unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
            assert!(
                files_in(temp.path())
                    .iter()
                    .all(|(_, data)| data.len() <= 5)
            );
        }
        let cut = &tar_of(&[("a.dll", b"good")])[..514];
        assert!(
            extract_package(
                cut,
                tempfile::tempdir().unwrap().path(),
                &[&wanted],
                &Cancel::new()
            )
            .is_err()
        );
    }
}
