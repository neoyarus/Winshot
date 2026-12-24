//! The on-disk index is the commit point. A new immutable UUID revision is
//! fully written and flushed before the index can make it visible. Only then
//! may the replaced revision's known files be removed.

use crate::files::{check_dir, create_subdirs, is_link, read_file, replace};
use crate::imaging::{MAX_BYTES, decode_png, encode_png, thumbnail};
use crate::project::read_edits;
use crate::{Project, bounded_json, load_image, load_image_with_scale};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, Local, SecondsFormat, Utc};
use image::RgbaImage;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

const MAX_INDEX_BYTES: u64 = 32 * 1024 * 1024;
const CORRUPT_INDEX: &str = "index.json.corrupt";
const SIDECARS: [&str; 5] = [
    "thumb.png",
    "preview.png",
    "raw.png",
    "annotations.json",
    "edit.json",
];

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub revision: Option<String>,
    pub file_extension: String,
    pub timestamp: DateTime<Utc>,
    pub last_edited_at: Option<DateTime<Utc>>,
    pub width: u32,
    pub height: u32,
    /// Also true for a capture with editable effects alone.
    pub has_annotations: bool,
    // Preserve unrecognized fields when another version wrote the index.
    row: Value,
}

fn valid_id(text: &str) -> bool {
    text.len() == 36 && Uuid::try_parse(text).is_ok()
}

fn date(value: &Value) -> Option<DateTime<Utc>> {
    let date = match value {
        Value::String(s) => DateTime::parse_from_rfc3339(s).ok()?.to_utc(),
        // Swift Codable encoded seconds relative to 2001-01-01 00:00:00 UTC.
        Value::Number(n) => {
            let micros = ((n.as_f64()? + 978_307_200.) * 1_000_000.).round();
            DateTime::from_timestamp_micros(micros as i64)?
        }
        _ => return None,
    };
    (1..=9999).contains(&date.year()).then_some(date)
}

impl Entry {
    fn parse(row: &Value) -> Option<Self> {
        let id = row["id"].as_str()?;
        let ext = row["fileExtension"].as_str().unwrap_or("png");
        if !valid_id(id)
            || !matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "heic" | "webp" | "gif" | "tif" | "tiff" | "avif"
            )
        {
            return None;
        }
        let revision = match &row["revision"] {
            Value::Null => None,
            Value::String(s) if valid_id(s) => Some(s.clone()),
            // A malformed revision must never be interpreted as a legacy entry.
            _ => return None,
        };
        let dimension =
            |v: &Value| v.as_u64().filter(|n| *n <= i32::MAX as u64).unwrap_or(0) as u32;
        Some(Self {
            id: id.to_owned(),
            file_extension: ext.to_owned(),
            revision,
            timestamp: date(&row["timestamp"]).unwrap_or(DateTime::UNIX_EPOCH),
            last_edited_at: date(&row["lastEditedAt"]),
            width: dimension(&row["pixelWidth"]),
            height: dimension(&row["pixelHeight"]),
            has_annotations: row["hasAnnotations"] == true,
            row: row.clone(),
        })
    }

    pub fn time_ago(&self) -> String {
        if !(1..=4000).contains(&self.timestamp.year()) {
            return "-".into();
        }
        match (Utc::now() - self.timestamp).num_seconds() {
            ..5 => "just now".into(),
            n @ 5..60 => format!("{n}s ago"),
            n @ 60..3600 => format!("{}m ago", n / 60),
            n @ 3600..86400 => format!("{}h ago", n / 3600),
            _ => self
                .timestamp
                .with_timezone(&Local)
                .format("%b %-d, %H:%M")
                .to_string(),
        }
    }

    fn matches(&self, id: &str) -> bool {
        self.id.eq_ignore_ascii_case(id)
    }

    fn folder(&self, root: &Path) -> PathBuf {
        match &self.revision {
            Some(revision) => root.join(&self.id).join(revision),
            None => root.to_owned(),
        }
    }

    fn file(&self, root: &Path, sidecar: Option<&'static str>) -> PathBuf {
        let folder = self.folder(root);
        let basename = if self.revision.is_some() {
            "image"
        } else {
            &self.id
        };
        match sidecar {
            None => folder.join(format!("{basename}.{}", self.file_extension)),
            Some(name) if self.revision.is_some() => folder.join(name),
            Some(name) => folder.join(format!("{}_{name}", self.id)),
        }
    }

    fn check_folder(&self, root: &Path) -> Result<()> {
        if self.revision.is_some() {
            check_dir(&root.join(&self.id))?;
            check_dir(&self.folder(root))?;
        }
        Ok(())
    }

    fn exists(&self, root: &Path) -> bool {
        self.check_folder(root).is_ok() && regular(&self.file(root, None)).unwrap_or(false)
    }

    fn cleanup(&self, root: &Path) {
        if self.check_folder(root).is_err() {
            return;
        }
        for name in std::iter::once(None).chain(SIDECARS.map(Some)) {
            let path = self.file(root, name);
            if regular(&path).unwrap_or(false) {
                let _ = fs::remove_file(path);
            }
        }
        if self.revision.is_some() {
            // Never recursively delete arbitrary contents of a revision.
            let _ = fs::remove_dir(self.folder(root));
            let _ = fs::remove_dir(root.join(&self.id));
        }
    }
}

/// Missing is distinct from an inaccessible file or reparse point, especially
/// for optional redaction sidecars.
fn regular(path: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        metadata.is_file() && !is_link(&metadata),
        "Invalid history path: {}",
        path.display()
    );
    Ok(true)
}

fn optional(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    regular(path)?.then(|| read_file(path, limit)).transpose()
}

#[derive(Debug, Default)]
struct Index {
    entries: Vec<Entry>,
    original: Option<Vec<u8>>,
    // Preserve entries whose files are offline or whose schema is newer. Do
    // not touch their files and do not sweep caches from an incomplete index.
    unrecognized: Vec<Value>,
    duplicates: bool,
}

impl Index {
    fn read(root: &Path) -> Result<Self> {
        Self::parse(root, optional(&root.join("index.json"), MAX_INDEX_BYTES)?)
    }

    fn parse(root: &Path, bytes: Option<Vec<u8>>) -> Result<Self> {
        let Some(bytes) = bytes else {
            return Ok(Self::default());
        };
        let rows = Self::rows(&bytes)?;
        let mut index = Self {
            original: Some(bytes),
            ..Default::default()
        };
        let mut seen = HashSet::new();
        for row in rows {
            match Entry::parse(&row) {
                Some(entry) if entry.exists(root) => {
                    if seen.insert(entry.id.to_ascii_lowercase()) {
                        index.entries.push(entry);
                    } else {
                        index.duplicates = true;
                    }
                }
                _ => index.unrecognized.push(row),
            }
        }
        Ok(index)
    }

    fn rows(bytes: &[u8]) -> Result<Vec<Value>> {
        match bounded_json::parse(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))? {
            Value::Array(rows) => Ok(rows),
            _ => anyhow::bail!("Expected a list of screenshot history entries."),
        }
    }

    fn sort(&mut self, by_edit: bool) {
        self.entries.sort_by_key(|entry| {
            Reverse(if by_edit {
                entry.last_edited_at.unwrap_or(entry.timestamp)
            } else {
                entry.timestamp
            })
        });
    }

    fn find(&self, id: &str) -> Result<&Entry> {
        self.entries
            .iter()
            .find(|e| e.matches(id))
            .context("The history entry no longer exists.")
    }

    fn publish(&self, root: &Path) -> Result<()> {
        let path = root.join("index.json");
        let rows: Vec<_> = self
            .entries
            .iter()
            .map(|e| &e.row)
            .chain(&self.unrecognized)
            .collect();
        bounded_json::check_rows(&rows)?;
        let bytes = serde_json::to_vec(&rows)?;
        ensure!(
            bytes.len() as u64 <= MAX_INDEX_BYTES,
            "The history index is too large."
        );
        replace(&path, |output| {
            output.write_all(&bytes)?;
            // Older Winshot builds do not take our lock. Fail a stale write
            // if another process replaced the index while a revision encoded.
            ensure!(
                optional(&path, MAX_INDEX_BYTES)? == self.original,
                "History changed during the save. Please retry."
            );
            Ok(())
        })
    }
}

/// A cloneable history handle. Readers see the last published index. Only
/// metadata is cached, never pixels or unsaved captures.
#[derive(Clone, Debug)]
pub struct History {
    root: PathBuf,
    snapshot: Arc<Mutex<Option<Index>>>,
    recovered: bool,
}

impl History {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        fs::create_dir_all(dir.as_ref())?;
        let mut history = Self {
            root: std::path::absolute(dir)?,
            snapshot: Arc::default(),
            recovered: false,
        };
        history.recovered = history.recover_index().unwrap_or(false);
        // Sweeping is best effort and confined to known, unreferenced caches.
        let _ = history.sweep();
        Ok(history)
    }

    pub fn recovered_index(&self) -> bool {
        self.recovered
    }

    fn recover_index(&self) -> Result<bool> {
        let _lock = self.lock(true)?;
        let path = self.root.join("index.json");
        let Some(bytes) = optional(&path, MAX_INDEX_BYTES)? else {
            return Ok(false);
        };
        if Index::rows(&bytes).is_ok() {
            return Ok(false);
        }
        let backup = self.root.join(CORRUPT_INDEX);
        let backup = if regular(&backup)? {
            self.root
                .join(format!("index.{}.json.corrupt", Uuid::new_v4()))
        } else {
            backup
        };
        replace(&backup, |file| Ok(file.write_all(&bytes)?))?;
        Index {
            original: Some(bytes),
            ..Index::default()
        }
        .publish(&self.root)?;
        Ok(true)
    }

    fn lock(&self, exclusive: bool) -> Result<File> {
        let path = self.root.join(".winshot.lock");
        regular(&path)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if exclusive {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    }

    /// Most recent first. With by_edit enabled an edited capture moves to the top.
    pub fn list(&self, by_edit: bool) -> Result<Vec<Entry>> {
        // The index is atomically replaced. Reading its metadata does not need
        // to wait for an in-progress full-resolution image encode.
        let mut index = Index::read(&self.root)?;
        index.sort(by_edit);
        let entries = index.entries.clone();
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Some(index);
        Ok(entries)
    }

    /// A panel can request dozens of thumbnails. Re-scan all the revision
    /// folders only if the index bytes changed, and always check the selected
    /// entry itself in case its files were moved or replaced.
    fn current(&self, id: &str) -> Result<Entry> {
        let bytes = optional(&self.root.join("index.json"), MAX_INDEX_BYTES)?;
        let mut cache = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if cache.as_ref().is_none_or(|c| c.original != bytes) {
            *cache = Some(Index::parse(&self.root, bytes)?);
        }
        let entry = cache.as_ref().unwrap().find(id)?.clone();
        drop(cache);
        ensure!(
            entry.exists(&self.root),
            "The history entry no longer exists."
        );
        Ok(entry)
    }

    pub fn path(&self, id: &str) -> Result<PathBuf> {
        let _lock = self.lock(false)?;
        Ok(self.current(id)?.file(&self.root, None))
    }

    /// Return flattened pixels for copying or sharing.
    pub fn image(&self, id: &str) -> Result<RgbaImage> {
        self.image_with_scale(id).map(|(pixels, _)| pixels)
    }

    /// Read only the composite. Copying, previewing and rotating do not need
    /// the raw image or potentially large editable sidecars.
    pub fn image_with_scale(&self, id: &str) -> Result<(RgbaImage, f32)> {
        let _lock = self.lock(false)?;
        load_image_with_scale(self.current(id)?.file(&self.root, None))
    }

    /// Menu previews can be streamed from one immutable index snapshot. A
    /// missing or oversized cache entry never causes a full capture decode.
    pub fn menu_previews(
        &self,
        by_edit: bool,
    ) -> Result<impl Iterator<Item = (Entry, Option<RgbaImage>)> + '_> {
        let entries = self.list(by_edit)?;
        Ok(entries.into_iter().map(|entry| {
            let path = entry.file(&self.root, Some("thumb.png"));
            let cached = || -> Result<RgbaImage> {
                entry.check_folder(&self.root)?;
                ensure!(regular(&path)?, "Missing history thumbnail");
                let bytes = read_file(&path, 1024 * 1024)?;
                let (image, _) = crate::imaging::decode_png_bounded(&bytes, 512 * 512)?;
                Ok(image)
            };
            let thumbnail = cached().ok();
            (entry, thumbnail)
        }))
    }

    pub fn thumbnail(&self, id: &str) -> Result<RgbaImage> {
        self.cache(id, "thumb.png", 72)
    }

    pub fn preview(&self, id: &str) -> Result<RgbaImage> {
        self.cache(id, "preview.png", 480)
    }

    fn cache(&self, id: &str, name: &'static str, size: u32) -> Result<RgbaImage> {
        let _lock = self.lock(false)?;
        let entry = self.current(id)?;
        let cached = entry.file(&self.root, Some(name));
        let image = if regular(&cached).unwrap_or(false)
            && let Ok(pixels) = load_image(&cached)
        {
            pixels
        } else {
            load_image(entry.file(&self.root, None))?
        };
        if image.width().max(image.height()) <= size {
            return Ok(image);
        }
        Ok(thumbnail(&image, size)?.into_owned())
    }

    /// Reopen editable history, falling back to the previously rendered pixels
    /// if an expected layer, effect or raw image is missing or damaged.
    pub fn load(&self, id: &str) -> Result<Project> {
        self.load_with_recovery(id).map(|(project, _)| project)
    }

    /// A true flag means that only the rendered pixels could be recovered.
    /// Detach the history ID before editing that copy to preserve the original.
    pub fn load_with_recovery(&self, id: &str) -> Result<(Project, bool)> {
        let _lock = self.lock(false)?;
        let entry = self.current(id)?;
        let path = entry.file(&self.root, None);
        let rendered = if entry.file_extension.eq_ignore_ascii_case("png") {
            read_file(&path, MAX_BYTES).and_then(|bytes| decode_png(&bytes))
        } else {
            load_image_with_scale(&path)
        };
        if entry.has_annotations
            && let Ok(mut project) = self.read_editable(&entry)
        {
            project.flattened = rendered.ok().map(|(image, _)| image);
            return Ok((project, false));
        }
        let (flattened, scale) = rendered?;
        Ok((
            Project {
                scale,
                ..Project::new(flattened)
            },
            entry.has_annotations,
        ))
    }

    fn read_editable(&self, entry: &Entry) -> Result<Project> {
        let read = |name| optional(&entry.file(&self.root, Some(name)), MAX_BYTES);
        let (image, scale) = decode_png(&read("raw.png")?.context("Missing raw pixels.")?)?;
        let layers = read("annotations.json")?;
        let state = read("edit.json")?;
        ensure!(
            layers.is_some() || state.is_some(),
            "Missing history edits."
        );
        let (annotations, edit) = read_edits(layers.as_deref(), state.as_deref())?;
        let has_layers = annotations.as_array().is_some_and(|a| !a.is_empty());
        ensure!(
            has_layers || entry.row["hasLayers"] != true,
            "Missing history layers."
        );
        ensure!(
            !edit.is_null() || entry.row["hasEditState"] != true,
            "Missing history effects."
        );
        ensure!(has_layers || !edit.is_null(), "Empty history edits.");
        Ok(Project {
            image,
            scale,
            annotations,
            edit,
            flattened: None,
        })
    }

    /// Add a capture or replace the supplied ID's current revision. A revision
    /// containing edits must have a flattened image for previews and sharing.
    /// Use usize::MAX for unlimited retention.
    pub fn save(
        &self,
        project: &Project,
        id: Option<&str>,
        limit: usize,
        by_edit: bool,
    ) -> Result<String> {
        ensure!(limit > 0, "Screenshot history is disabled.");
        ensure!(
            project.flattened.is_some() || !project.has_edits(),
            "Edited history requires flattened pixels."
        );
        let _lock = self.lock(true)?;
        let mut index = Index::read(&self.root)?;
        let mut obsolete = Vec::new();
        let mut row = if let Some(id) = id {
            let pos = index
                .entries
                .iter()
                .position(|e| e.matches(id))
                .context("The history entry no longer exists.")?;
            let previous = index.entries.remove(pos);
            let mut row = previous.row.clone();
            row["lastEditedAt"] = json!(Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true));
            obsolete.push(previous);
            row
        } else {
            json!({
                "id": Uuid::new_v4().to_string(),
                "timestamp": Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
            })
        };
        let edits = project.sidecars()?;
        let pixels = project.composite();
        row["revision"] = json!(Uuid::new_v4().to_string());
        row["fileExtension"] = json!("png");
        row["pixelWidth"] = json!(pixels.width());
        row["pixelHeight"] = json!(pixels.height());
        row["hasAnnotations"] = json!(project.has_edits());
        row["hasLayers"] = json!(edits.annotations.is_some());
        row["hasEditState"] = json!(edits.edit.is_some());
        let entry = Entry::parse(&row).context("Cannot create history record.")?;
        // Newest wins if the clock has insufficient resolution to order two saves.
        index.entries.insert(0, entry.clone());
        index.sort(by_edit);
        if index.entries.len() > limit {
            obsolete.extend(index.entries.split_off(limit));
        }
        ensure!(
            index.find(&entry.id).is_ok(),
            "This capture falls outside the history limit."
        );
        create_subdirs(&self.root, Path::new(&entry.id))?;
        // Exclusive creation prevents a UUID collision from claiming existing files.
        fs::create_dir(entry.folder(&self.root))?;
        let write = |name, data: &[u8]| -> Result<()> {
            ensure!(
                data.len() as u64 <= MAX_BYTES,
                "The capture is too large for history."
            );
            let mut file = File::create_new(entry.file(&self.root, name))?;
            file.write_all(data)?;
            file.sync_all()?;
            Ok(())
        };
        let commit = (|| -> Result<()> {
            write(None, &encode_png(pixels, project.scale, None)?)?;
            let preview = thumbnail(pixels, 480)?;
            write(Some("preview.png"), &encode_png(&preview, 2., None)?)?;
            let thumb = thumbnail(&preview, 72)?;
            write(Some("thumb.png"), &encode_png(&thumb, 2., None)?)?;
            if project.has_edits() {
                write(
                    Some("raw.png"),
                    &encode_png(&project.image, project.scale, None)?,
                )?;
                if let Some(data) = edits.annotations {
                    write(Some("annotations.json"), &data)?;
                }
                if let Some(data) = edits.edit {
                    write(Some("edit.json"), &data)?;
                }
            }
            index.publish(&self.root)
        })();
        if let Err(error) = commit {
            entry.cleanup(&self.root);
            return Err(error);
        }
        for old in obsolete {
            old.cleanup(&self.root);
        }
        Ok(entry.id)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.mutate(|index| {
            let pos = index
                .entries
                .iter()
                .position(|e| e.matches(id))
                .context("The history entry no longer exists.")?;
            Ok(vec![index.entries.remove(pos)])
        })
    }

    pub fn clear(&self) -> Result<()> {
        self.prune(0, false)
    }

    pub fn prune(&self, limit: usize, by_edit: bool) -> Result<()> {
        self.mutate(|index| {
            index.sort(by_edit);
            Ok(index.entries.split_off(index.entries.len().min(limit)))
        })
    }

    fn mutate(&self, change: impl FnOnce(&mut Index) -> Result<Vec<Entry>>) -> Result<()> {
        let _lock = self.lock(true)?;
        let mut index = Index::read(&self.root)?;
        let obsolete = change(&mut index)?;
        index.publish(&self.root)?;
        for old in obsolete {
            old.cleanup(&self.root);
        }
        Ok(())
    }

    /// Remove only old orphaned legacy thumbnails and previews. Never infer
    /// that unindexed captures, raw files or unfamiliar revisions are disposable.
    pub fn sweep(&self) -> Result<usize> {
        let _lock = self.lock(true)?;
        // A recovered index cannot establish which old previews belong to captures.
        if regular(&self.root.join(CORRUPT_INDEX))? {
            return Ok(0);
        }
        let index = Index::read(&self.root)?;
        if index.original.is_none() || !index.unrecognized.is_empty() || index.duplicates {
            return Ok(0);
        }
        let known: HashSet<_> = index
            .entries
            .iter()
            .map(|e| e.id.to_ascii_lowercase())
            .collect();
        let cutoff = SystemTime::now() - Duration::from_secs(24 * 60 * 60);
        let mut removed = 0;
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name
                .strip_suffix("_thumb.png")
                .or_else(|| name.strip_suffix("_preview.png"))
            else {
                continue;
            };
            if !valid_id(id) || known.contains(&id.to_ascii_lowercase()) {
                continue;
            }
            let meta = fs::symlink_metadata(item.path())?;
            if meta.is_file() && !is_link(&meta) && meta.modified()? < cutoff {
                fs::remove_file(item.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}
