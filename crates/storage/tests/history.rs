use anyhow::Result;
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::time::{Duration, SystemTime};
use tempfile::tempdir;
use uuid::Uuid;
use winshot_storage::{History, Project};

fn shot(value: u8) -> Project {
    Project::new(RgbaImage::from_pixel(32, 24, Rgba([value, 100, 200, 255])))
}

fn edited() -> Project {
    Project {
        scale: 2.,
        image: shot(23).image,
        flattened: Some(shot(0).image),
        annotations: json!([{"tool":9, "startX": 2., "startY": 3., "endX": 29., "endY": 11.}]),
        edit: json!({"beautifyEnabled":true, "effectsBrightness":0.5}),
    }
}

#[test]
fn wpf_revision_keeps_every_layer_effect_and_rendered_pixel_when_resaved() -> Result<()> {
    // The original WPF history writer emitted these four files byte-for-byte
    // identically to the project fixture. Reuse them without a second archive.
    let bytes = include_bytes!("../../app/tests/fixtures/wpf-annotations.winshot");
    let expected = Project::from_bytes(bytes)?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let dir = tempdir()?;
    let id = "fa625032-0a58-48e9-a3e5-5f8a98f3a71d";
    let rev = "726f6936-005f-4d00-aa93-56808cf8a601";
    let folder = dir.path().join(id).join(rev);
    fs::create_dir_all(&folder)?;
    for (from, to) in [
        ("image.png", "raw.png"),
        ("flattened.png", "image.png"),
        ("annotations.json", "annotations.json"),
        ("edit.json", "edit.json"),
    ] {
        std::io::copy(
            &mut archive.by_name(from)?,
            &mut fs::File::create(folder.join(to))?,
        )?;
    }
    fs::write(
        dir.path().join("index.json"),
        serde_json::to_vec(&json!([{
            "id": id, "fileExtension": "png", "timestamp": "2026-12-24T15:42:59.578023+03:00",
            "pixelWidth": 940, "pixelHeight": 680, "hasAnnotations": true, "revision": rev
        }]))?,
    )?;
    let history = History::open(dir.path())?;
    for pass in 0..=1 {
        let (project, recovered) = history.load_with_recovery(id)?;
        assert!(!recovered);
        assert_eq!(project.annotations.as_array().unwrap().len(), 30);
        assert_eq!(project.annotations, expected.annotations);
        assert_eq!(project.edit, expected.edit);
        assert_eq!(project.image, expected.image);
        assert_eq!(project.flattened, expected.flattened);
        assert_eq!(history.image(id)?, *expected.composite());
        let row = &history.list(true)?[0];
        assert_eq!(row.timestamp.timestamp_micros(), 1_798_116_179_578_023);
        if pass == 0 {
            assert_eq!(row.revision.as_deref(), Some(rev));
            assert_eq!(history.save(&project, Some(id), 10, true)?, id);
        } else {
            assert_ne!(row.revision.as_deref(), Some(rev));
            assert!(row.last_edited_at.is_some());
        }
    }
    Ok(())
}

#[test]
fn reloads_revisions_after_restart_and_bounds_high_dpi_caches() -> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let mut capture = Project::new(RgbaImage::from_pixel(640, 360, Rgba([192, 150, 70, 255])));
    capture.scale = 2.;
    let id = history.save(&capture, None, 10, true)?;
    let history = History::open(dir.path())?;
    let entries = history.list(true)?;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.id, id);
    assert_eq!((entry.width, entry.height), (640, 360));
    assert!(!entry.has_annotations);
    assert_eq!(
        history.path(&id)?,
        dir.path()
            .join(&id)
            .join(entry.revision.as_ref().unwrap())
            .join("image.png")
    );
    assert_eq!(history.thumbnail(&id)?.dimensions(), (72, 40));
    assert_eq!(history.preview(&id)?.dimensions(), (480, 270));
    let (project, recovered) = history.load_with_recovery(&id)?;
    assert!(!recovered);
    assert_eq!(project.scale, 2.);
    assert_eq!(history.image(&id)?, capture.image);
    assert_eq!(entry.time_ago(), "just now");
    Ok(())
}

#[test]
fn edits_require_flattened_pixels_and_corrupt_sidecars_hide_the_original() -> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let mut image = edited();
    let id = history.save(&image, None, 10, true)?;
    assert_eq!(history.image(&id)?, shot(0).image);
    let restored = history.load(&id.to_uppercase())?;
    assert_eq!(restored.image, image.image);
    assert_eq!(restored.annotations, image.annotations);
    assert_eq!(restored.edit, image.edit);
    assert_eq!(restored.flattened, image.flattened);
    let path = history.path(&id)?;
    let json = path.with_file_name("annotations.json");
    fs::write(&json, "[{\"tool\":9999}]")?;
    let (fallback, recovered) = history.load_with_recovery(&id)?;
    assert!(recovered);
    assert!(!fallback.has_edits());
    assert_eq!(fallback.image, shot(0).image);
    fs::remove_file(json)?;
    assert!(history.load_with_recovery(&id)?.1);
    assert_eq!(history.load(&id)?.image, shot(0).image);
    image.flattened = None;
    assert!(history.save(&image, Some(&id), 10, true).is_err());
    assert_eq!(history.image(&id)?, shot(0).image);
    Ok(())
}

#[test]
fn damaged_history_preview_preserves_editable_layers_but_never_substitutes_raw_for_sharing()
-> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let original = edited();
    let id = history.save(&original, None, 10, true)?;
    let path = history.path(&id)?;
    fs::write(&path, b"incomplete preview")?;
    let (project, recovered) = history.load_with_recovery(&id)?;
    assert!(!recovered);
    assert!(project.flattened.is_none());
    assert_eq!(project.image, original.image);
    assert_eq!(project.annotations, original.annotations);
    assert_eq!(project.edit, original.edit);
    assert!(history.image(&id).is_err());
    fs::write(path.with_file_name("edit.json"), b"{")?;
    assert!(history.load_with_recovery(&id).is_err());
    Ok(())
}

#[test]
fn wpf_flat_history_retains_editable_sidecars_and_flags_unreadable_layers() -> Result<()> {
    let dir = tempdir()?;
    let id = Uuid::new_v4().to_string();
    let root = dir.path();
    let layer_file = root.join(format!("{id}_annotations.json"));
    let index = serde_json::to_vec(&json!([{
        "id": id, "timestamp": "2025-03-12T14:33:10+03:00", "hasAnnotations": true
    }]))?;
    fs::write(root.join("index.json"), &index)?;
    shot(0).image.save(root.join(format!("{id}.png")))?;
    shot(23).image.save(root.join(format!("{id}_raw.png")))?;
    let mut source = edited();
    source.edit["futureSetting"] = json!({"mode": 12});
    fs::write(&layer_file, serde_json::to_vec(&source.annotations)?)?;
    fs::write(
        root.join(format!("{id}_edit.json")),
        serde_json::to_vec(&source.edit)?,
    )?;
    let history = History::open(root)?;
    let (project, recovered) = history.load_with_recovery(&id)?;
    assert!(!recovered);
    assert_eq!(project.image, source.image);
    assert_eq!(project.annotations, source.annotations);
    assert_eq!(project.edit, source.edit);
    assert_eq!(project.flattened, source.flattened);
    fs::write(&layer_file, br#"[{"tool":999}]"#)?;
    let (copy, recovered) = history.load_with_recovery(&id)?;
    assert!(recovered);
    assert_eq!(copy.image, shot(0).image);
    assert!(!copy.has_edits());
    assert_eq!(fs::read(root.join("index.json"))?, index);
    Ok(())
}

#[test]
fn changing_retention_uses_original_or_last_edit_dates() -> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let first = history.save(&shot(1), None, 2, true)?;
    let previous = history.path(&first)?;
    let second = history.save(&shot(2), None, 2, true)?;
    history.save(&shot(3), Some(&first), 2, true)?;
    assert!(!previous.exists());
    assert_eq!(history.image(&first)?, shot(3).image);
    let entries = history.list(true)?;
    assert_eq!(entries[0].id, first);
    assert_eq!(entries[1].id, second);
    assert!(entries[0].last_edited_at.is_some());
    assert_eq!(history.list(false)?[0].id, second);
    let third = history.save(&shot(4), None, 2, false)?;
    assert!(!dir.path().join(&first).exists());
    assert!(history.save(&shot(5), Some(&first), 2, true).is_err());
    assert_eq!(history.list(false)?[0].id, third);
    history.remove(&second.to_uppercase())?;
    assert!(!dir.path().join(second).exists());
    assert!(history.save(&shot(6), None, 0, true).is_err());
    history.prune(0, true)?;
    assert!(history.list(true)?.is_empty());
    assert!(dir.path().join("index.json").is_file());
    assert!(!dir.path().join(third).exists());
    Ok(())
}

#[test]
fn reads_legacy_rows_and_migrates_only_after_editing() -> Result<()> {
    let dir = tempdir()?;
    let id = Uuid::new_v4().to_string();
    let legacy = dir.path().join(format!("{id}.png"));
    RgbaImage::from_pixel(1024, 512, Rgba([220, 180, 100, 255])).save(&legacy)?;
    let json = dir.path().join("index.json");
    let original =
        serde_json::to_vec(&json!([{"id":id, "timestamp":700123456, "futureField":true}]))?;
    fs::write(&json, &original)?;
    let history = History::open(dir.path())?;
    let entries = history.list(true)?;
    assert_eq!(entries[0].timestamp.timestamp(), 978_307_200 + 700_123_456);
    assert!(entries[0].revision.is_none());
    assert_eq!(history.preview(&id)?.dimensions(), (480, 240));
    assert_eq!(history.path(&id)?, legacy);
    assert_eq!(fs::read(&json)?, original);
    history.save(&shot(71), Some(&id), 10, true)?;
    assert_eq!(history.list(true)?[0].timestamp, entries[0].timestamp);
    assert!(!legacy.exists());
    assert_eq!(history.load(&id)?.image, shot(71).image);
    let published: Value = serde_json::from_slice(&fs::read(&json)?)?;
    assert_eq!(published[0]["futureField"], true);
    Ok(())
}

#[test]
fn cached_preview_tracks_other_handles_and_missing_files() -> Result<()> {
    let directory = tempdir()?;
    let first = History::open(directory.path())?;
    let second = History::open(directory.path())?;
    let id = first.save(&shot(1), None, 10, true)?;
    assert_eq!(first.preview(&id)?, shot(1).image);
    second.save(&shot(2), Some(&id), 10, true)?;
    assert_eq!(first.preview(&id)?, shot(2).image);
    // Losing a derived cache is harmless. Losing the original rendered file
    // makes that revision unavailable even if a thumbnail still exists.
    let path = first.path(&id)?;
    fs::remove_file(path.with_file_name("preview.png"))?;
    assert_eq!(first.preview(&id)?, shot(2).image);
    fs::remove_file(path)?;
    assert!(first.thumbnail(&id).is_err());
    assert!(first.list(true)?.is_empty());
    Ok(())
}

#[test]
fn invalid_rows_are_never_paths_and_a_broken_index_is_backed_up() -> Result<()> {
    let dir = tempdir()?;
    let id = Uuid::new_v4().to_string();
    let bad = Uuid::new_v4().to_string();
    let missing = Uuid::new_v4().to_string();
    shot(5).image.save(dir.path().join(format!("{id}.png")))?;
    let invalid_path = dir.path().join(format!("{bad}.png"));
    shot(8).image.save(&invalid_path)?;
    let path = dir.path().join("index.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!([
            {"id":id,"timestamp":"invalid","pixelWidth":-5},
            {"id":id.to_uppercase()}, {"id":"bad UUID"}, {"id":bad,"revision":"../../cannot-escape"},
            {"id":missing}, {"id":Uuid::new_v4().to_string(), "fileExtension":"png/../../others"}, false
        ]))?,
    )?;
    let history = History::open(dir.path())?;
    let entries = history.list(true)?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert_eq!(entries[0].timestamp.timestamp(), 0);
    assert_eq!(entries[0].width, 0);
    assert!(history.path(&bad).is_err());
    assert!(history.path("../index.json").is_err());
    history.remove(&id)?;
    assert!(history.list(true)?.is_empty());
    assert!(invalid_path.is_file());
    fs::write(&path, "[{broken")?;
    let history = History::open(dir.path())?;
    assert!(history.recovered_index());
    assert!(history.list(true)?.is_empty());
    let new = history.save(&shot(41), None, 10, true)?;
    assert_eq!(history.image(&new)?, shot(41).image);
    assert!(invalid_path.is_file());
    assert_eq!(
        fs::read(dir.path().join("index.json.corrupt"))?,
        b"[{broken"
    );
    assert!(!History::open(dir.path())?.recovered_index());
    Ok(())
}

#[test]
fn a_complete_index_only_sweeps_old_unreferenced_caches() -> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let known = history.save(&shot(50), None, 10, true)?;
    let orphan = Uuid::new_v4().to_string();
    let keep = [
        format!("{known}_thumb.png"),
        format!("{orphan}.png"),
        format!("{orphan}_raw.png"),
        format!("{orphan}_edit.json"),
        "bad_thumb.png".to_owned(),
    ];
    let remove = [
        format!("{orphan}_thumb.png"),
        format!("{orphan}_preview.png"),
    ];
    for name in keep.iter().chain(&remove) {
        let file = fs::File::create_new(dir.path().join(name))?;
        file.set_modified(SystemTime::now() - Duration::from_secs(48 * 3600))?;
    }
    let recent = dir.path().join(format!("{}_preview.png", Uuid::new_v4()));
    fs::write(&recent, b"new")?;
    assert_eq!(history.sweep()?, 2);
    assert!(recent.is_file());
    assert!(keep.iter().all(|s| dir.path().join(s).is_file()));
    assert!(remove.iter().all(|s| !dir.path().join(s).exists()));
    Ok(())
}

#[test]
fn simultaneous_writers_publish_all_rows_and_preserve_foreign_files() -> Result<()> {
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let mut workers = Vec::new();
    for i in 0..10 {
        let history = if i % 2 == 0 {
            history.clone()
        } else {
            History::open(dir.path())?
        };
        workers.push(std::thread::spawn(move || {
            history.save(&shot(i), None, usize::MAX, true)
        }));
    }
    let ids = workers
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect::<Result<HashSet<_>>>()?;
    let entries = history.list(true)?;
    assert_eq!(entries.len(), 10);
    assert!(entries.iter().all(|entry| ids.contains(&entry.id)));
    let keep = history.path(&entries[0].id)?.with_file_name("note.txt");
    fs::write(&keep, b"unrelated")?;
    history.clear()?;
    assert!(history.list(true)?.is_empty());
    assert_eq!(fs::read(keep)?, b"unrelated");
    Ok(())
}

#[cfg(windows)]
#[test]
fn locked_index_rolls_back_update_and_deletion() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempdir()?;
    let history = History::open(dir.path())?;
    let id = history.save(&edited(), None, 10, true)?;
    let old = history.path(&id)?;
    let index = dir.path().join("index.json");
    let index_data = fs::read(&index)?;
    // FILE_SHARE_READ allows the transaction to stage its full revision, but
    // denies the final rename, simulating a failed publication on Windows.
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&index)?;
    assert!(history.save(&shot(3), Some(&id), 10, true).is_err());
    assert!(history.remove(&id).is_err());
    assert_eq!(fs::read(&index)?, index_data);
    assert_eq!(history.path(&id)?, old);
    assert_eq!(history.image(&id)?, shot(0).image);
    assert_eq!(fs::read_dir(dir.path().join(&id))?.count(), 1);
    drop(file);
    history.remove(&id)?;
    assert!(!old.exists());
    Ok(())
}
