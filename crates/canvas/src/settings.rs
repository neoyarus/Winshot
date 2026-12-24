//! The tools' remembered styles, and what the host app decides.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::color::Color;
use crate::measure::MeasureUnit;
use crate::model::*;

/// Tool styles that outlive a capture. The JSON keys and values are the ones the C# app's settings file uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(rename = "lastUsedTool")]
    pub tool: Tool,
    pub remember_last_tool: bool,
    #[serde(rename = "lastUsedColor")]
    pub color: Color,
    #[serde(rename = "lastUsedColorOpacity")]
    pub opacity: f64,
    pub custom_colors: Vec<String>,
    /// `RRGGBB` swatches. Missing means the built-in palette, [] means none.
    pub preset_colors: Option<Vec<String>>,

    #[serde(rename = "currentStrokeWidth")]
    pub stroke_width: f64,
    #[serde(rename = "currentLineStyle")]
    pub line_style: LineStyle,
    #[serde(rename = "annotationOutlineEnabled")]
    pub outline_enabled: bool,
    #[serde(rename = "annotationOutlineColor")]
    pub outline_color: Color,
    #[serde(rename = "currentArrowStyle")]
    pub arrow_style: ArrowStyle,
    pub arrow_reversed: bool,
    #[serde(rename = "currentRectFillStyle")]
    pub fill: RectFill,
    #[serde(rename = "currentRectCornerRadius")]
    pub corner_radius: f64,
    /// 0 keeps the strokes as drawn, 1 smooths them, 2 also averages out a shaky hand.
    pub pencil_smooth_mode: u8,
    pub pencil_pressure_enabled: bool,
    #[serde(rename = "markerStrokeWidth")]
    pub marker_width: f64,
    pub smart_marker_enabled: bool,

    #[serde(rename = "numberStrokeWidth")]
    pub number_size: f64,
    pub number_start_at: i32,
    pub number_format: NumberFormat,

    pub censor_mode: CensorMode,
    pub censor_text_only: bool,
    /// Which kinds of [`crate::RedactKind::SensitiveText`] to look for: keys of [`Settings::REDACT_TYPES`].
    /// `None` is all of them.
    pub enabled_redact_types: Option<Vec<String>>,
    #[serde(rename = "highlightDimOpacity")]
    pub dim_opacity: f64,
    #[serde(rename = "highlightBorderDashed")]
    pub spotlight_dashed: bool,

    pub loupe_size: f64,
    pub loupe_magnification: f64,
    pub loupe_outline_enabled: bool,
    pub loupe_outline_color: Color,
    pub stamp_size: f64,

    pub measure_in_points: bool,
    #[serde(rename = "measureClampToSelection")]
    pub measure_clamp: bool,
    pub measure_scale_unit: MeasureUnit,
    #[serde(rename = "snapGuidesEnabled")]
    pub snap_guides: bool,

    pub text_font_size: f64,
    /// `System` is the interface font.
    pub text_font_family: String,
    #[serde(rename = "textBgEnabled")]
    pub text_background_enabled: bool,
    #[serde(rename = "textBgColor")]
    pub text_background: Color,
    pub text_outline_enabled: bool,
    pub text_outline_color: Color,
    #[serde(rename = "textGlyphStrokeEnabled")]
    pub text_stroke_enabled: bool,
    #[serde(rename = "textGlyphStrokeColor")]
    pub text_stroke_color: Color,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            tool: Tool::Arrow,
            remember_last_tool: true,
            color: Color::RED,
            opacity: 1.0,
            custom_colors: Vec::new(),
            preset_colors: None,
            stroke_width: 3.0,
            line_style: LineStyle::Solid,
            outline_enabled: false,
            outline_color: Color::WHITE,
            arrow_style: ArrowStyle::Single,
            arrow_reversed: false,
            fill: RectFill::Stroke,
            corner_radius: 0.0,
            pencil_smooth_mode: 1,
            pencil_pressure_enabled: false,
            marker_width: 3.0,
            smart_marker_enabled: false,
            number_size: 3.0,
            number_start_at: 1,
            number_format: NumberFormat::Decimal,
            censor_mode: CensorMode::Pixelate,
            censor_text_only: false,
            enabled_redact_types: None,
            dim_opacity: Annotation::DEFAULT_DIM,
            spotlight_dashed: true,
            loupe_size: 120.0,
            loupe_magnification: 2.0,
            loupe_outline_enabled: false,
            loupe_outline_color: Color::RED,
            stamp_size: 64.0,
            measure_in_points: false,
            measure_clamp: true,
            measure_scale_unit: MeasureUnit::Millimeters,
            snap_guides: true,
            text_font_size: 20.0,
            text_font_family: "System".into(),
            text_background_enabled: false,
            text_background: Color::BLACK.with_alpha(0.5),
            text_outline_enabled: false,
            text_outline_color: Color::WHITE,
            text_stroke_enabled: false,
            text_stroke_color: Color::WHITE,
        }
    }
}

impl Settings {
    /// Keys and names of what the sensitive text search can look for.
    pub const REDACT_TYPES: [(&str, &str); 11] = [
        ("email", "Emails"),
        ("phone", "Phone Numbers"),
        ("ssn", "SSN"),
        ("credit_card", "Credit Cards"),
        ("cvv", "CVV Codes"),
        ("expiry", "Expiry Dates"),
        ("ipv4", "IP Addresses"),
        ("aws_key", "AWS Keys"),
        ("secret_assignment", "Secrets/Tokens"),
        ("hex_key", "Hex Keys"),
        ("bearer", "Bearer Tokens"),
    ];

    /// Reads settings key by key: unknown keys are ignored and unreadable values keep their default.
    pub fn from_json(value: &Value) -> Settings {
        let mut merged = serde_json::to_value(Settings::default()).expect("settings are plain data");
        for (key, value) in value.as_object().into_iter().flatten() {
            if key == "presetColors"
                && let Some(items) = value.as_array()
            {
                let colors: Vec<_> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                    .take(24)
                    .collect();
                merged[key] = serde_json::json!(colors);
                continue;
            }
            if merged.get(key).is_some() {
                let old = std::mem::replace(&mut merged[key], value.clone());
                if serde_json::from_value::<Settings>(merged.clone()).is_err() {
                    merged[key] = old;
                }
            }
        }
        serde_json::from_value::<Settings>(merged).expect("every value was checked").bounded()
    }

    pub fn to_json(&self) -> Value {
        let mut value = serde_json::to_value(self).expect("settings are plain data");
        if self.preset_colors.is_none() {
            value.as_object_mut().unwrap().remove("presetColors");
        }
        value
    }

    fn bounded(mut self) -> Settings {
        for (value, min, max) in [
            (&mut self.opacity, 0.05, 1.0),
            (&mut self.stroke_width, 1.0, 30.0),
            (&mut self.corner_radius, 0.0, 30.0),
            (&mut self.marker_width, 1.0, 30.0),
            (&mut self.number_size, 1.0, 30.0),
            (&mut self.dim_opacity, 0.1, 0.95),
            (&mut self.loupe_size, 40.0, 320.0),
            (&mut self.loupe_magnification, 1.1, 6.0),
            (&mut self.stamp_size, 16.0, 256.0),
            (&mut self.text_font_size, 8.0, 200.0),
        ] {
            *value = value.clamp(min, max);
        }
        self.pencil_smooth_mode = self.pencil_smooth_mode.min(2);
        self.number_start_at = self.number_start_at.clamp(1, 999);
        if matches!(self.tool, Tool::Select | Tool::Crop | Tool::TranslateOverlay | Tool::FilledRectangle) {
            self.tool = Tool::Arrow;
        }
        self
    }
}

/// Colors of the toolbar and of the selection controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub accent: Color,
    pub icon: Color,
    pub background: Color,
}

impl Theme {
    pub const DARK: Theme =
        Theme { accent: Color::rgb(140, 77, 217), icon: Color::WHITE, background: Color::rgb(31, 31, 31) };
    pub const LIGHT: Theme =
        Theme { accent: Color::rgb(140, 77, 217), icon: Color::rgb(38, 38, 38), background: Color::rgb(245, 245, 245) };
}

impl Default for Theme {
    fn default() -> Self {
        Theme::DARK
    }
}

/// Which keys pick tools, and which chords undo and redo.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcuts {
    /// Pressed alone or with Shift.
    pub tools: Vec<(egui::Key, Tool)>,
    pub undo: Vec<egui::KeyboardShortcut>,
    pub redo: Vec<egui::KeyboardShortcut>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        use egui::{Key, KeyboardShortcut, Modifiers};
        Shortcuts {
            tools: vec![
                (Key::V, Tool::Select),
                (Key::P, Tool::Pencil),
                (Key::A, Tool::Arrow),
                (Key::L, Tool::Line),
                (Key::R, Tool::Rectangle),
                (Key::O, Tool::Ellipse),
                (Key::M, Tool::Marker),
                (Key::T, Tool::Text),
                (Key::N, Tool::Number),
                (Key::B, Tool::Pixelate),
                (Key::H, Tool::Highlight),
                (Key::I, Tool::ColorSampler),
                (Key::G, Tool::Stamp),
            ],
            undo: vec![KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)],
            redo: vec![
                KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z),
                KeyboardShortcut::new(Modifiers::COMMAND, Key::Y),
            ],
        }
    }
}

/// Translates an English interface string.
pub type Translate = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// What the host app decides about a canvas.
#[derive(Clone)]
pub struct Config {
    pub theme: Theme,
    pub shortcuts: Shortcuts,
    /// Include the user's configured tool keys in toolbar hints.
    pub show_tool_shortcuts: bool,
    /// The tools on the toolbar, in order.
    pub tools: Vec<Tool>,
    /// Grow the image when an annotation is dropped past its edge. For the editor window, not the overlay.
    pub grow_to_fit: bool,
    /// Put the options row above the tool strip, for a strip at the bottom of a window.
    pub options_above: bool,
    /// Show the censor tool's Auto buttons, which report [`crate::CanvasEvent::Redact`].
    pub auto_redact: bool,
    /// Off, `show` only draws: no selection, drawing or shortcuts.
    pub interactive: bool,
    pub translate: Option<Translate>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: Theme::DARK,
            shortcuts: Shortcuts::default(),
            show_tool_shortcuts: false,
            tools: vec![
                Tool::Select,
                Tool::Pencil,
                Tool::Line,
                Tool::Arrow,
                Tool::Rectangle,
                Tool::Ellipse,
                Tool::Marker,
                Tool::Text,
                Tool::Number,
                Tool::Pixelate,
                Tool::Highlight,
                Tool::Loupe,
                Tool::Stamp,
                Tool::ColorSampler,
                Tool::Measure,
            ],
            grow_to_fit: false,
            options_above: false,
            auto_redact: true,
            interactive: true,
            translate: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_empty_and_partly_damaged_palettes_are_distinct() {
        let empty = Settings::from_json(&serde_json::json!({"presetColors":[]}));
        assert_eq!(empty.preset_colors, Some(Vec::new()));
        assert_eq!(empty.to_json()["presetColors"], serde_json::json!([]));
        let built_in = Settings::from_json(&serde_json::json!({}));
        assert!(built_in.preset_colors.is_none());
        assert!(built_in.to_json().get("presetColors").is_none());
        let saved = Settings::from_json(&serde_json::json!({"presetColors":["0123ab", 0, "abc", "#FFAABB", "556677"]}));
        assert_eq!(saved.to_json()["presetColors"], serde_json::json!(["0123ab", "556677"]));
    }

    #[test]
    fn wpf_tool_preferences_keep_their_names_and_values() {
        let original = serde_json::json!({
            "numberStartAt": 15, "numberFormat": 2, "smartMarkerEnabled": true,
            "pencilPressureEnabled": true, "censorTextOnly": true, "censorMode": 3,
            "loupeSize": 220.0, "loupeOutlineColor": "#FF436386", "customColors": ["BBEE55"],
            "stampSize": 90.0, "textFontFamily": "Calibri", "textFontSize": 18.0,
            "textOutlineEnabled": true, "textOutlineColor": "#FF123456"
        });
        let saved = Settings::from_json(&original).to_json();
        for (key, value) in original.as_object().unwrap() {
            assert_eq!(saved[key], *value, "lost {key}");
        }
    }

    #[test]
    fn settings_read_the_csharp_file_and_survive_damage() {
        let json = serde_json::json!({
            "lastUsedTool": 9, "lastUsedColor": "#FF0A84FF", "currentStrokeWidth": 900, "numberFormat": 44,
            "currentArrowStyle": 5, "textFontFamily": "Georgia", "loupeSize": "big", "unrelated": [1, 2]
        });
        let s = Settings::from_json(&json);
        assert_eq!((s.tool, s.color, s.arrow_style), (Tool::Pixelate, Color::BLUE, ArrowStyle::Sketchy));
        assert_eq!((s.stroke_width, s.number_format, s.loupe_size), (30.0, NumberFormat::Decimal, 120.0));
        assert_eq!(s.text_font_family, "Georgia");
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&Value::Null), Settings::default());
    }
}
