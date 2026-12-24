//! Studio shares the Windows app's settings store. The host merges only the
//! changed keys, so two open editors cannot overwrite unrelated preferences.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

fn decode<T: DeserializeOwned>(value: &Value) -> Option<T> {
    let bytes = STANDARD.decode(value.as_str()?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn encode(value: &impl Serialize) -> Value {
    Value::String(STANDARD.encode(serde_json::to_vec(value).expect("serializable editor style")))
}

impl Settings {
    fn read(prefs: &Value) -> Self {
        let word = |key: &str| prefs[key].as_str().unwrap_or_default().to_ascii_lowercase();
        let numeric = |key: &str| {
            prefs[key]
                .as_f64()
                .or_else(|| prefs[key].as_str()?.parse::<f64>().ok())
        };
        Self {
            format: if word("videoEditorExportFormat") == "gif" {
                Format::Gif
            } else {
                Format::Mp4
            },
            quality: match word("lastExportQuality").as_str() {
                "low" => Fidelity::Low,
                "medium" => Fidelity::Medium,
                _ => Fidelity::High,
            },
            scale: numeric("lastExportScale")
                .filter(|s| *s > 0. && *s <= 1.)
                .unwrap_or(1.),
            gif_fps: numeric("gifExportFPS")
                .filter(|v| v.is_finite() && *v != 0.)
                .map_or(15, |fps| fps.clamp(5., 30.) as u32),
        }
    }
}

impl Text {
    /// The former videoTextLastUsedStyle contains visual choices only. Never
    /// write the title contents, timing, placement or project ID to Settings.
    pub(super) fn style_only(&self) -> Self {
        Self {
            id: Id::nil(),
            font_size: self.font_size.clamp(6., 400.),
            bold: self.bold,
            italic: self.italic,
            font_family: self.font_family.clone(),
            text_color: self.text_color,
            bg_style: self.bg_style,
            bg_color: self.bg_color,
            outline_enabled: self.outline_enabled,
            outline_color: self.outline_color,
            outline_width: self.outline_width.clamp(0., 40.),
            alignment: self.alignment,
            ..Default::default()
        }
    }

    fn as_preference(&self) -> Value {
        let mut data = json!(self);
        let values = data.as_object_mut().unwrap();
        for key in [
            "id",
            "startTime",
            "endTime",
            "text",
            "rect",
            "fadeIn",
            "fadeOut",
        ] {
            values.remove(key);
        }
        encode(&data)
    }
}

impl Studio {
    /// Called when attaching a prepared video to a Winshot window, before any
    /// per-recording GIF override. The widget does not open a user profile.
    pub fn configure(&mut self, prefs: &Value, save_hint: PathBuf) {
        self.settings = Settings::read(prefs);
        if let Some(look) = decode(&prefs["videoEditorLook"]) {
            self.doc.apply_recording_look(look);
        }
        self.doc.title_style =
            decode::<Text>(&prefs["videoTextLastUsedStyle"]).map(|t| t.style_only());
        let recording_folder = prefs["recordingSaveDirectory"]
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        self.set_save_location(recording_folder, save_hint);
    }

    pub fn set_save_location(&mut self, recording_folder: Option<PathBuf>, save_hint: PathBuf) {
        self.recording_folder = recording_folder;
        self.save_hint = Some(self.recording_folder.clone().unwrap_or(save_hint));
    }

    pub fn set_command_keys(
        &mut self,
        undo: Vec<egui::KeyboardShortcut>,
        redo: Vec<egui::KeyboardShortcut>,
    ) {
        self.undo_keys = undo;
        self.redo_keys = redo;
    }

    pub fn take_preferences(&mut self) -> Option<Map<String, Value>> {
        (!self.preferences.is_empty()).then(|| std::mem::take(&mut self.preferences))
    }

    pub(super) fn remember_title(&mut self, style: Text) {
        self.preferences
            .insert("videoTextLastUsedStyle".into(), style.as_preference());
        self.doc.title_style = Some(style);
    }

    pub(super) fn remember_changes(&mut self, before: Settings, look: &Look) {
        // Opening a GIF recording sets the format only for this window.
        // Changing its scale must not switch future MP4 recordings to GIF.
        let after = self.settings;
        if before.format != after.format {
            self.preferences
                .insert("videoEditorExportFormat".into(), json!(after.format));
        }
        if before.scale != after.scale {
            self.preferences
                .insert("lastExportScale".into(), json!(after.scale));
        }
        if before.quality != after.quality {
            self.preferences
                .insert("lastExportQuality".into(), json!(after.quality));
        }
        if before.gif_fps != after.gif_fps {
            self.preferences
                .insert("gifExportFPS".into(), json!(after.gif_fps));
        }
        if self.doc.recording && look != &self.doc.project.look {
            let mut remembered = self.doc.project.look.clone();
            if remembered.frame.background.kind == BackgroundKind::Image {
                remembered.frame.background.image_name = None;
            }
            self.preferences
                .insert("videoEditorLook".into(), encode(&remembered));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_background_still_remembers_the_recording_look() {
        let fixture = crate::document::testing::Fixture::recorded_camera();
        let open = || {
            Studio::from_prepared(PreparedVideo {
                doc: fixture.open(),
                title: "Screen".into(),
            })
        };
        let mut studio = open();
        let background = &mut studio.doc.project.look.frame.background;
        background.kind = BackgroundKind::Image;
        background.image_name = Some("custom.png".into());
        let before = studio.doc.project.look.clone();
        studio.doc.project.look.frame.padding = 0.23;
        studio.doc.project.look.frame.background.blur = 0.4;
        studio.remember_changes(studio.settings, &before);
        let prefs = Value::Object(studio.take_preferences().unwrap());
        let mut next = open();
        next.configure(&prefs, fixture.root.clone());
        assert_eq!(next.doc.project.look.frame.padding, 0.23);
        let background = &next.doc.project.look.frame.background;
        assert_eq!(background.kind, BackgroundKind::Image);
        assert_eq!(background.blur, 0.4);
        assert!(background.image_name.is_none());
        assert_eq!(
            studio
                .doc
                .project
                .look
                .frame
                .background
                .image_name
                .as_deref(),
            Some("custom.png")
        );
    }

    #[test]
    fn remembered_camera_orientation_transfers_between_baked_and_legacy_recordings() {
        use crate::document::testing::Fixture;
        let named = Fixture::recorded_camera();
        std::fs::rename(
            named.root.join("camera.mp4"),
            named.root.join("Screen.camera.mp4"),
        )
        .unwrap();
        std::fs::write(
            named.root.join("Screen.winshot.json"),
            br#"{"camera":"Screen.camera.mp4"}"#,
        )
        .unwrap();
        let legacy = Fixture::recorded_camera();
        let open = |fixture: &Fixture| {
            Studio::from_prepared(PreparedVideo {
                doc: fixture.open(),
                title: "Screen".into(),
            })
        };
        let original: Value =
            serde_json::from_slice(include_bytes!("../../tests/fixtures/wpf-v1.project.json"))
                .unwrap();
        let prefs = json!({"videoEditorLook": encode(&original["look"])});
        let mut baked = open(&named);
        baked.configure(&prefs, named.root.clone());
        assert!(baked.doc.project.look.camera.mirror);
        assert!(
            baked
                .doc
                .source
                .telemetry
                .camera_mirror_baked(&baked.doc.project)
        );
        let before = baked.doc.project.look.clone();
        baked.doc.project.look.camera.mirror = false;
        baked.remember_changes(baked.settings, &before);
        let updated = Value::Object(baked.take_preferences().unwrap());
        let mut raw = open(&legacy);
        raw.configure(&updated, legacy.root.clone());
        assert!(!raw.doc.project.look.camera.mirror);
        assert!(
            !raw.doc
                .source
                .telemetry
                .camera_mirror_baked(&raw.doc.project)
        );
    }

    #[test]
    fn export_defaults_use_the_same_keys_and_limits_as_windows_studio() {
        let values = json!({"videoEditorExportFormat":"GiF", "lastExportScale":"0.5",
                            "gifExportFPS":100,"lastExportQuality":"Medium"});
        assert_eq!(
            Settings::read(&values),
            Settings {
                format: Format::Gif,
                scale: 0.5,
                gif_fps: 30,
                quality: Fidelity::Medium
            }
        );
        assert_eq!(
            Settings::read(&json!({"lastExportScale":0, "gifExportFPS":0})),
            Settings::default()
        );
    }

    #[test]
    fn title_style_does_not_leak_the_typed_title_or_timeline() {
        let text = Text {
            text: "Only for this presentation".into(),
            bold: false,
            italic: true,
            start_time: 22.,
            font_size: 34.,
            ..Default::default()
        };
        let style = text.as_preference();
        let saved = decode::<Value>(&style).unwrap();
        assert!(saved.get("text").is_none() && saved.get("id").is_none());
        assert!(saved.get("startTime").is_none() && saved.get("rect").is_none());
        assert_eq!(
            decode::<Text>(&style).unwrap().style_only(),
            text.style_only()
        );
    }
}
