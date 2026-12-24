use image::{Rgba, RgbaImage};
use serde_json::json;
use std::collections::HashSet;
use winshot_imaging::*;

fn sample() -> RgbaImage {
    RgbaImage::from_raw(
        4,
        2,
        vec![
            70, 42, 110, 255, 30, 150, 240, 255, 210, 91, 18, 139, 251, 233, 210, 255, 12, 31, 14,
            255, 92, 84, 77, 255, 57, 63, 61, 255, 137, 164, 87, 255,
        ],
    )
    .unwrap()
}

#[test]
fn presets_are_distinct_and_preserve_alpha() {
    let image = sample();
    let mut seen = HashSet::new();
    for preset in Preset::ALL {
        let effects = Effects {
            preset,
            ..Effects::default()
        };
        let adjusted = effects.adjust(&image);
        assert_eq!(image.dimensions(), adjusted.dimensions());
        assert!(seen.insert(adjusted.as_raw().clone()), "{}", preset.name());
        for (a, b) in image.pixels().zip(adjusted.pixels()) {
            assert_eq!(a[3], b[3]);
            if matches!(preset, Preset::Noir | Preset::Mono) {
                assert_eq!(b[0], b[1]);
                assert_eq!(b[0], b[2]);
            }
        }
        assert_eq!(preset.swatch(31).dimensions(), (31, 31));
    }
    assert_eq!(Effects::default().render(&image), image);
    let vivid = Effects {
        preset: Preset::Vivid,
        ..Default::default()
    };
    let sliders = Effects {
        brightness: 0.4,
        contrast: 1.2,
        saturation: 1.5,
        ..vivid.clone()
    };
    assert_eq!(vivid.render(&image), sliders.render(&image));
    assert_ne!(
        Effects {
            sharpness: 0.75,
            ..Default::default()
        }
        .adjust(&image),
        image
    );
    let inverse = Effects {
        invert: true,
        ..Default::default()
    };
    assert_eq!(inverse.adjust(&inverse.adjust(&image)), image);
}

#[test]
fn original_project_keys_and_lenient_bounds() {
    let mut object = json!({
        "effectsPresetRaw":3,
        "effectsSharpness":3.0,
        "effectsBrightness":"corrupt",
        "effectsSaturation":0.6,
        "effectsContrast":-10.0,
        "beautifyEnabled":true,
        "beautifyStyleIndex":-1,
        "beautifyModeRaw":1,
        "beautifyBackgroundBlur":90,
        "beautifyIsWindowSnap":true,
        "beautifyShadowRadius":12.5
    });
    let effects: Effects = serde_json::from_value(object.clone()).unwrap();
    assert_eq!(effects.preset, Preset::Sepia);
    assert_eq!(effects.brightness, 0.0);
    assert_eq!(effects.sharpness, 2.0);
    assert_eq!(effects.contrast, 0.5);
    assert_eq!(effects.saturation, 0.6);
    let b = effects.beautify.as_ref().unwrap();
    assert!(b.is_window_snap && b.background_enabled);
    assert_eq!(b.mode, BeautifyMode::Rounded);
    assert_eq!(b.style_index, 47);
    assert_eq!(b.background_blur, 50.0);
    assert_eq!(b.shadow_radius, 12.5);
    let saved = serde_json::to_value(&effects).unwrap();
    assert_eq!(saved["effectsPresetRaw"], 3);
    assert_eq!(saved["beautifyModeRaw"], 1);
    assert_eq!(serde_json::from_value::<Effects>(saved).unwrap(), effects);
    object["effectsPresetRaw"] = json!(800);
    assert_eq!(
        serde_json::from_value::<Effects>(object).unwrap().preset,
        Preset::None
    );
    assert_eq!(
        serde_json::from_value::<Effects>(json!({})).unwrap(),
        Effects::default()
    );
    let nonfinite = Effects {
        brightness: f32::NAN,
        contrast: f32::INFINITY,
        ..Default::default()
    };
    assert_eq!(nonfinite.normalized(), Effects::default());
}

#[test]
fn snapping_uses_origin_scale_span_and_support() {
    let image = RgbaImage::from_fn(40, 30, |x, y| {
        let mut v = if x >= 25 { 175 } else { 50 };
        if y >= 18 {
            v += 50;
        }
        if y == 17 && x == 12 {
            v = 255;
        }
        Rgba([v, v, v, 255])
    });
    let index = BoundarySnapIndex::new(&image).unwrap();
    let rect = [5.0, 15.0, 20.0, 15.0];
    let v = index.nearest_vertical(rect, 17.0, 17.0, 26.0, 3.0).unwrap();
    let h = index
        .nearest_horizontal(rect, 24.5, 6.0, 23.0, 3.0)
        .unwrap();
    assert_eq!((v.pixel_boundary, v.view_position), (25, 17.5));
    assert_eq!((h.pixel_boundary, h.view_position), (18, 24.0));
    assert!(
        index
            .nearest_vertical(rect, 11.0, 15.0, 29.0, 2.0)
            .is_none()
    );
    assert_eq!(index.vertical(24.5, 23.0, 12.0, 4.0), Some(25));
    assert_eq!(index.horizontal(19.0, 5.0, 33.0, 4.0), Some(18));
    assert_eq!(index.vertical(24.0, f32::NAN, 29.0, 2.0), None);
    assert!(
        index
            .nearest_vertical([0.0; 4], 11.0, 15.0, 29.0, 2.0)
            .is_none()
    );
    assert!(BoundarySnapIndex::new(&RgbaImage::new(1, 1)).is_none());
}

#[test]
fn catalog_indices_match_saved_files_and_have_no_triangle_seams() {
    assert_eq!(STYLE_NAMES.len(), 48);
    assert_eq!(STYLE_NAMES[0], "Ultraviolet");
    assert_eq!(STYLE_NAMES[17], "Ember Glow");
    let mut images = HashSet::new();
    for (i, name) in STYLE_NAMES.iter().enumerate() {
        let swatch = style_swatch(i, 53);
        assert!(swatch.pixels().all(|p| p[3] == 255), "{name}");
        assert!(images.insert(swatch.into_raw()), "{name}");
    }
    assert_eq!(style_swatch(48, 13), style_swatch(0, 13));
}

#[test]
fn dpi_placement_chrome_and_content_are_pixel_exact() {
    let image = RgbaImage::from_pixel(320, 160, Rgba([255; 4]));
    let style = Beautify::default();
    assert_eq!(style.content_origin(1.0), (48, 76));
    let output = style.render(&image, None, 2.0).unwrap();
    assert_eq!(output.dimensions(), (512, 408));
    assert_eq!(output[(200, 200)], Rgba([255; 4]));
    assert_eq!(output[(124, 124)], Rgba([255, 97, 89, 255]));
    assert_eq!(output[(164, 124)], Rgba([255, 191, 64, 255]));
    assert_eq!(output[(204, 124)], Rgba([76, 204, 89, 255]));
    assert!(output.pixels().all(|p| p[3] == 255));
    assert!(
        Beautify {
            padding: 1024.0,
            ..Default::default()
        }
        .render(&image, None, 8.0)
        .is_err()
    );
}

#[test]
fn transparent_padding_retains_cast_shadow_but_transparent_subjects_cast_none() {
    let original = RgbaImage::from_pixel(128, 90, Rgba([255; 4]));
    for (mode, snapped) in [
        (BeautifyMode::Window, false),
        (BeautifyMode::Window, true),
        (BeautifyMode::Rounded, false),
    ] {
        let mut config = Beautify {
            mode,
            padding: 42.0,
            is_window_snap: snapped,
            background_enabled: false,
            ..Default::default()
        };
        let rendered = config.render(&original, None, 1.0).unwrap();
        let below = config.content_origin(1.0).1 + 95;
        assert_eq!(rendered[(0, 0)][3], 0);
        assert_eq!(rendered[(60, 100)][3], 255);
        assert!((1..=254).contains(&rendered[(95, below)][3]));
        config.shadow_radius = 0.0;
        assert_eq!(
            config.render(&original, None, 1.0).unwrap()[(95, below)][3],
            0
        );
        config.background_enabled = true;
        assert_eq!(config.render(&original, None, 1.0).unwrap()[(0, 0)][3], 255);
    }
    let config = Beautify {
        mode: BeautifyMode::Rounded,
        background_enabled: false,
        ..Default::default()
    };
    let clear = config.render(&RgbaImage::new(128, 90), None, 1.0).unwrap();
    assert!(clear.pixels().all(|p| p[3] == 0));
}

#[test]
fn custom_background_center_crops_and_blurs_without_losing_alpha() {
    let source = sample();
    let bg = RgbaImage::from_fn(40, 6, |x, _| {
        if !(10..30).contains(&x) {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 127, 255, 140])
        }
    });
    let style = Beautify {
        mode: BeautifyMode::Rounded,
        padding: 2.0,
        shadow_radius: 0.0,
        background_blur: 2.0,
        ..Default::default()
    };
    let rendered = style.render(&source, Some(&bg), 1.0).unwrap();
    assert_eq!(rendered.dimensions(), (8, 6));
    assert_eq!(rendered[(0, 0)], Rgba([0, 128, 255, 140]));
}

#[test]
fn previews_respect_budget_even_for_tiny_or_tall_images() {
    let original = RgbaImage::from_pixel(384, 216, Rgba([120, 170, 205, 255]));
    let mut config = Effects {
        preset: Preset::Instant,
        ..Default::default()
    };
    assert_eq!(config.preview(&original, 128).dimensions(), (128, 72));
    config.beautify = Some(Beautify::default());
    for budget in [1, 3, 8, 57, 128, 4096] {
        let output = config.preview(&original, budget);
        assert!(output.width().max(output.height()) <= budget);
    }
    assert_eq!(
        config.preview(&RgbaImage::new(1, 4800), 1).dimensions(),
        (1, 1)
    );
    assert_eq!(
        config.preview(&RgbaImage::new(0, 0), 1).dimensions(),
        (0, 0)
    );
}
