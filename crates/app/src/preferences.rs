use crate::action::{Action, Chord};
use anyhow::{Context, Result, ensure};
use base64::engine::general_purpose::STANDARD;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    env, fs,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;
use winshot_resources::tr;

#[derive(Clone, Debug)]
pub struct Paths {
    pub settings: PathBuf,
    pub data: PathBuf,
    pub pictures: PathBuf,
}

impl Paths {
    pub fn for_user() -> Result<Self> {
        let folder = |var: &str| {
            env::var_os(var)
                .map(PathBuf::from)
                .with_context(|| format!("{var} is unavailable"))
        };
        Ok(Self {
            settings: folder("APPDATA")?.join("Winshot/settings.json"),
            data: folder("LOCALAPPDATA")?.join("Winshot"),
            pictures: crate::platform::pictures()
                .unwrap_or(folder("USERPROFILE")?.join("Pictures")),
        })
    }

    pub fn isolated(base: &Path) -> Self {
        Self {
            settings: base.join("settings.json"),
            data: base.join("Data"),
            pictures: base.join("Pictures"),
        }
    }

    pub fn save_dir(&self, prefs: &Prefs) -> PathBuf {
        prefs
            .path("saveDirectory")
            .unwrap_or_else(|| self.pictures.clone())
    }
    pub fn recordings(&self, prefs: &Prefs) -> PathBuf {
        prefs
            .path("recordingSaveDirectory")
            .or_else(|| prefs.path("saveDirectory"))
            .unwrap_or_else(|| self.data.join("Recordings"))
    }
}

// The local file may contain a base64-encoded custom background up to 64 MiB.
// Portable backups omit large binary values and retain their smaller input cap.
const LOCAL_LIMIT: u64 = 128 * 1024 * 1024;
const BACKUP_LIMIT: u64 = 16 * 1024 * 1024;
const BINARY_EXPORT_LIMIT: u64 = 2 * 1024 * 1024;

fn read_json<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<T> {
    let data = fs::File::open(path)?;
    let size = data.metadata()?.len();
    ensure!(size <= limit, "Settings file is too large");
    let mut bytes = Vec::with_capacity(size as usize);
    data.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Settings file is too large");
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}

fn read_map(path: &Path, limit: u64) -> Result<Map<String, Value>> {
    read_json(path, limit)
}

pub fn write_json(path: &Path, data: &impl Serialize) -> Result<()> {
    write_json_limited(path, data, LOCAL_LIMIT)
}

fn write_json_limited(path: &Path, data: &impl Serialize, limit: u64) -> Result<()> {
    let parent = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, data)?;
        writer.flush()?;
    }
    // Never replace a good file with one the corresponding reader rejects.
    ensure!(
        file.as_file().metadata()?.len() <= limit,
        "Settings file is too large"
    );
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

/// Retain unrecognized values from earlier versions, including localized tool
/// preferences. A bad field must not invalidate unrelated settings.
/// The tray, delayed save and editor snapshot often all hold the same data.
/// Share immutable snapshots, including the potentially large background.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs(Arc<Value>);

impl Default for Prefs {
    fn default() -> Self {
        Self(Arc::new(Value::Object(Map::new())))
    }
}

impl Prefs {
    pub fn as_json(&self) -> &Value {
        &self.0
    }
    #[cfg(test)]
    pub fn json(&self) -> Value {
        self.as_json().clone()
    }
    fn fields_mut(&mut self) -> &mut Map<String, Value> {
        Arc::make_mut(&mut self.0)
            .as_object_mut()
            .expect("preferences are a JSON object")
    }
    pub fn object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.0.get(key)?.as_object()
    }
    pub fn merge(&mut self, data: impl Serialize) {
        if let Ok(Value::Object(fields)) = serde_json::to_value(data)
            && fields
                .iter()
                .any(|(key, value)| self.0.get(key) != Some(value))
        {
            self.fields_mut().extend(fields);
        }
    }
    pub fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        read_json::<Value>(path, LOCAL_LIMIT)
            .map(|value| {
                if value.is_object() {
                    Self(Arc::new(value))
                } else {
                    Self::default()
                }
            })
            .with_context(|| format!("Could not read {}", path.display()))
    }
    pub fn recover(path: &Path, error: &anyhow::Error) -> Self {
        crate::diagnostics::error("Defaults: failed to read settings, starting fresh", error);
        if let Err(error) = fs::copy(path, path.with_extension("json.corrupt")) {
            crate::diagnostics::error("Defaults: failed to back up settings", &error.into());
        }
        Self::default()
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        write_json(path, self.as_json())
    }
    pub fn set(&mut self, k: &str, value: impl Serialize) {
        if let Ok(v) = serde_json::to_value(value) {
            if v.is_null() {
                self.remove(k);
            } else if self.0.get(k) != Some(&v) {
                self.fields_mut().insert(k.to_owned(), v);
            }
        }
    }
    pub fn remove(&mut self, k: &str) {
        if self.0.get(k).is_some() {
            self.fields_mut().remove(k);
        }
    }
    /// Do not register a second login item alongside an older installation.
    pub fn init_startup(&mut self, legacy: bool) {
        if self.0.get("rustLaunchAtLogin").is_none() {
            self.set(
                "rustLaunchAtLogin",
                !legacy && self.flag("launchAtLogin", true),
            );
        }
    }
    pub fn get<T: DeserializeOwned>(&self, k: &str) -> Option<T> {
        T::deserialize(self.0.get(k)?).ok()
    }
    pub fn text<'a>(&'a self, k: &str, fallback: &'a str) -> &'a str {
        self.0.get(k).and_then(Value::as_str).unwrap_or(fallback)
    }
    pub fn string(&self, k: &str, fallback: &str) -> String {
        self.text(k, fallback).to_owned()
    }
    pub fn path(&self, k: &str) -> Option<PathBuf> {
        let p = PathBuf::from(self.text(k, ""));
        p.is_absolute().then_some(p)
    }
    pub fn flag(&self, k: &str, fallback: bool) -> bool {
        match self.0.get(k) {
            Some(Value::Bool(v)) => *v,
            Some(Value::Number(v)) => v.as_f64().is_some_and(|n| n != 0.0),
            Some(Value::String(s)) => {
                matches!(s.to_ascii_lowercase().as_str(), "1" | "yes" | "true")
            }
            _ => fallback,
        }
    }
    pub fn num(&self, k: &str, fallback: f64) -> f64 {
        self.0
            .get(k)
            .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
            .filter(|d| d.is_finite())
            .unwrap_or(fallback)
    }
    pub fn int(&self, k: &str, fallback: i32) -> i32 {
        self.num(k, fallback as f64) as i32
    }
    pub fn limit(&self) -> usize {
        if self.flag("historyUnlimited", false) {
            usize::MAX
        } else {
            // The stepper stops at 50. Existing settings can retain more.
            self.int("historySize", 10).max(0) as usize
        }
    }
    pub fn by_edit(&self) -> bool {
        self.flag("historyOrderByLastEdit", true)
    }
    pub fn delay(&self) -> u32 {
        match self.int("captureDelaySeconds", 0) {
            v @ (3 | 5 | 10 | 30) => v as u32,
            _ => 0,
        }
    }
    pub fn language(&self) -> &str {
        match self.text("appLanguage", "") {
            "system" => "",
            s => s,
        }
    }
    pub fn menu_order(&self) -> Vec<Action> {
        let mut actions = vec![];
        for id in self
            .get::<Vec<String>>("captureMenuItemOrder")
            .unwrap_or_default()
        {
            if let Some(&a) = Action::CAPTURES.iter().find(|a| a.menu_key() == id)
                && !actions.contains(&a)
            {
                actions.push(a);
            }
        }
        for a in Action::CAPTURES {
            if !actions.contains(&a) {
                actions.push(a);
            }
        }
        actions
    }

    fn saved(&self, a: Action) -> Option<Vec<Chord>> {
        if self.flag(&format!("hotkeyDisabled_{}", a as u8), false) {
            return Some(vec![]);
        }
        let p = a.prefix();
        let code = self.int(&format!("{p}KeyCode"), 0);
        let mods = self.int(&format!("{p}Modifiers"), 0);
        if code == 0 && mods == 0 {
            return None;
        }
        let mut keys = vec![];
        let first = Chord::new(code.clamp(0, 255) as u8, (mods & 15) as u8);
        if !first.valid() {
            return Some(keys);
        }
        keys.push(first);
        if let Some(Value::Array(list)) = self.0.get(format!("{p}Additional")) {
            for item in list {
                if keys.len() == 4 {
                    break;
                }
                // WPF persisted integer fields and clamped the additional
                // shortcuts to the VK and modifier ranges before validation.
                let (Some(code), Some(mods)) =
                    (item["keyCode"].as_i64(), item["modifiers"].as_i64())
                else {
                    continue;
                };
                let key = Chord::new(code.clamp(0, 255) as u8, mods.clamp(0, 15) as u8);
                if key.valid() && !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        Some(keys)
    }
    pub fn bindings(&self) -> Vec<(Action, Vec<Chord>)> {
        // Explicit assignments outrank defaults, then the first slot wins.
        let slots = Action::BINDABLE.map(|a| (a, self.saved(a)));
        let taken: HashSet<Chord> = slots
            .iter()
            .filter_map(|(_, s)| s.as_ref())
            .flatten()
            .copied()
            .collect();
        let mut assigned = HashSet::new();
        slots
            .into_iter()
            .map(|(a, keys)| {
                let mut keys = keys.unwrap_or_else(|| {
                    a.defaults()
                        .into_iter()
                        .filter(|k| !taken.contains(k))
                        .collect()
                });
                keys.retain(|k| assigned.insert(*k));
                (a, keys)
            })
            .collect()
    }
    fn store_keys(&mut self, a: Action, keys: &[Chord]) {
        let disabled = format!("hotkeyDisabled_{}", a as u8);
        let p = a.prefix();
        for key in ["KeyCode", "Modifiers", "Additional"] {
            self.remove(&format!("{p}{key}"));
        }
        if let Some((first, rest)) = keys.split_first() {
            self.remove(&disabled);
            self.set(&format!("{p}KeyCode"), first.key_code);
            self.set(&format!("{p}Modifiers"), first.modifiers);
            if !rest.is_empty() {
                self.set(&format!("{p}Additional"), rest);
            }
        } else {
            self.set(&disabled, true);
        }
    }
    pub fn bind(&mut self, a: Action, keys: &[Chord]) {
        let mut all = HashSet::new();
        let keys: Vec<_> = keys
            .iter()
            .copied()
            .filter(|k| k.valid() && all.insert(*k))
            .take(4)
            .collect();
        for (other, mut list) in self.bindings() {
            if other == a {
                continue;
            }
            let old = list.len();
            list.retain(|key| !keys.contains(key));
            if old != list.len() {
                self.store_keys(other, &list);
            }
        }
        self.store_keys(a, &keys);
    }
    pub fn reset_keys(&mut self, a: Action) {
        self.bind(a, &a.defaults());
        self.remove(&format!("hotkeyDisabled_{}", a as u8));
        for key in ["KeyCode", "Modifiers", "Additional"] {
            self.remove(&format!("{}{key}", a.prefix()));
        }
    }

    /// The Windows settings store uses plain base64 strings for binary data.
    /// Backups mark those values explicitly so other versions can restore them.
    pub fn export(&self, path: &Path) -> Result<Vec<String>> {
        let mut settings = Map::new();
        let mut skipped = vec![];
        for (key, value) in self.0.as_object().expect("preferences are a JSON object") {
            if !portable(key) || value.is_null() {
                continue;
            }
            let exported = if matches!(
                key.as_str(),
                "beautifyCustomBgImageData" | "videoTextLastUsedStyle" | "videoEditorLook"
            ) && let Some(encoded) = value.as_str()
                && let Some(size) = binary_size(encoded)
            {
                if size > BINARY_EXPORT_LIMIT {
                    skipped.push(key.clone());
                    continue;
                }
                json!({DATA_TAG: encoded})
            } else {
                value.clone()
            };
            settings.insert(key.clone(), exported);
        }
        if let Some(value) = self.0.get("rustLaunchAtLogin") {
            // Older Windows versions only understand the original key.
            settings.insert("launchAtLogin".into(), value.clone());
        }
        let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTime(&mut now) };
        let exported_at = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
        );
        write_json_limited(
            path,
            &json!({"type":"macshot-settings","schemaVersion":1,"appVersion":crate::host::VERSION,
                "exportedAt": exported_at, "settings":settings}),
            BACKUP_LIMIT,
        )?;
        Ok(skipped)
    }
    pub fn import(&mut self, backup: Backup) -> usize {
        let count = backup.0.len();
        let fields = self.fields_mut();
        fields.retain(|k, _| !portable(k));
        fields.extend(backup.0);
        count
    }
}

const DATA_TAG: &str = "__macshotData__";

fn binary_size(encoded: &str) -> Option<u64> {
    let mut reader = base64::read::DecoderReader::new(encoded.as_bytes(), &STANDARD);
    std::io::copy(&mut reader, &mut std::io::sink()).ok()
}

/// Import the exact data that was read before the confirmation, never reopen
/// a path that could now point to a different file.
pub struct Backup(Map<String, Value>);

impl Backup {
    pub fn load(path: &Path) -> Result<Self> {
        let invalid = || tr("This file is not a valid macshot settings file.");
        let mut data = read_map(path, BACKUP_LIMIT).with_context(invalid)?;
        ensure!(
            data.get("type").and_then(Value::as_str) == Some("macshot-settings"),
            invalid()
        );
        // Older backups predate schemaVersion.
        ensure!(
            data.get("schemaVersion")
                .is_none_or(|v| v.as_u64().is_some_and(|n| n <= 1)),
            tr(
                "This settings file was made by a newer version of macshot. Please update macshot first."
            )
        );
        let Some(Value::Object(mut settings)) = data.remove("settings") else {
            anyhow::bail!(tr("This settings file contains no settings."));
        };
        settings.retain(|k, _| portable(k));
        for value in settings.values_mut() {
            decode_data(value);
        }
        Ok(Self(settings))
    }
}

fn decode_data(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(decode_data),
        Value::Object(fields) => {
            if let Some(encoded) = fields.get(DATA_TAG).and_then(Value::as_str)
                && binary_size(encoded).is_some()
            {
                *value = Value::String(encoded.to_owned());
            } else {
                fields.values_mut().for_each(decode_data);
            }
        }
        _ => {}
    }
}

fn portable(k: &str) -> bool {
    let lower = k.to_ascii_lowercase();
    (k.starts_with(|c: char| c.is_ascii_lowercase()) || k == "SUEnableAutomaticChecks")
        && !k.starts_with("com.apple")
        && !k.starts_with("kCI")
        && !matches!(
            k,
            "saveDirectory"
                | "recordingSaveDirectory"
                | "lastSelectionRect"
                | "lastSelectionScreenFrame"
                | "preSelectionResolutionPresetKind"
                | "preSelectionResolutionPresetAspect"
                | "preSelectionResolutionPresetWidth"
                | "preSelectionResolutionPresetHeight"
                | "suppressMoveToApplications"
                | "useWindowTitleInFilename"
                | "relaunchHandoffPID"
                | "relaunchHandoffDate"
                | "shouldShowRSVPDataDetectors"
                | "selectedCameraDeviceUID"
                | "selectedMicDeviceUID"
                | "runAsAdministrator"
                | "rustAdminHelperEnabled"
                | "knownToolRawValues"
                | "knownActionTags"
                | "gdriveUserEmail"
                | "imgbbUploads"
                | "lastUpdateCheck"
                | "rustUpdateCheckTime"
                | "rustSkippedVersion"
                | "trayIconPromotedOnce"
                | "uploadConfig"
                | "rustUploadMigrated"
        )
        && ![
            "apikey",
            "secret",
            "token",
            "password",
            "credential",
            "bookmark",
            "s3",
            "accesskey",
            "elevated",
            "oauth",
            "uploadsettings",
        ]
        .iter()
        .any(|part| lower.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn preference_snapshots_are_shared_until_a_change() {
        let mut working = Prefs::default();
        working.set("appLanguage", "de");
        let saved = working.clone();
        working.set("appLanguage", "de");
        working.remove("unused");
        working.merge(json!({"appLanguage":"de"}));
        assert!(Arc::ptr_eq(&saved.0, &working.0));
        working.set("appLanguage", "en");
        assert_eq!(saved.language(), "de");
        assert_eq!(working.language(), "en");
    }

    #[test]
    fn large_local_background_survives_a_restart_and_is_omitted_only_from_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let export = dir.path().join("export.json");
        let key = "beautifyCustomBgImageData";
        let mut prefs = Prefs::default();
        prefs.set(key, "A".repeat(BACKUP_LIMIT as usize));
        prefs.set("appLanguage", "de");
        prefs.save(&path).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > BACKUP_LIMIT);
        let loaded = Prefs::load(&path).unwrap();
        assert_eq!(loaded, prefs);
        assert_eq!(loaded.export(&export).unwrap(), [key]);
        let mut other = Prefs::default();
        assert_eq!(other.import(Backup::load(&export).unwrap()), 1);
        assert_eq!(other.language(), "de");
        assert!(other.as_json().get(key).is_none());
        assert!(read_map(&path, BACKUP_LIMIT).is_err());
    }

    #[test]
    fn oversized_write_cannot_replace_readable_settings() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut prefs = Prefs::default();
        prefs.set("appLanguage", "fr");
        prefs.save(&path).unwrap();
        assert!(write_json_limited(&path, &json!({"oversized": "x".repeat(200)}), 100).is_err());
        assert_eq!(Prefs::load(&path).unwrap(), prefs);
    }

    #[test]
    fn corrupt_settings_back_up_original_bytes_before_starting_with_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let broken = b"{\"appLanguage\":\"fr\", broken";
        fs::write(&path, broken).unwrap();
        let prefs = Prefs::load(&path).unwrap_or_else(|error| Prefs::recover(&path, &error));
        assert_eq!(prefs, Prefs::default());
        prefs.save(&path).unwrap();
        assert_eq!(
            fs::read(path.with_extension("json.corrupt")).unwrap(),
            broken
        );
        assert_eq!(Prefs::load(&path).unwrap(), prefs);

        fs::write(&path, b"[]").unwrap();
        assert_eq!(Prefs::load(&path).unwrap(), Prefs::default());
    }

    #[test]
    fn a_rust_export_conveys_the_effective_login_setting_to_older_versions() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut prefs = Prefs::default();
        prefs.set("launchAtLogin", true);
        prefs.set("rustLaunchAtLogin", false);
        prefs.export(&path).unwrap();
        let mut other = Prefs::default();
        other.import(Backup::load(&path).unwrap());
        assert!(!other.flag("launchAtLogin", true));
        assert!(!other.flag("rustLaunchAtLogin", true));
        assert!(prefs.flag("launchAtLogin", false));
    }
    #[test]
    fn startup_does_not_replace_legacy_login_item() {
        for (legacy, enabled, register) in [
            (true, true, false),
            (false, false, false),
            (false, true, true),
        ] {
            let mut prefs = Prefs::default();
            prefs.set("launchAtLogin", enabled);
            prefs.init_startup(legacy);
            assert_eq!(prefs.flag("rustLaunchAtLogin", !register), register);
            prefs.set("rustLaunchAtLogin", !register);
            prefs.init_startup(legacy);
            assert_eq!(prefs.flag("rustLaunchAtLogin", register), !register);
            assert_eq!(prefs.flag("launchAtLogin", !enabled), enabled);
        }
    }
    #[test]
    fn compatible_sparse_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let data = json!({"historySize":"42","hotkeyRecordModifiers":6,"hotkeyRecordKeyCode":88,"hotkeyAdditional":[{},false],"hotkeyDisabled_5":true,"future":{"subkey":true}});
        write_json(&path, &data).unwrap();
        let mut prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.limit(), 42);
        let keys = prefs.bindings();
        assert_eq!(keys[0].1, [Chord::new(44, 0), Chord::new(83, 12)]);
        assert!(keys[4].1.is_empty());
        prefs.reset_keys(Action::Area);
        assert_eq!(prefs.bindings()[0].1, Action::Area.defaults());
        assert!(prefs.bindings()[2].1.is_empty());
        prefs.save(&path).unwrap();
        assert_eq!(Prefs::load(&path).unwrap().0["future"]["subkey"], true);
    }
    #[test]
    fn portable_round_trip_excludes_private_values() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut prefs = Prefs::default();
        prefs.set("showFloatingThumbnail", false);
        for k in [
            "imgbbApiKey",
            "gdriveUserEmail",
            "s3Endpoint",
            "uploadConfig",
            "saveDirectory",
            "elevatedHelperEnabled",
        ] {
            prefs.set(k, "private");
        }
        prefs.export(&path).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("private"));
        let mut p = Prefs::default();
        p.set("saveDirectory", "own");
        assert_eq!(p.import(Backup::load(&path).unwrap()), 1);
        assert_eq!(p.text("saveDirectory", ""), "own");
        assert!(!p.flag("showFloatingThumbnail", true));
    }
    #[test]
    fn update_skips_and_last_check_stay_local_across_backup_and_restore() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut local = Prefs::default();
        local.set("rustSkippedVersion", "1.0.2");
        local.set("rustUpdateCheckTime", 1234);
        local.set("SUEnableAutomaticChecks", true);
        local.export(&path).unwrap();
        let exported = read_map(&path, BACKUP_LIMIT).unwrap();
        assert_eq!(
            exported["settings"],
            json!({"SUEnableAutomaticChecks":true})
        );
        write_json(
            &path,
            &json!({
                "type": "macshot-settings", "schemaVersion": 1,
                "settings": {
                    "rustSkippedVersion":"1.0.3", "rustUpdateCheckTime":7777,
                    "SUEnableAutomaticChecks":false
                }
            }),
        )
        .unwrap();
        assert_eq!(local.import(Backup::load(&path).unwrap()), 1);
        assert_eq!(local.text("rustSkippedVersion", ""), "1.0.2");
        assert_eq!(local.int("rustUpdateCheckTime", 0), 1234);
        assert!(!local.flag("SUEnableAutomaticChecks", true));
    }

    #[test]
    fn importing_settings_cannot_enable_or_disable_either_administrator_helper() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut local = Prefs::default();
        local.set("runAsAdministrator", true);
        local.set("rustAdminHelperEnabled", false);
        local.export(&path).unwrap();
        let exported = read_map(&path, BACKUP_LIMIT).unwrap();
        assert!(exported["settings"].get("runAsAdministrator").is_none());
        assert!(exported["settings"].get("rustAdminHelperEnabled").is_none());

        write_json(&path, &json!({
            "type": "macshot-settings", "schemaVersion": 1,
            "settings": {
                "runAsAdministrator": false, "rustAdminHelperEnabled": true, "captureCursor": true
            }
        })).unwrap();
        assert_eq!(local.import(Backup::load(&path).unwrap()), 1);
        assert!(local.flag("captureCursor", false));
        assert!(local.flag("runAsAdministrator", false));
        assert!(!local.flag("rustAdminHelperEnabled", true));

        let mut fresh = Prefs::default();
        fresh.import(Backup::load(&path).unwrap());
        assert!(fresh.0.get("runAsAdministrator").is_none());
        assert!(fresh.0.get("rustAdminHelperEnabled").is_none());
    }
    #[test]
    fn invalid_import_does_not_erase() {
        let mut p = Prefs::default();
        p.set("foo", 1);
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        write_json(
            &path,
            &json!({"type":"macshot-settings","schemaVersion":2,"settings":{}}),
        )
        .unwrap();
        assert!(Backup::load(&path).is_err());
        assert_eq!(p.int("foo", 0), 1);
    }

    #[test]
    fn backup_preserves_binary_styles_and_skips_oversize_background() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut prefs = Prefs::default();
        prefs.set(
            "beautifyCustomBgImageData",
            STANDARD.encode(vec![1; 2 * 1024 * 1024 + 1]),
        );
        prefs.set("videoTextLastUsedStyle", "AAEC");
        prefs.set("videoEditorLook", "AQ==");
        prefs.set("appLanguage", "pl");
        assert_eq!(prefs.export(&path).unwrap(), ["beautifyCustomBgImageData"]);
        let backup = read_map(&path, BACKUP_LIMIT).unwrap();
        assert_eq!(backup["appVersion"], crate::host::VERSION);
        assert!(backup["exportedAt"].as_str().unwrap().ends_with('Z'));
        let settings = &backup["settings"];
        assert!(settings.get("beautifyCustomBgImageData").is_none());
        assert_eq!(settings["videoTextLastUsedStyle"][DATA_TAG], "AAEC");
        assert_eq!(settings["videoEditorLook"][DATA_TAG], "AQ==");
        assert_eq!(settings["appLanguage"], "pl");
        let saved = Backup::load(&path).unwrap();
        fs::write(&path, b"not the confirmed file").unwrap();
        let mut restored = Prefs::default();
        assert_eq!(restored.import(saved), 3);
        assert_eq!(restored.text("videoTextLastUsedStyle", ""), "AAEC");
        assert_eq!(restored.text("videoEditorLook", ""), "AQ==");
    }

    #[test]
    fn old_import_keeps_local_selection_and_decodes_nested_data() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut prefs = Prefs::default();
        let mut settings = json!({
            "futureStyle": [{"__macshotData__":"AQI="},{"__macshotData__":"not base64"}],
            "SUEnableAutomaticChecks": false,
        });
        let local_only = [
            "lastSelectionRect",
            "preSelectionResolutionPresetWidth",
            "preSelectionResolutionPresetHeight",
            "preSelectionResolutionPresetKind",
            "preSelectionResolutionPresetAspect",
            "selectedCameraDeviceUID",
            "selectedMicDeviceUID",
            "useWindowTitleInFilename",
            "relaunchHandoffDate",
            "relaunchHandoffPID",
            "rustUpdateCheckTime",
            "gdriveUserEmail",
            "imgbbUploads",
            "com.apple.Files",
            "kCIName",
        ];
        for key in local_only {
            prefs.set(key, "local");
            settings[key] = json!("foreign");
        }
        write_json(
            &path,
            &json!({"type":"macshot-settings","settings":settings}),
        )
        .unwrap();
        assert_eq!(prefs.import(Backup::load(&path).unwrap()), 2);
        for key in local_only {
            assert_eq!(prefs.text(key, ""), "local", "{key}");
        }
        assert_eq!(
            prefs.json()["futureStyle"],
            json!(["AQI=", {"__macshotData__":"not base64"}])
        );
        assert!(!prefs.flag("SUEnableAutomaticChecks", true));
    }
}
