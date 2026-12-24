//! What the saved preferences mean to the canvas and the recorder. The keys and values are the C# app's.
use crate::{platform::wide, preferences::Prefs};
use std::{ptr::null_mut, sync::Arc};
use windows_sys::Win32::System::Registry::*;
use winshot_canvas::{Canvas, Color, Theme, Tool};
use winshot_recording::{
    AudioTracks, Config, Gif, Webcam, WebcamOutput, WebcamPosition, WebcamShape,
};

/// The tools a person can hide, in toolbar order.
pub const TOOLS: [(Tool, &str); 15] = [
    (Tool::Select, "Select & Move"),
    (Tool::Pencil, "Pencil"),
    (Tool::Line, "Line"),
    (Tool::Arrow, "Arrow"),
    (Tool::Rectangle, "Rectangle"),
    (Tool::Ellipse, "Ellipse"),
    (Tool::Marker, "Marker"),
    (Tool::Text, "Text"),
    (Tool::Number, "Number / Counter"),
    (Tool::Pixelate, "Censor"),
    (Tool::Highlight, "Highlight (Spotlight)"),
    (Tool::Loupe, "Magnify (Loupe)"),
    (Tool::Stamp, "Stamp / Emoji"),
    (Tool::ColorSampler, "Color Picker"),
    (Tool::Measure, "Measure"),
];

/// Toolbar buttons that are not tools. The numbers are stored in `enabledActions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum ToolbarAction {
    Upload = 1001,
    Pin = 1002,
    Ocr = 1003,
    Beautify = 1004,
    RemoveBackground = 1005,
    AutoRedact = 1006,
    Translate = 1008,
    Record = 1009,
    ScrollCapture = 1010,
    InvertColors = 1011,
    Share = 1012,
    Effects = 1013,
}

impl ToolbarAction {
    pub const BOTTOM: [Self; 4] = [
        Self::InvertColors,
        Self::Effects,
        Self::Beautify,
        Self::RemoveBackground,
    ];
    pub const RIGHT: [Self; 8] = [
        Self::Upload,
        Self::Pin,
        Self::Ocr,
        Self::AutoRedact,
        Self::Translate,
        Self::Record,
        Self::ScrollCapture,
        Self::Share,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Upload => "Upload",
            Self::Pin => "Pin (floating window)",
            Self::Ocr => "OCR & QR",
            Self::Beautify => "Beautify",
            Self::RemoveBackground => "Remove Background",
            Self::AutoRedact => "Auto-Redact sensitive data",
            Self::Translate => "Translate",
            Self::Record => "Record screen",
            Self::ScrollCapture => "Scroll Capture",
            Self::InvertColors => "Invert Colors",
            Self::Share => "Share",
            Self::Effects => "Adjust (Image Effects)",
        }
    }

    pub fn enabled(self, prefs: &Prefs) -> bool {
        ACTIONS.read(prefs).contains(&(self as i64))
    }
}

/// A list of enabled numbers, next to the list of numbers that existed when it was written. Anything newer is on,
/// so an update can add a tool without bringing back the ones that were turned off.
pub struct Switches {
    key: &'static str,
    known: &'static str,
    all: fn() -> Vec<i64>,
}

pub const ENABLED_TOOLS: Switches = Switches {
    key: "enabledTools",
    known: "knownToolRawValues",
    all: || {
        Tool::ALL
            .iter()
            .filter(|t| **t != Tool::TranslateOverlay)
            .map(|t| *t as i64)
            .collect()
    },
};
/// 1007 is reserved, and the C# app lists it as known.
pub const ACTIONS: Switches = Switches {
    key: "enabledActions",
    known: "knownActionTags",
    all: || (1001..=1013).collect(),
};

impl Switches {
    pub fn read(&self, prefs: &Prefs) -> Vec<i64> {
        let all = (self.all)();
        let Some(mut on) = prefs.get::<Vec<i64>>(self.key) else {
            return all;
        };
        if let Some(known) = prefs.get::<Vec<i64>>(self.known) {
            for value in all {
                if !known.contains(&value) && !on.contains(&value) {
                    on.push(value);
                }
            }
        }
        on
    }

    pub fn set(&self, prefs: &mut Prefs, value: i64, on: bool) {
        let mut values = self.read(prefs);
        values.retain(|v| *v != value);
        if on {
            values.push(value);
        }
        prefs.set(self.key, values);
        prefs.set(self.known, (self.all)());
    }
}

/// The saved toolbar colors, whichever appearance is chosen.
pub fn stored_theme(prefs: &Prefs) -> Theme {
    let read = |key, fallback| Color::parse_hex(prefs.text(key, "")).unwrap_or(fallback);
    Theme {
        accent: read("toolbarAccentColor", Theme::DARK.accent),
        icon: read("toolbarIconColor", Theme::DARK.icon),
        background: read("toolbarBgColor", Theme::DARK.background),
    }
}

/// The toolbar colors in use. The light appearance replaces everything but the accent.
pub fn theme(prefs: &Prefs) -> Theme {
    let stored = stored_theme(prefs);
    let light = match prefs.text("hudAppearance", "dark") {
        "light" => true,
        "system" => windows_is_light(),
        _ => false,
    };
    if light {
        Theme {
            accent: stored.accent,
            ..Theme::LIGHT
        }
    } else {
        stored
    }
}

fn windows_is_light() -> bool {
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut size,
        ) == 0
            && value != 0
    }
}

/// Applies the saved tool styles, colors, toolbar and shortcuts. `grow_to_fit` and `interactive` stay as they are.
/// Call on a new canvas. Existing editors should use refresh_canvas_controls.
pub fn configure_canvas(canvas: &mut Canvas, prefs: &Prefs) {
    let settings = winshot_canvas::Settings::from_json(prefs.as_json());
    if canvas.settings() != &settings {
        canvas.set_settings(settings);
    }
    canvas.config.translate = Some(Arc::new(winshot_resources::tr));
    refresh_canvas_controls(canvas, prefs);
}

/// Apply live toolbar and shortcut changes without resetting the current tool,
/// interrupting a drag, or committing in-progress text in an open editor.
pub fn refresh_canvas_controls(canvas: &mut Canvas, prefs: &Prefs) {
    let enabled = ENABLED_TOOLS.read(prefs);
    canvas.config.theme = theme(prefs);
    canvas.config.shortcuts = super::canvas_shortcuts(prefs);
    canvas.config.show_tool_shortcuts = prefs.flag("showToolShortcutsInTooltips", false);
    canvas.config.tools = TOOLS
        .iter()
        .map(|(tool, _)| *tool)
        .filter(|t| enabled.contains(&(*t as i64)))
        .collect();
    canvas.config.auto_redact = ToolbarAction::AutoRedact.enabled(prefs);
}

/// Side of the webcam bubble in points: 80 to 480.
pub fn webcam_size(prefs: &Prefs) -> f64 {
    let named = match prefs.text("webcamSize", "") {
        "small" => 80.,
        "large" => 160.,
        "xlarge" => 220.,
        _ => 120.,
    };
    prefs.num("webcamSizePoints", named).clamp(80., 480.)
}

/// The position a dragged webcam was left at, as fractions of the recorded area.
pub fn webcam_center(prefs: &Prefs) -> Option<[f32; 2]> {
    prefs
        .get::<[f32; 2]>("webcamFreeCenter")
        .filter(|c| c.iter().all(|v| (0. ..=1.).contains(v)))
}

/// What the recorder should do. Two values depend on the screen, which the preferences do not know: multiply
/// `webcam.size` by its scale, and divide `gif.scale` by it.
///
/// A video that opens in the editor keeps its pointer, clicks, shortcuts and webcam apart, so they can be edited.
/// Everything else has them drawn in, and both sounds in one track, since most players only play the first.
pub fn recording_config(prefs: &Prefs, gif: bool) -> Config {
    let to_editor = !gif
        && !matches!(
            prefs.text("recordingOnStop", "editor"),
            "finder" | "clipboard" | "save"
        );
    let editable = to_editor && prefs.flag("recordEditablePointer", true);
    let shortcuts = prefs.flag("recordKeystroke", false);
    let device = |key| Some(prefs.string(key, "")).filter(|id| !id.is_empty());
    let within = |key, range: std::ops::RangeInclusive<i32>, fallback| {
        Some(prefs.int(key, 0))
            .filter(|v| range.contains(v))
            .map_or(fallback, |v| v as u32)
    };
    Config {
        fps: within("recordingFPS", 1..=120, 30),
        system_audio: !gif && prefs.flag("recordSystemAudio", false),
        microphone: !gif && prefs.flag("recordMicAudio", false),
        microphone_device: winshot_recording::microphone_id(prefs.text("selectedMicDeviceUID", ""))
            .map(str::to_owned),
        audio_tracks: if to_editor {
            AudioTracks::Separate
        } else {
            AudioTracks::Mixed
        },
        show_cursor: !editable,
        highlight_clicks: !editable && prefs.flag("recordMouseHighlight", false),
        show_shortcuts: !editable && shortcuts,
        show_all_keystrokes: shortcuts && prefs.flag("keystrokeShowAll", false),
        write_sidecar: editable,
        record_shortcuts: editable && shortcuts,
        webcam: prefs.flag("recordWebcam", false).then(|| Webcam {
            device: device("selectedCameraDeviceUID"),
            output: if editable {
                WebcamOutput::SeparateFile
            } else {
                WebcamOutput::Baked
            },
            shape: match prefs.text("webcamShape", "circle") {
                "roundedRect" => WebcamShape::RoundedRect,
                _ => WebcamShape::Circle,
            },
            position: match (
                webcam_center(prefs),
                prefs.text("webcamPosition", "bottomRight"),
            ) {
                // The stored free center is measured from the bottom left.
                (Some([x, y]), _) => WebcamPosition::Free { x, y: 1.0 - y },
                (_, "topLeft") => WebcamPosition::TopLeft,
                (_, "topRight") => WebcamPosition::TopRight,
                (_, "bottomLeft") => WebcamPosition::BottomLeft,
                _ => WebcamPosition::BottomRight,
            },
            size: webcam_size(prefs).round() as u32,
            ..Webcam::default()
        }),
        gif: Gif {
            fps: within("gifExportFPS", 5..=30, 15),
            ..Gif::default()
        },
        ..Config::default()
    }
}

/// Moves values from keys that older versions used. Safe to repeat.
pub fn migrate(prefs: &mut Prefs) {
    if prefs
        .as_json()
        .get("filenameTemplate")
        .is_none_or(serde_json::Value::is_null)
    {
        let template = if prefs.flag("useWindowTitleInFilename", false) {
            "Screenshot {date} at {time} — {window}"
        } else {
            winshot_storage::DEFAULT_TEMPLATE
        };
        prefs.set("filenameTemplate", template);
        prefs.remove("useWindowTitleInFilename");
    }
    if !prefs.flag("legacyVividEffectStateCleared", false) {
        if prefs.int("effectsPreset", 0) == winshot_imaging::Preset::Vivid as i32
            && (prefs.num("effectsContrast", 0.) - 1.2).abs() < 0.0001
            && (prefs.num("effectsSaturation", 0.) - 1.5).abs() < 0.0001
        {
            for key in [
                "effectsPreset",
                "effectsBrightness",
                "effectsContrast",
                "effectsSaturation",
                "effectsSharpness",
            ] {
                prefs.remove(key);
            }
        }
        prefs.set("legacyVividEffectStateCleared", true);
    }
    if prefs
        .as_json()
        .get("pencilSmoothEnabled")
        .is_some_and(|value| !value.is_null())
    {
        prefs.set(
            "pencilSmoothMode",
            i32::from(prefs.flag("pencilSmoothEnabled", false)),
        );
        prefs.remove("pencilSmoothEnabled");
    }
    if prefs
        .text("selectedMicDeviceUID", "")
        .starts_with("CADefaultDeviceAggregate")
    {
        prefs.remove("selectedMicDeviceUID");
    }
    if prefs.get::<i32>("ocrAction").is_none() && !prefs.flag("autoCopyOCRText", true) {
        prefs.set("ocrAction", 1);
    }
    if let Some(copy) = prefs.get::<bool>("quickModeCopyToClipboard") {
        let mode = match (copy, prefs.flag("autoCopyToClipboard", true)) {
            (true, _) => 1,
            (false, true) => 2,
            (false, false) => 0,
        };
        prefs.set("quickCaptureMode", mode);
        prefs.remove("quickModeCopyToClipboard");
        prefs.remove("autoCopyToClipboard");
    }
    if let Some(seconds) = prefs.get::<i32>("thumbnailAutoDismissSeconds") {
        prefs.set("thumbnailAutoDismiss", seconds);
        prefs.remove("thumbnailAutoDismissSeconds");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn prefs(value: serde_json::Value) -> Prefs {
        let mut prefs = Prefs::default();
        prefs.merge(value);
        prefs
    }

    #[test]
    fn hiding_a_tool_keeps_the_others_and_later_additions() {
        let mut p = Prefs::default();
        ENABLED_TOOLS.set(&mut p, Tool::Pencil as i64, false);
        ENABLED_TOOLS.set(&mut p, Tool::Text as i64, false);
        let on = ENABLED_TOOLS.read(&p);
        assert!(on.contains(&(Tool::Line as i64)));
        assert!(!on.contains(&(Tool::Pencil as i64)) && !on.contains(&(Tool::Text as i64)));

        // Highlight is newer than this file, Pencil was turned off in it.
        let p = prefs(json!({"enabledTools": [1], "knownToolRawValues": [0, 1]}));
        let on = ENABLED_TOOLS.read(&p);
        assert!(on.contains(&(Tool::Highlight as i64)) && !on.contains(&(Tool::Pencil as i64)));
        // Without the second list nothing can be told apart, so nothing is added.
        assert_eq!(
            ENABLED_TOOLS.read(&prefs(json!({"enabledTools": [1]}))),
            [1]
        );
    }

    #[test]
    fn a_hidden_action_can_come_back() {
        let mut p = Prefs::default();
        assert!(ToolbarAction::Upload.enabled(&p));
        ACTIONS.set(&mut p, ToolbarAction::Upload as i64, false);
        assert!(!ToolbarAction::Upload.enabled(&p) && ToolbarAction::Pin.enabled(&p));
        ACTIONS.set(&mut p, ToolbarAction::Upload as i64, true);
        assert!(ToolbarAction::Upload.enabled(&p));
    }

    #[test]
    fn light_toolbars_keep_only_the_accent() {
        let mut p =
            prefs(json!({"toolbarAccentColor": "#FF00FF00", "toolbarBgColor": "#80112233"}));
        assert_eq!(
            theme(&p).background,
            Color {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0x80
            }
        );
        p.set("hudAppearance", "light");
        assert_eq!(
            theme(&p),
            Theme {
                accent: Color::rgb(0, 255, 0),
                ..Theme::LIGHT
            }
        );
        assert_eq!(stored_theme(&p).background.a, 0x80);
        assert_eq!(
            theme(&prefs(json!({"toolbarBgColor": "nonsense"}))),
            Theme::DARK
        );
    }

    #[test]
    fn the_canvas_gets_styles_tools_and_keys() {
        let mut canvas = Canvas::new(image::RgbaImage::new(4, 4));
        canvas.config.interactive = false;
        let mut p = prefs(json!({
            "lastUsedTool": 9, "currentStrokeWidth": 7, "pencilSmoothEnabled": false,
            "overlayToolShortcuts": {"pencil": "k", "arrow": ""},
            "showToolShortcutsInTooltips": true
        }));
        ENABLED_TOOLS.set(&mut p, Tool::Stamp as i64, false);
        ACTIONS.set(&mut p, ToolbarAction::AutoRedact as i64, false);
        migrate(&mut p);
        configure_canvas(&mut canvas, &p);
        assert_eq!(
            (
                canvas.settings().stroke_width,
                canvas.settings().pencil_smooth_mode
            ),
            (7., 0)
        );
        assert_eq!(canvas.config.tools.len(), TOOLS.len() - 1);
        assert!(!canvas.config.tools.contains(&Tool::Stamp));
        assert!(!canvas.config.auto_redact && !canvas.config.interactive);
        assert!(canvas.config.show_tool_shortcuts);
        assert!(
            canvas
                .config
                .shortcuts
                .tools
                .contains(&(egui::Key::K, Tool::Pencil))
        );
        assert!(
            !canvas
                .config
                .shortcuts
                .tools
                .iter()
                .any(|(_, t)| *t == Tool::Arrow)
        );
    }

    #[test]
    fn live_settings_preserve_the_active_tool_and_drawing_style() {
        let mut canvas = Canvas::new(image::RgbaImage::new(4, 4));
        let mut p = prefs(json!({"currentStrokeWidth": 7}));
        configure_canvas(&mut canvas, &p);
        canvas.set_tool(Tool::Pencil);
        let before = canvas.settings().clone();
        p.merge(json!({
            "currentStrokeWidth": 3, "lastUsedTool": 9, "hudAppearance": "light",
            "overlayToolShortcuts": {"pencil": "k"}, "showToolShortcutsInTooltips": true
        }));
        ENABLED_TOOLS.set(&mut p, Tool::Stamp as i64, false);
        refresh_canvas_controls(&mut canvas, &p);
        assert_eq!(canvas.settings(), &before);
        assert_eq!(canvas.tool(), Tool::Pencil);
        assert_eq!(canvas.config.theme, Theme::LIGHT);
        assert!(canvas.config.show_tool_shortcuts);
        assert!(
            canvas
                .config
                .shortcuts
                .tools
                .contains(&(egui::Key::K, Tool::Pencil))
        );
        assert!(!canvas.config.tools.contains(&Tool::Stamp));
    }

    #[test]
    fn a_new_recording_opens_in_the_editor_with_a_separate_pointer() {
        let config = recording_config(&Prefs::default(), false);
        assert_eq!(
            config,
            Config {
                show_cursor: false,
                write_sidecar: true,
                ..Config::default()
            }
        );
        let gif = recording_config(&Prefs::default(), true);
        assert!(gif.show_cursor && !gif.write_sidecar);
    }

    #[test]
    fn keystroke_mode_only_applies_when_show_keystrokes_is_on() {
        let mut prefs = Prefs::default();
        prefs.set("recordKeystroke", true);
        assert!(!recording_config(&prefs, false).show_all_keystrokes);
        prefs.set("keystrokeShowAll", true);
        let editable = recording_config(&prefs, false);
        assert!(
            editable.show_all_keystrokes && editable.record_shortcuts && !editable.show_shortcuts
        );
        let baked = recording_config(&prefs, true);
        assert!(baked.show_all_keystrokes && baked.show_shortcuts && !baked.record_shortcuts);
        prefs.set("recordKeystroke", false);
        let disabled = recording_config(&prefs, false);
        assert!(
            !disabled.show_all_keystrokes && !disabled.show_shortcuts && !disabled.record_shortcuts
        );
    }

    #[test]
    fn effects_are_separate_for_the_editor_and_drawn_in_otherwise() {
        let mut p = prefs(json!({
            "recordingFPS": 60, "recordMouseHighlight": true, "recordKeystroke": true, "recordWebcam": true,
            "recordSystemAudio": true, "recordMicAudio": true, "selectedMicDeviceUID": "mic", "webcamSize": "large",
            "webcamPosition": "topLeft", "webcamShape": "roundedRect", "selectedCameraDeviceUID": ""
        }));
        let edited = recording_config(&p, false);
        assert_eq!(
            (edited.fps, edited.audio_tracks),
            (60, AudioTracks::Separate)
        );
        assert!(edited.record_shortcuts && !edited.show_shortcuts && !edited.highlight_clicks);
        let camera = edited.webcam.unwrap();
        assert_eq!(
            (camera.output, camera.size, camera.device),
            (WebcamOutput::SeparateFile, 160, None)
        );
        assert_eq!(
            (camera.position, camera.shape),
            (WebcamPosition::TopLeft, WebcamShape::RoundedRect)
        );

        p.set("recordingOnStop", "clipboard");
        p.set("webcamFreeCenter", [0.25, 0.75]);
        let drawn = recording_config(&p, false);
        assert_eq!(
            (drawn.audio_tracks, drawn.microphone_device.as_deref()),
            (AudioTracks::Mixed, Some("mic"))
        );
        assert!(
            drawn.show_cursor
                && drawn.highlight_clicks
                && drawn.show_shortcuts
                && !drawn.write_sidecar
        );
        let camera = drawn.webcam.unwrap();
        assert_eq!(camera.output, WebcamOutput::Baked);
        assert_eq!(camera.position, WebcamPosition::Free { x: 0.25, y: 0.25 });
        let gif = recording_config(&p, true);
        assert!(!gif.system_audio && !gif.microphone);
    }

    #[test]
    fn damaged_recording_values_use_the_defaults() {
        let p = prefs(json!({
            "recordingFPS": 900, "gifExportFPS": 90, "recordWebcam": true, "webcamSizePoints": 9000,
            "webcamFreeCenter": [4, 0]
        }));
        let config = recording_config(&p, false);
        assert_eq!((config.fps, config.gif.fps), (30, 15));
        let camera = config.webcam.unwrap();
        assert_eq!(
            (camera.size, camera.position),
            (480, WebcamPosition::BottomRight)
        );
    }

    #[test]
    fn old_keys_move_once() {
        let mut p = prefs(json!({
            "autoCopyOCRText": false, "quickModeCopyToClipboard": false, "thumbnailAutoDismissSeconds": 9
        }));
        migrate(&mut p);
        assert_eq!(
            ["ocrAction", "quickCaptureMode", "thumbnailAutoDismiss"].map(|k| p.int(k, -1)),
            [1, 2, 9]
        );
        p.set("ocrAction", 0);
        p.set("quickCaptureMode", 3);
        migrate(&mut p);
        assert_eq!(
            (p.int("ocrAction", -1), p.int("quickCaptureMode", -1)),
            (0, 3)
        );
        let mut fresh = Prefs::default();
        migrate(&mut fresh);
        assert_eq!(
            fresh.text("filenameTemplate", ""),
            winshot_storage::DEFAULT_TEMPLATE
        );
        let saved = fresh.clone();
        migrate(&mut fresh);
        assert_eq!(fresh, saved);
    }

    #[test]
    fn original_filename_and_pencil_preferences_migrate_once() {
        let mut p = prefs(
            json!({"useWindowTitleInFilename": true, "pencilSmoothEnabled": false, "pencilSmoothMode": 2}),
        );
        migrate(&mut p);
        assert_eq!(
            p.text("filenameTemplate", ""),
            "Screenshot {date} at {time} — {window}"
        );
        assert_eq!(p.int("pencilSmoothMode", -1), 0);
        assert!(p.as_json().get("pencilSmoothEnabled").is_none());
        assert!(p.as_json().get("useWindowTitleInFilename").is_none());
        p.merge(json!({"filenameTemplate": "Custom", "useWindowTitleInFilename": true, "pencilSmoothMode": 2}));
        migrate(&mut p);
        assert_eq!(p.text("filenameTemplate", ""), "Custom");
        assert_eq!(p.int("pencilSmoothMode", -1), 2);
    }

    #[test]
    fn clears_only_the_obsolete_vivid_defaults_once() {
        let legacy = json!({"effectsPreset": 7, "effectsContrast": 1.2, "effectsSaturation": 1.5, "effectsBrightness": 0.2, "effectsSharpness": 0.1});
        let mut custom = prefs(legacy.clone());
        custom.set("effectsSaturation", 1.6);
        migrate(&mut custom);
        assert_eq!(custom.int("effectsPreset", 0), 7);

        let mut p = prefs(legacy.clone());
        migrate(&mut p);
        assert!(p.flag("legacyVividEffectStateCleared", false));
        for key in legacy.as_object().unwrap().keys() {
            assert!(p.as_json().get(key).is_none());
        }
        p.merge(legacy);
        migrate(&mut p);
        assert_eq!(p.int("effectsPreset", 0), 7);
    }

    #[test]
    fn temporary_microphone_preference_uses_default_before_and_after_migration() {
        let mut p = prefs(
            json!({"recordMicAudio": true, "selectedMicDeviceUID": "CADefaultDeviceAggregate-123"}),
        );
        assert_eq!(recording_config(&p, false).microphone_device, None);
        migrate(&mut p);
        assert!(p.as_json().get("selectedMicDeviceUID").is_none());
        assert!(recording_config(&p, false).microphone);
        p.set("selectedMicDeviceUID", "explicit");
        migrate(&mut p);
        assert_eq!(
            recording_config(&p, false).microphone_device.as_deref(),
            Some("explicit")
        );
    }
}
