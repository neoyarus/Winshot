//! Global defaults use different keys from the editable project. Opening a
//! history item must not make that item's look the user's capture default.
use super::*;
use winshot_imaging::{BeautifyMode, Preset, STYLE_NAMES};

#[derive(Default)]
pub struct Appearance {
    /// Keep the user's choices when the frame checkbox is off.
    pub frame: Beautify,
    /// A disabled frame belongs to the document only after loading one or
    /// choosing it in the editor. A global picker default is not a layer.
    pub(super) owns_frame: bool,
    pub custom: bool,
    /// The last picture is still selectable after switching to a gradient.
    pub picture: Option<Arc<RgbaImage>>,
    /// Keep an imported WPF PNG byte-for-byte until the picture changes.
    encoded: Option<(std::sync::Weak<RgbaImage>, String)>,
    pub adjustments_changed: bool,
    pub frame_changed: bool,
}

const IMAGE: &str = "beautifyCustomBgImageData";
const MAX_CUSTOM_PNG: usize = 64 * 1024 * 1024;

pub(crate) fn reset_for_capture(prefs: &mut Prefs) {
    if !prefs.flag("rememberLastTool", true) {
        for key in [
            "lastUsedTool",
            "effectsPreset",
            "effectsBrightness",
            "effectsContrast",
            "effectsSaturation",
            "effectsSharpness",
            "rustEffects",
        ] {
            prefs.remove(key);
        }
        prefs.set("beautifyEnabled", false);
    }
}

fn read_frame(prefs: &Prefs, old: &Effects) -> (Beautify, bool) {
    let saved = old.beautify.clone().unwrap_or_default();
    let style = prefs.int("beautifyStyleIndex", saved.style_index as i32);
    let value = |key, fallback: f32| prefs.num(key, f64::from(fallback)) as f32;
    let frame = Beautify {
        mode: if prefs.int("beautifyMode", saved.mode as i32) == 1 {
            BeautifyMode::Rounded
        } else {
            BeautifyMode::Window
        },
        style_index: style.max(0) as usize % STYLE_NAMES.len(),
        padding: value("beautifyPadding", saved.padding),
        corner_radius: value("beautifyCornerRadius", saved.corner_radius),
        shadow_radius: value("beautifyShadowRadius", saved.shadow_radius),
        background_blur: value("beautifyBgBlur", saved.background_blur),
        background_enabled: prefs.flag("beautifyBackgroundEnabled", saved.background_enabled),
        bg_radius: 0.,
        is_window_snap: false,
    };
    (frame.normalized(), style == -1)
}

impl Appearance {
    pub(super) fn for_editor(
        prefs: &Prefs,
        saved: Option<Beautify>,
        background: Option<&Arc<RgbaImage>>,
        png: Option<String>,
    ) -> Self {
        let owns_frame = saved.is_some();
        let (frame, custom) = if let Some(frame) = saved {
            (frame, background.is_some())
        } else {
            read_frame(
                prefs,
                &prefs.get::<Effects>("rustEffects").unwrap_or_default(),
            )
        };
        let encoded = background
            .zip(png)
            .map(|(image, png)| (Arc::downgrade(image), png));
        Self {
            frame,
            owns_frame,
            custom,
            picture: background.cloned(),
            encoded,
            ..Default::default()
        }
    }

    pub(super) fn encoded_picture(&self, picture: &Arc<RgbaImage>) -> Result<String> {
        if let Some((original, png)) = &self.encoded
            && original.as_ptr() == Arc::as_ptr(picture)
        {
            return Ok(png.clone());
        }
        Ok(STANDARD.encode(encode_image(picture, &Export::default())?))
    }

    pub fn picture(&mut self, prefs: &Prefs) -> Option<Arc<RgbaImage>> {
        if self.picture.is_none() {
            let raw = prefs.text(IMAGE, "");
            if raw.is_empty() || raw.len() > MAX_CUSTOM_PNG.div_ceil(3) * 4 {
                return None;
            }
            let bytes = STANDARD.decode(raw).ok()?;
            self.picture = Some(Arc::new(winshot_storage::decode_png(&bytes).ok()?.0));
        }
        self.picture.clone()
    }

    pub fn set_enabled(
        &mut self,
        effects: &mut Effects,
        background: &mut Option<Arc<RgbaImage>>,
        enabled: bool,
        window: bool,
        prefs: &Prefs,
    ) {
        if enabled {
            self.owns_frame = true;
            self.frame.is_window_snap = window;
            effects.beautify = Some(self.frame.clone());
            *background = if self.custom {
                self.picture(prefs)
            } else {
                None
            };
            self.custom = background.is_some();
        } else if let Some(frame) = effects.beautify.take() {
            self.owns_frame = true;
            self.frame = frame;
            self.custom = background.is_some();
            if let Some(last) = background.take() {
                self.picture = Some(last);
            }
        }
        self.frame_changed = true;
    }

    pub fn remember(&self, prefs: &mut Prefs, effects: &Effects) {
        if self.adjustments_changed {
            prefs.set("effectsPreset", effects.preset as u8);
            prefs.set("effectsBrightness", effects.brightness);
            prefs.set("effectsContrast", effects.contrast);
            prefs.set("effectsSaturation", effects.saturation);
            prefs.set("effectsSharpness", effects.sharpness);
        }
        if self.frame_changed {
            let b = effects.beautify.as_ref().unwrap_or(&self.frame);
            prefs.set("beautifyEnabled", effects.beautify.is_some());
            prefs.set("beautifyMode", b.mode as u8);
            prefs.set(
                "beautifyStyleIndex",
                if self.custom {
                    -1
                } else {
                    b.style_index as i32
                },
            );
            prefs.set("beautifyPadding", b.padding);
            prefs.set("beautifyCornerRadius", b.corner_radius);
            prefs.set("beautifyShadowRadius", b.shadow_radius);
            prefs.set("beautifyBgBlur", b.background_blur);
            prefs.set("beautifyBackgroundEnabled", b.background_enabled);
        }
    }
}

impl Document {
    pub(super) fn restore_defaults(&mut self, prefs: &Prefs) {
        if !prefs.flag("rememberLastTool", true) {
            return;
        }
        // Retain saved settings from the first Rust build where the native
        // Winshot key isn't present. Invert is a command, never a preset.
        let old = prefs.get::<Effects>("rustEffects").unwrap_or_default();
        let preset = prefs.int("effectsPreset", old.preset as i32);
        self.effects = Effects {
            preset: Preset::ALL
                .get(preset as usize)
                .copied()
                .unwrap_or_default(),
            brightness: prefs.num("effectsBrightness", old.brightness.into()) as f32,
            contrast: prefs.num("effectsContrast", old.contrast.into()) as f32,
            saturation: prefs.num("effectsSaturation", old.saturation.into()) as f32,
            sharpness: prefs.num("effectsSharpness", old.sharpness.into()) as f32,
            ..Default::default()
        }
        .normalized();
        if prefs.flag("beautifyEnabled", old.beautify.is_some()) {
            self.appearance.set_enabled(
                &mut self.effects,
                &mut self.background,
                true,
                false,
                prefs,
            );
            self.appearance.frame_changed = false;
        }
    }

    pub fn pick_frame_picture(&mut self, path: std::path::PathBuf) {
        self.cancel_pending();
        self.pending = Some(Pending {
            key: self.canvas.base_id(),
            message: "Loading image…",
            task: Task::start(move || {
                let image = load_image(&path)?;
                let png = encode_image(&image, &Export::default())?;
                ensure!(
                    png.len() <= MAX_CUSTOM_PNG,
                    "This image exceeds the 64 MiB limit for custom backgrounds"
                );
                Ok(Change::Picture(image, STANDARD.encode(png)))
            }),
        });
    }

    pub(super) fn apply_picture(&mut self, app: &mut Host, image: RgbaImage, png: String) {
        app.prefs.set(IMAGE, png);
        self.appearance.encoded = None;
        self.appearance.picture = Some(Arc::new(image));
        self.swatches.truncate(STYLE_NAMES.len());
        self.appearance.custom = true;
        self.appearance.frame = self
            .effects
            .beautify
            .clone()
            .unwrap_or_else(|| self.appearance.frame.clone());
        self.appearance.frame.background_enabled = true;
        self.appearance.set_enabled(
            &mut self.effects,
            &mut self.background,
            true,
            self.is_window,
            &app.prefs,
        );
        self.invalidate_preview();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::Paths;
    use image::Rgba;

    fn capture(prefs: &Prefs) -> Document {
        Document::capture(RgbaImage::new(28, 30), 1., Source::default(), prefs).unwrap()
    }

    #[test]
    fn reads_original_adjustments_without_a_frame_and_writes_the_original_keys() {
        let mut prefs = Prefs::default();
        prefs.set("effectsPreset", 3);
        prefs.set("effectsBrightness", 0.25);
        prefs.set("beautifyMode", 1);
        prefs.set("beautifyBgBlur", 21);
        prefs.set("beautifyPadding", 83);
        let mut doc = capture(&prefs);
        assert_eq!(doc.effects.preset, Preset::Sepia);
        assert_eq!(doc.effects.brightness, 0.25);
        assert!(doc.effects.beautify.is_none());
        doc.appearance
            .set_enabled(&mut doc.effects, &mut doc.background, true, false, &prefs);
        let b = doc.effects.beautify.as_mut().unwrap();
        assert_eq!(b.mode, BeautifyMode::Rounded);
        assert_eq!((b.padding, b.background_blur), (83., 21.));
        b.padding = 52.;
        doc.effects.preset = Preset::Vivid;
        doc.appearance.adjustments_changed = true;
        doc.appearance.remember(&mut prefs, &doc.effects);
        assert_eq!(prefs.int("effectsPreset", -1), 7);
        assert_eq!(prefs.num("beautifyPadding", 0.), 52.);
        assert!(prefs.flag("beautifyEnabled", false));
        assert_eq!(capture(&prefs).effects, doc.effects);
        prefs.set("rememberLastTool", false);
        reset_for_capture(&mut prefs);
        assert!(capture(&prefs).effects.is_identity());
        assert_eq!(prefs.num("beautifyPadding", 0.), 52.);
        assert!(prefs.get::<u8>("effectsPreset").is_none());
    }

    #[test]
    fn a_saved_background_survives_disabling_the_frame_and_a_project_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true)?;
        let picture = RgbaImage::from_pixel(36, 48, Rgba([110, 200, 222, 255]));
        let png = STANDARD.encode(encode_image(&picture, &Export::default())?);
        let mut doc = capture(&host.prefs);
        doc.apply_picture(&mut host, picture.clone(), png);
        doc.appearance.remember(&mut host.prefs, &doc.effects);
        let mut reopened = capture(&host.prefs);
        assert_eq!(reopened.background.as_deref(), Some(&picture));
        let project = reopened.project()?;
        assert_eq!(project.edit["beautifyStyleIndex"], -1);
        let mut editor = Document::from_project(project, &host.prefs, true)?;
        assert_eq!(editor.background.as_deref(), Some(&picture));
        editor.appearance.set_enabled(
            &mut editor.effects,
            &mut editor.background,
            false,
            false,
            &host.prefs,
        );
        let plain = editor.project()?;
        assert_eq!(plain.composite(), &plain.image);
        assert_eq!(plain.edit["beautifyEnabled"], false);
        assert_eq!(plain.edit["beautifyStyleIndex"], -1);
        assert!(plain.edit["customBeautifyBackgroundPNG"].is_string());
        let mut editor = Document::from_project(
            Project::from_bytes(&plain.to_bytes()?)?,
            &Prefs::default(),
            true,
        )?;
        assert!(editor.effects.beautify.is_none());
        assert!(editor.background.is_none());
        assert!(!editor.dirty());
        editor.appearance.set_enabled(
            &mut editor.effects,
            &mut editor.background,
            true,
            false,
            &host.prefs,
        );
        assert_eq!(editor.background.as_deref(), Some(&picture));
        assert!(editor.dirty());
        Ok(())
    }

    #[test]
    fn disabled_wpf_frame_survives_adjustments_without_inheriting_capture_defaults() -> Result<()> {
        let custom = RgbaImage::from_pixel(6, 9, Rgba([153, 71, 57, 235]));
        // Re-encoding at the default 96 DPI would change this PNG.
        let png = STANDARD.encode(encode_image(
            &custom,
            &Export {
                source_scale: 1.5,
                ..Default::default()
            },
        )?);
        let mut original = Project::new(RgbaImage::from_pixel(54, 31, Rgba([15, 40, 45, 255])));
        original.edit = json!({
            "effectsBrightness": 0.2, "beautifyEnabled": false, "beautifyPadding": 83.,
            "beautifyModeRaw": 1, "beautifyStyleIndex": -1, "beautifyIsWindowSnap": true,
            "beautifyBackgroundBlur": 7., "beautifyShadowRadius": 25., "beautifyCornerRadius": 13.,
            "customBeautifyBackgroundPNG": png
        });
        let mut prefs = Prefs::default();
        prefs.set("beautifyEnabled", true);
        prefs.set("beautifyStyleIndex", 6);
        prefs.set("beautifyPadding", 39.);
        let mut doc = Document::from_project(original, &prefs, true)?;
        assert!(doc.is_window && !doc.dirty());
        assert!(doc.background.is_none() && doc.effects.beautify.is_none());
        assert_eq!(doc.size(), (54, 31));
        let saved = doc.project()?;
        assert_eq!(saved.edit["customBeautifyBackgroundPNG"], png);
        assert_eq!(saved.edit["beautifyPadding"], 83.);
        assert_eq!(saved.edit["beautifyEnabled"], false);
        assert_eq!(saved.edit["beautifyIsWindowSnap"], true);
        assert_eq!(saved.composite(), &doc.effects.adjust(&saved.image));
        let mut doc =
            Document::from_project(Project::from_bytes(&saved.to_bytes()?)?, &prefs, true)?;
        doc.appearance.set_enabled(
            &mut doc.effects,
            &mut doc.background,
            true,
            doc.is_window,
            &prefs,
        );
        let b = doc.effects.beautify.as_ref().unwrap();
        assert_eq!(b.mode, BeautifyMode::Rounded);
        assert_eq!(
            (
                b.padding,
                b.corner_radius,
                b.shadow_radius,
                b.background_blur
            ),
            (83., 13., 25., 7.)
        );
        assert!(b.is_window_snap);
        assert_eq!(doc.background.as_deref(), Some(&custom));
        assert_eq!(capture(&prefs).effects.beautify.unwrap().padding, 39.);
        Ok(())
    }

    #[test]
    fn reselected_window_status_reaches_an_inactive_frame() -> Result<()> {
        let prefs = Prefs::default();
        let mut doc = capture(&prefs);
        doc.effects.brightness = 0.2;
        doc.is_window = true;
        let project = doc.project()?;
        assert_eq!(project.edit["beautifyIsWindowSnap"], true);
        let mut reopened = Document::from_project(project, &prefs, true)?;
        assert!(reopened.is_window && !reopened.dirty());
        reopened.is_window = false;
        assert!(reopened.dirty());
        assert_eq!(reopened.project()?.edit["beautifyIsWindowSnap"], false);
        Ok(())
    }

    #[test]
    fn picker_thumbnail_alone_does_not_embed_a_private_default_background() -> Result<()> {
        let custom = RgbaImage::from_pixel(38, 26, Rgba([23, 159, 66, 255]));
        let mut prefs = Prefs::default();
        prefs.set(
            IMAGE,
            STANDARD.encode(encode_image(&custom, &Export::default())?),
        );
        prefs.set("beautifyStyleIndex", -1);
        prefs.set("beautifyEnabled", false);
        let mut doc = capture(&prefs);
        assert_eq!(doc.appearance.picture(&prefs).as_deref(), Some(&custom));
        assert!(!doc.dirty());
        let plain = doc.project()?;
        assert!(plain.edit.is_null() && !plain.has_edits());
        doc.effects.brightness = 0.1;
        let adjusted = doc.project()?;
        assert!(adjusted.edit.get("customBeautifyBackgroundPNG").is_none());
        Ok(())
    }

    #[test]
    fn completed_save_marks_only_the_snapshot_that_was_written() -> Result<()> {
        let prefs = Prefs::default();
        let mut doc = capture(&prefs);
        doc.appearance
            .set_enabled(&mut doc.effects, &mut doc.background, true, false, &prefs);
        doc.effects.beautify.as_mut().unwrap().padding = 59.;
        doc.appearance
            .set_enabled(&mut doc.effects, &mut doc.background, false, false, &prefs);
        let written = doc.save_state();
        doc.canvas.redact(2, 2, 10, 10);
        doc.mark_saved(written.clone());
        assert!(doc.dirty());
        doc.canvas.undo();
        assert!(!doc.dirty());
        doc.appearance.frame.padding = 45.;
        doc.mark_saved(written.clone());
        assert!(doc.dirty());
        doc.appearance.frame.padding = 59.;
        assert!(!doc.dirty());
        doc.appearance.picture = Some(Arc::new(RgbaImage::new(2, 2)));
        doc.appearance.custom = true;
        doc.mark_saved(written);
        assert!(doc.dirty());
        doc.saved();
        assert!(!doc.dirty());
        doc.effects.saturation = 0.4;
        assert!(doc.dirty());
        Ok(())
    }

    #[test]
    fn opening_a_project_does_not_replace_capture_defaults() {
        let mut prefs = Prefs::default();
        prefs.set("beautifyEnabled", false);
        prefs.set("effectsBrightness", 0.35);
        let before = prefs.clone();
        let mut project = Project::new(RgbaImage::new(1, 1));
        project.edit = json!({"beautifyEnabled":true, "effectsBrightness":-0.25});
        let doc = Document::from_project(project, &prefs, true).unwrap();
        doc.appearance.remember(&mut prefs, &doc.effects);
        assert_eq!(prefs, before);
    }
}
