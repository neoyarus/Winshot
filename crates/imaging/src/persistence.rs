//! Read and write the existing project and history keys. Decode each field
//! independently so a corrupt property cannot silently discard the entire edit.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::{Beautify, BeautifyMode, Effects, Preset, STYLE_NAMES};

impl Serialize for Effects {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let c = self.normalized();
        let b = c.beautify.clone().unwrap_or_default();
        json!({
            "effectsPresetRaw": c.preset as u8,
            "effectsBrightness": c.brightness,
            "effectsContrast": c.contrast,
            "effectsSaturation": c.saturation,
            "effectsSharpness": c.sharpness,
            "effectsInvert": c.invert,
            "beautifyEnabled": c.beautify.is_some(),
            "beautifyModeRaw": b.mode as u8,
            "beautifyStyleIndex": b.style_index,
            "beautifyPadding": b.padding,
            "beautifyCornerRadius": b.corner_radius,
            "beautifyShadowRadius": b.shadow_radius,
            "beautifyBackgroundBlur": b.background_blur,
            "beautifyBackgroundEnabled": b.background_enabled,
            "beautifyBackgroundRadius": b.bg_radius,
            "beautifyIsWindowSnap": b.is_window_snap,
        })
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Effects {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let object = Value::deserialize(deserializer)?;
        let number =
            |key: &str, fallback| object[key].as_f64().map(|n| n as f32).unwrap_or(fallback);
        let enabled = |key: &str, fallback| object[key].as_bool().unwrap_or(fallback);
        let mode = match object["beautifyModeRaw"].as_i64() {
            Some(1) => BeautifyMode::Rounded,
            _ => BeautifyMode::Window,
        };
        let style_index = object["beautifyStyleIndex"]
            .as_i64()
            .unwrap_or_default()
            .rem_euclid(STYLE_NAMES.len() as i64) as usize;
        Ok(Effects {
            preset: object["effectsPresetRaw"]
                .as_u64()
                .and_then(|i| Preset::ALL.get(usize::try_from(i).ok()?).copied())
                .unwrap_or_default(),
            brightness: number("effectsBrightness", 0.0),
            contrast: number("effectsContrast", 1.0),
            saturation: number("effectsSaturation", 1.0),
            sharpness: number("effectsSharpness", 0.0),
            invert: enabled("effectsInvert", false),
            beautify: enabled("beautifyEnabled", false).then(|| Beautify {
                mode,
                style_index,
                padding: number("beautifyPadding", 48.0),
                corner_radius: number("beautifyCornerRadius", 10.0),
                shadow_radius: number("beautifyShadowRadius", 20.0),
                bg_radius: number("beautifyBackgroundRadius", 0.0),
                is_window_snap: enabled("beautifyIsWindowSnap", false),
                background_blur: number("beautifyBackgroundBlur", 0.0),
                background_enabled: enabled("beautifyBackgroundEnabled", true),
            }),
        }
        .normalized())
    }
}
