//! Local Windows OCR, barcode recognition, redaction and segmentation.
//!
//! The public entry points block. Call them from a worker thread. Only an
//! explicit call to [`translate`] sends text to a network service.
mod barcode;
mod faces;
mod geometry;
mod inference;
mod ocr;
mod pii;
#[cfg(test)]
mod smoke;
mod text;
mod translate;

use anyhow::{Result, ensure};
use image::{GenericImageView, Rgba, RgbaImage, imageops};

pub use barcode::{Barcode, detect_codes, web_url};
pub use geometry::{Line, Rect, Word};
pub use inference::{
    DeviceTiming, Model, device_timing_worker, model_available, prepare_redaction,
    remove_background,
};
pub use pii::{PII_TYPES, pii_areas};
pub use translate::{
    LANGUAGES, TranslationOverlay, translate, translate_while, translation_overlays,
};

#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub text: String,
    pub codes: Vec<String>,
    /// Word byte offsets are relative to `text` here, and to each line's
    /// text in `lines`. Rectangles are always in original image pixels.
    pub words: Vec<Word>,
    pub lines: Vec<Line>,
    pub barcodes: Vec<Barcode>,
}

impl Scan {
    pub fn copy_text(&self) -> String {
        if self.text.trim().is_empty() {
            self.codes.join("\n")
        } else {
            self.text.clone()
        }
    }

    fn new(lines: Vec<Line>, barcodes: Vec<Barcode>) -> Self {
        let mut text = String::new();
        let mut words = Vec::new();
        for line in &lines {
            if !text.is_empty() {
                text.push('\n');
            }
            words.extend(line.words.iter().cloned().map(|mut word| {
                word.start += text.len();
                word
            }));
            text.push_str(&line.text);
        }
        let codes = barcodes.iter().map(|code| code.value.clone()).collect();
        Self {
            text,
            codes,
            words,
            lines,
            barcodes,
        }
    }
}

pub(crate) fn check_image(image: &RgbaImage) -> Result<()> {
    ensure!(
        image.width() > 0 && image.height() > 0,
        "The selection is empty."
    );
    Ok(())
}

/// Read on the same white canvas used by the editor. A fully transparent
/// pixel can still have non-zero RGB, which must never leak into OCR.
pub(crate) fn on_white([r, g, b, alpha]: [u8; 4]) -> [u8; 3] {
    if alpha == 255 {
        return [r, g, b];
    }
    [r, g, b].map(|v| 255 - (((255 - v) as u16 * alpha as u16 + 127) / 255) as u8)
}

/// Composite each source sample before resizing. Averaging straight RGBA
/// first would let RGB from fully transparent pixels affect visible edges.
pub(crate) fn resize_visible(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    struct Visible<'a>(&'a RgbaImage);
    impl GenericImageView for Visible<'_> {
        type Pixel = Rgba<u8>;
        fn dimensions(&self) -> (u32, u32) {
            self.0.dimensions()
        }
        fn get_pixel(&self, x: u32, y: u32) -> Rgba<u8> {
            let [r, g, b] = on_white(self.0[(x, y)].0);
            Rgba([r, g, b, 255])
        }
    }
    let source = Visible(image);
    // imageops::resize allocates source_width × output_height RGBA32F as
    // scratch. Bound the temporary storage for horizontal scroll captures.
    if image.width() as u64 * height as u64 > 16_777_216 {
        return RgbaImage::from_fn(width, height, |x, y| {
            imageops::sample_bilinear(
                &source,
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            )
            .unwrap_or(Rgba([255; 4]))
        });
    }
    imageops::resize(&source, width, height, imageops::FilterType::Triangle)
}

pub fn scan(image: &RgbaImage) -> Result<Scan> {
    scan_with_languages(image, &[])
}

/// Unpadded line boxes for smart marker and text-only censor gestures.
pub fn text_boxes(image: &RgbaImage, preferred: &[&str]) -> Result<Vec<[f32; 4]>> {
    check_image(image)?;
    Ok(ocr::recognize(image, preferred, false)?
        .into_iter()
        .map(|line| line.bounds.xywh())
        .collect())
}

/// Windows profile languages, additional application choices, then English.
/// QR recognition is independent of the installed OCR language packs.
pub fn scan_with_languages(image: &RgbaImage, preferred: &[&str]) -> Result<Scan> {
    check_image(image)?;
    std::thread::scope(|scope| {
        let codes = scope.spawn(|| detect_codes(image));
        let result = ocr::recognize(image, preferred, true);
        let barcodes = codes.join().unwrap_or_default();
        let lines = match result {
            Ok(lines) => lines,
            Err(_) if !barcodes.is_empty() => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(Scan::new(lines, barcodes))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redaction {
    Pii,
    Text,
    Faces,
    People,
}

/// Padded, clipped source rectangles for the editable censor tool.
/// Automatic detection is best-effort. Always review the result before sharing.
pub fn redact_areas(image: &RgbaImage, mode: Redaction) -> Result<Vec<Rect>> {
    redact_with_options(image, mode, None, &[])
}

/// `None` enables all [`PII_TYPES`]. An empty list enables none.
pub fn redact_with_options(
    image: &RgbaImage,
    mode: Redaction,
    enabled: Option<&[&str]>,
    preferred: &[&str],
) -> Result<Vec<Rect>> {
    redact_with_options_scaled(image, mode, enabled, preferred, 1.)
}

/// Censor margins in the Windows editor are specified in DIPs. Return
/// outward-rounded, clipped pixel rectangles for the canvas at its own scale.
pub fn redact_with_options_scaled(
    image: &RgbaImage,
    mode: Redaction,
    enabled: Option<&[&str]>,
    preferred: &[&str],
    scale: f64,
) -> Result<Vec<Rect>> {
    check_image(image)?;
    let padding = redaction_padding(mode, scale);
    let boxes = match mode {
        Redaction::Pii => {
            if enabled == Some(&[]) {
                return Ok(Vec::new());
            }
            pii_areas(&ocr::recognize(image, preferred, true)?, enabled)
        }
        Redaction::Text => ocr::recognize(image, preferred, false)?
            .into_iter()
            .map(|line| line.bounds)
            .collect(),
        Redaction::Faces => faces::detect(image)?,
        Redaction::People => faces::people(image)?,
    };
    Ok(boxes
        .into_iter()
        .map(|area| area.pad(padding, image.dimensions()))
        .filter(|area| area.valid())
        .collect())
}

fn redaction_padding(mode: Redaction, scale: f64) -> u32 {
    let scale = if scale.is_finite() && scale > 0. {
        scale
    } else {
        1.
    };
    let margin = match mode {
        Redaction::Text | Redaction::Pii => 2.,
        Redaction::Faces | Redaction::People => 4.,
    };
    (scale * margin).ceil() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn censor_margins_follow_source_dpi_and_round_outward() {
        assert_eq!(redaction_padding(Redaction::Text, 1.), 2);
        assert_eq!(redaction_padding(Redaction::Pii, 1.25), 3);
        assert_eq!(redaction_padding(Redaction::Faces, 1.5), 6);
        assert_eq!(redaction_padding(Redaction::People, 2.), 8);
        assert_eq!(redaction_padding(Redaction::People, f64::NAN), 4);
        assert!(
            redact_with_options_scaled(&RgbaImage::new(2, 2), Redaction::Pii, Some(&[]), &[], 2.)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn copy_prefers_ocr_and_falls_back_to_code_payloads() {
        let mut scan = Scan {
            text: "detected text\n".into(),
            codes: vec!["first".into(), "second".into()],
            ..Default::default()
        };
        assert_eq!(scan.copy_text(), "detected text\n");
        scan.text = "  ".into();
        assert_eq!(scan.copy_text(), "first\nsecond");
    }

    #[test]
    fn offsets_index_utf8_in_both_flat_and_nested_observations() {
        let lines = ["語", "📷", "foo"].map(|s| Line {
            text: s.to_owned(),
            bounds: Rect::default(),
            words: vec![Word {
                text: s.to_owned(),
                start: 0,
                bounds: Rect::default(),
            }],
        });
        let result = Scan::new(lines.to_vec(), Vec::new());
        for word in result.words {
            assert_eq!(
                &result.text[word.start..word.start + word.text.len()],
                word.text
            );
        }
        assert_eq!(result.lines[2].words[0].start, 0);
    }

    #[test]
    fn transparency_does_not_expose_hidden_rgb() {
        assert_eq!(on_white([0, 5, 222, 0]), [255; 3]);
        assert_eq!(on_white([0, 20, 255, 128]), [127, 137, 255]);
        let mut image = RgbaImage::from_pixel(2, 1, Rgba([255; 4]));
        image[(0, 0)] = Rgba([0, 0, 0, 0]);
        assert_eq!(resize_visible(&image, 1, 1)[(0, 0)], Rgba([255; 4]));
    }

    #[test]
    fn oversized_resize_uses_bounded_scratch() {
        let strip = RgbaImage::from_pixel(16_385, 1, Rgba([0, 9, 122, 255]));
        let result = resize_visible(&strip, 1, 1024);
        assert!(result.pixels().all(|p| p.0 == [0, 9, 122, 255]));
    }

    #[test]
    fn zero_area_captures_are_rejected_before_inference() {
        let empty = RgbaImage::new(0, 1);
        assert!(scan(&empty).is_err());
        assert!(remove_background(&empty).is_err());
        assert!(redact_areas(&empty, Redaction::People).is_err());
    }
}
