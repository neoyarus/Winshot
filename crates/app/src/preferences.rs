use crate::action::{Action, Chord};
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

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

fn read_map(path: &Path) -> Result<Map<String, Value>> {
    let data = fs::File::open(path)?;
    ensure!(
        data.metadata()?.len() <= 16 * 1024 * 1024,
        "Settings file is too large"
    );
    let mut bytes = vec![];
    data.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    let map = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?;
    Ok(map)
}

pub fn write_json(path: &Path, data: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), data)?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

/// Retain unrecognized values from earlier versions, including localized tool
/// preferences. A bad field must not invalidate unrelated settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs(Map<String, Value>);

impl Prefs {
    pub fn json(&self) -> Value {
        Value::Object(self.0.clone())
    }
    pub fn merge(&mut self, data: impl Serialize) {
        if let Ok(Value::Object(fields)) = serde_json::to_value(data) {
            self.0.extend(fields);
        }
    }
    pub fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        read_map(path)
            .map(Self)
            .with_context(|| format!("Could not read {}", path.display()))
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        write_json(path, &self.0)
    }
    pub fn set(&mut self, k: &str, value: impl Serialize) {
        if let Ok(v) = serde_json::to_value(value) {
            if v.is_null() {
                self.0.remove(k);
            } else {
                self.0.insert(k.to_owned(), v);
            }
        }
    }
    pub fn remove(&mut self, k: &str) {
        self.0.remove(k);
    }
    /// Do not register a second login item alongside an older installation.
    pub fn init_startup(&mut self, legacy: bool) {
        if !self.0.contains_key("rustLaunchAtLogin") {
            self.set(
                "rustLaunchAtLogin",
                !legacy && self.flag("launchAtLogin", true),
            );
        }
    }
    pub fn get<T: DeserializeOwned>(&self, k: &str) -> Option<T> {
        self.0
            .get(k)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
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
            self.int("historySize", 10).clamp(0, 50) as usize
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
        if let Some(Value::Array(list)) = self.0.get(&format!("{p}Additional")) {
            for item in list {
                if keys.len() == 4 {
                    break;
                }
                if let Ok(key) = serde_json::from_value::<Chord>(item.clone())
                    && key.valid()
                    && !keys.contains(&key)
                {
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

    pub fn export(&self, path: &Path) -> Result<()> {
        let settings: Map<_, _> = self
            .0
            .iter()
            .filter(|(k, v)| portable(k) && !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        write_json(
            path,
            &json!({"type":"macshot-settings","schemaVersion":1,"appVersion":env!("CARGO_PKG_VERSION"),"settings":settings}),
        )
    }
    pub fn import(&mut self, path: &Path) -> Result<()> {
        let data = read_map(path)?;
        ensure!(
            data.get("type").and_then(Value::as_str) == Some("macshot-settings"),
            "Invalid Winshot settings file"
        );
        ensure!(
            data.get("schemaVersion")
                .and_then(Value::as_u64)
                .is_some_and(|v| v == 1),
            "Unsupported settings file version"
        );
        let map = data
            .get("settings")
            .and_then(Value::as_object)
            .context("Missing settings")?;
        self.0.retain(|k, _| !portable(k));
        for (k, v) in map.iter().filter(|(k, v)| portable(k) && !v.is_null()) {
            if let Some(encoded) = v.get("__macshotData__").and_then(Value::as_str) {
                if encoded.len() < 2_800_000 {
                    self.set(k, encoded);
                }
            } else {
                self.set(k, v);
            }
        }
        Ok(())
    }
}
fn portable(k: &str) -> bool {
    let lower = k.to_ascii_lowercase();
    (k.starts_with(|c: char| c.is_ascii_lowercase()) || k == "SUEnableAutomaticChecks")
        && !matches!(
            k,
            "saveDirectory"
                | "recordingSaveDirectory"
                | "lastSelectionRect"
                | "lastSelectionScreenFrame"
                | "selectedCameraDeviceUID"
                | "selectedMicDeviceUID"
                | "runAsAdministrator"
                | "rustAdminHelperEnabled"
                | "knownToolRawValues"
                | "knownActionTags"
                | "gdriveUserEmail"
                | "imgbbUploads"
                | "lastUpdateCheck"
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
        p.import(&path).unwrap();
        assert_eq!(p.text("saveDirectory", ""), "own");
        assert!(!p.flag("showFloatingThumbnail", true));
    }
    #[test]
    fn importing_settings_cannot_enable_or_disable_either_administrator_helper() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut local = Prefs::default();
        local.set("runAsAdministrator", true);
        local.set("rustAdminHelperEnabled", false);
        local.export(&path).unwrap();
        let exported = read_map(&path).unwrap();
        assert!(exported["settings"].get("runAsAdministrator").is_none());
        assert!(exported["settings"].get("rustAdminHelperEnabled").is_none());

        write_json(&path, &json!({
            "type": "macshot-settings", "schemaVersion": 1,
            "settings": {
                "runAsAdministrator": false, "rustAdminHelperEnabled": true, "captureCursor": true
            }
        })).unwrap();
        local.import(&path).unwrap();
        assert!(local.flag("captureCursor", false));
        assert!(local.flag("runAsAdministrator", false));
        assert!(!local.flag("rustAdminHelperEnabled", true));

        let mut fresh = Prefs::default();
        fresh.import(&path).unwrap();
        assert!(!fresh.0.contains_key("runAsAdministrator"));
        assert!(!fresh.0.contains_key("rustAdminHelperEnabled"));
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
        assert!(p.import(&path).is_err());
        assert_eq!(p.int("foo", 0), 1);
    }
}
