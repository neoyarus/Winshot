//! Opt-in native checks with procedurally drawn fixtures only. These never
//! capture a desktop, contact a network service, or read user documents.
use super::*;
use ab_glyph::{Font, FontArc, ScaleFont, point};
use image::Rgba;
use std::path::PathBuf;

fn label(value: &str) -> Result<RgbaImage> {
    let mut image = RgbaImage::from_pixel(752, 104, Rgba([255; 4]));
    draw_label(&mut image, value, 52., (24., 68.), 0)?;
    Ok(image)
}

fn draw_label(
    image: &mut RgbaImage,
    value: &str,
    size: f32,
    origin: (f32, f32),
    foreground: u8,
) -> Result<()> {
    let path = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/segoeui.ttf");
    let font = FontArc::try_from_vec(std::fs::read(path)?)?;
    let scaled = font.as_scaled(size);
    let mut caret = point(origin.0, origin.1);
    for c in value.chars() {
        let id = scaled.glyph_id(c);
        if let Some(glyph) = scaled.outline_glyph(id.with_scale_and_position(size, caret)) {
            let bounds = glyph.px_bounds();
            glyph.draw(|x, y, coverage| {
                let pixel = &mut image[(bounds.min.x as u32 + x, bounds.min.y as u32 + y)];
                let value =
                    (pixel[0] as f32 * (1. - coverage) + foreground as f32 * coverage) as u8;
                *pixel = Rgba([value, value, value, 255]);
            });
        }
        caret.x += scaled.h_advance(id);
    }
    Ok(())
}

fn ocr_fixture() -> Result<(RgbaImage, Rect)> {
    let mut image = RgbaImage::from_fn(2120, 1500, |_, y| {
        let gray = if y < 750 { 255 } else { 24 };
        Rgba([gray, gray, gray, 255])
    });
    for (text, size, origin, gray) in [
        ("Invoice number 76201", 48., (40., 200.), 0),
        (
            "This text crosses the middle of the selection",
            26.,
            (930., 731.),
            0,
        ),
        ("Dark mode settings", 38., (1250., 900.), 255),
        ("Small print at native size", 16., (40., 1250.), 255),
        ("Crème brûlée déjà vu", 32., (1610., 1480.), 255),
    ] {
        draw_label(&mut image, text, size, origin, gray)?;
    }
    let icons = Rect::new(240, 440, 210, 50);
    for y in icons.y..icons.bottom() {
        for x in icons.x..icons.right() {
            let (dx, dy) = ((x - icons.x) as i32, (y - icons.y) as i32 - 25);
            let circle = ((dx - 26).pow(2) + dy.pow(2) - 16 * 16).abs() < 56;
            let plus = (dx - 98).abs() < 3 && dy.abs() < 15 || dy.abs() < 3 && (dx - 98).abs() < 15;
            let diamond = ((dx - 174).abs() + dy.abs() - 17).abs() < 3;
            if circle || plus || diamond {
                image[(x, y)] = Rgba([30, 30, 30, 255]);
            }
        }
    }
    Ok((image, icons))
}

#[test]
#[ignore = "requires English Windows OCR and the PP-OCRv5 model"]
fn native_mixed_text_preserves_small_print_and_excludes_icons() -> Result<()> {
    assert!(model_available(Model::Text));
    let (image, icons) = ocr_fixture()?;
    let scan = scan_with_languages(&image, &["en-US"])?;
    for expected in ["Invoice number 76201", "Dark mode settings", "Small print"] {
        assert!(scan.text.contains(expected), "{:?}", scan.text);
    }
    assert!(
        scan.lines
            .iter()
            .all(|line| !line.bounds.intersect(icons).valid())
    );
    assert!(
        ocr::recognize(&image, &["en-US"], false)?
            .iter()
            .all(|line| !line.bounds.intersect(icons).valid())
    );
    let icons =
        image::imageops::crop_imm(&image, icons.x, icons.y, icons.width, icons.height).to_image();
    assert!(text_boxes(&icons, &["en-US"])?.is_empty());
    Ok(())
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
