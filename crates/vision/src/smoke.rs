//! Opt-in native checks with procedurally drawn fixtures only. These never
//! capture a desktop, contact a network service, or read user documents.
use super::*;
use ab_glyph::{Font, FontArc, ScaleFont, point};
use image::Rgba;
use std::path::PathBuf;

fn label(value: &str) -> Result<RgbaImage> {
    let path = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/segoeui.ttf");
    let font = FontArc::try_from_vec(std::fs::read(path)?)?;
    let scaled = font.as_scaled(52.);
    let mut image = RgbaImage::from_pixel(752, 104, Rgba([255; 4]));
    let mut caret = point(24., 68.);
    for c in value.chars() {
        let id = scaled.glyph_id(c);
        if let Some(glyph) = scaled.outline_glyph(id.with_scale_and_position(52., caret)) {
            let bounds = glyph.px_bounds();
            glyph.draw(|x, y, coverage| {
                let value = ((1. - coverage) * 255.) as u8;
                image[(bounds.min.x as u32 + x, bounds.min.y as u32 + y)] =
                    Rgba([value, value, value, 255]);
            });
        }
        caret.x += scaled.h_advance(id);
    }
    Ok(image)
}

#[test]
#[ignore = "requires an installed Windows English OCR language pack"]
fn native_scan_and_pii() -> Result<()> {
    let image = label("Contact:    jane@example.com")?;
    let result = scan_with_languages(&image, &["en-US"])?;
    assert!(result.text.to_lowercase().contains("example"), "{result:?}");
    let areas = pii_areas(&result.lines, Some(&["email"]));
    assert_eq!(areas.len(), 1, "{result:?}");
    assert!(areas[0].x > 120 && areas[0].width > 200, "{result:?}");
    for word in result.words {
        assert_eq!(
            word.text,
            result.text[word.start..word.start + word.text.len()]
        );
        assert!(word.bounds.right() <= image.width() && word.bounds.bottom() <= image.height());
    }
    // On some language packs Windows returns one compound word for this
    // tighter label. Redaction must include the full email in either case.
    let joined = label("Contact jane@example.com")?;
    let areas = redact_with_options(&joined, Redaction::Pii, Some(&["email"]), &["en-US"])?;
    assert!(
        areas
            .iter()
            .any(|area| area.x <= 180 && area.right() >= 500),
        "{areas:?}"
    );
    Ok(())
}

#[test]
#[ignore = "requires Windows face analysis support"]
fn native_face_fallback() -> Result<()> {
    let image = label("Winshot")?;
    assert!(ocr::windows_faces(&image)?.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires the PP-OCRv5 text model and ONNX Runtime"]
fn local_text_network() -> Result<()> {
    let areas = text::detect(&label("Winshot recognition test")?)?;
    assert!(
        areas.iter().any(|area| area.width > 90 && area.height > 15),
        "{areas:?}"
    );
    Ok(())
}

#[test]
#[ignore = "requires ISNet and ONNX Runtime"]
fn local_subject_mask() -> Result<()> {
    let image = RgbaImage::from_fn(312, 240, |x, y| {
        let d = (x as i32 - 156).pow(2) + (y as i32 - 120).pow(2);
        if d < 72 * 72 {
            Rgba([205, (d / 100) as u8, 32, 240])
        } else {
            Rgba([242, 248, 255, 255])
        }
    });
    let output = remove_background(&image)?;
    assert_eq!(output.dimensions(), image.dimensions());
    assert!(output[(156, 120)][3] > 200);
    assert!(output[(8, 8)][3] < 30);
    assert!(
        output
            .pixels()
            .zip(image.pixels())
            .all(|(a, b)| a[3] <= b[3])
    );
    Ok(())
}

#[test]
#[ignore = "requires an installed Windows English OCR language pack"]
fn native_scroll_geometry_and_selection_bounds() -> Result<()> {
    // Both the stitched screenshot and its OCR geometry exceed Windows'
    // per-pass limit. Check the second label remains near its original edge.
    let mut screenshot = RgbaImage::from_pixel(768, 10_192, Rgba([255; 4]));
    image::imageops::overlay(&mut screenshot, &label("First section")?, 0, 15);
    image::imageops::overlay(&mut screenshot, &label("Last section")?, 0, 10_056);
    let lines = ocr::recognize(&screenshot, &["en-US"], false)?;
    let last = lines
        .iter()
        .find(|line| line.text.to_lowercase().contains("last"))
        .unwrap_or_else(|| {
            panic!("Last section is missing from {lines:?}");
        });
    assert!((10_080..10_120).contains(&last.bounds.y), "{last:?}");
    assert!(last.bounds.x < 38);
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.text.to_lowercase().contains("last"))
            .count(),
        1
    );
    Ok(())
}

#[test]
#[ignore = "requires the models and ONNX Runtime"]
fn a_loaded_model_is_used_again_from_another_thread() -> Result<()> {
    let image = RgbaImage::from_fn(640, 480, |x, y| {
        Rgba([(x / 3) as u8, (y / 2) as u8, 90, 255])
    });
    let time = || {
        let (start, picture) = (std::time::Instant::now(), image.clone());
        let result = std::thread::spawn(move || remove_background(&picture)).join();
        (result.unwrap(), start.elapsed())
    };
    let (first, loading) = time();
    let (second, ready) = time();
    assert_eq!(first?.as_raw(), second?.as_raw());
    assert!(ready < loading, "{ready:?} after {loading:?}");
    println!("{loading:?} with loading, {ready:?} without");
    Ok(())
}
