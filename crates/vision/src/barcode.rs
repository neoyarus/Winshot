use crate::{Rect, geometry::tiles, on_white};
use image::RgbaImage;
use rxing::{DecodeHints, helpers::detect_multiple_in_luma_with_hints};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Barcode {
    pub value: String,
    pub bounds: Option<Rect>,
    pub format: String,
}

/// Only offer "Open" for explicit web links. Never open arbitrary URL schemes
/// or filesystem paths extracted from untrusted pictures.
pub fn web_url(payload: &str) -> Option<Url> {
    let text = payload.trim();
    if text.contains(char::is_control) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// Local QR, Micro QR, Data Matrix, Aztec and linear barcode decoding.
pub fn detect_codes(image: &RgbaImage) -> Vec<Barcode> {
    let mut codes: Vec<Barcode> = Vec::new();
    for region in tiles(image.width(), image.height(), 3072, 384) {
        if region.width < 8 || region.height < 8 {
            continue;
        }
        let mut luma = Vec::with_capacity(region.area() as usize);
        for y in region.y..region.bottom() {
            for x in region.x..region.right() {
                let [r, g, b] = on_white(image[(x, y)].0).map(u32::from);
                luma.push(((77 * r + 150 * g + 29 * b + 128) >> 8) as u8);
            }
        }
        // "Try harder" scans every row for 1-D codes. Large desktop shots
        // need bounded work, while a tight selection benefits from that pass.
        let mut hints = DecodeHints {
            TryHarder: Some(region.area() <= 800_000),
            AlsoInverted: Some(true),
            ..Default::default()
        };
        let Ok(found) =
            detect_multiple_in_luma_with_hints(luma, region.width, region.height, &mut hints)
        else {
            continue;
        };
        for code in found {
            let value = code.getText().trim();
            if value.is_empty() || codes.iter().any(|seen| seen.value == value) {
                continue;
            }
            let bounds = code
                .getPoints()
                .iter()
                .map(|p| {
                    let x = (p.x as u32).min(region.width - 1) + region.x;
                    let y = (p.y as u32).min(region.height - 1) + region.y;
                    Rect::new(x, y, 1, 1)
                })
                .reduce(Rect::union);
            codes.push(Barcode {
                value: value.into(),
                bounds,
                format: code.getBarcodeFormat().to_string(),
            });
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use qrcode::{Color, QrCode};

    fn make_qr(text: &str, invert: bool) -> RgbaImage {
        let qr = QrCode::new(text).unwrap();
        render(&qr, invert)
    }

    fn render(qr: &QrCode, invert: bool) -> RgbaImage {
        let side = (qr.width() as u32 + 8) * 6;
        RgbaImage::from_fn(side, side, |x, y| {
            let i = x as usize / 6;
            let j = y as usize / 6;
            let inside = 4..qr.width() + 4;
            let ink =
                inside.contains(&i) && inside.contains(&j) && qr[(i - 4, j - 4)] == Color::Dark;
            let v = if ink ^ invert { 0 } else { 255 };
            Rgba([v, v, v, 255])
        })
    }

    #[test]
    fn micro_qr_next_to_a_standard_symbol() {
        let small =
            QrCode::with_version(b"12345", qrcode::Version::Micro(1), qrcode::EcLevel::L).unwrap();
        let mut image = RgbaImage::from_pixel(640, 260, Rgba([255; 4]));
        image::imageops::overlay(&mut image, &render(&small, false), 80, 124);
        image::imageops::overlay(
            &mut image,
            &make_qr("https://example.com/winshot", false),
            385,
            20,
        );
        let codes = detect_codes(&image);
        assert_eq!(codes.len(), 2, "{codes:?}");
        let micro = codes.iter().find(|c| c.value == "12345").unwrap();
        let area = micro.bounds.unwrap();
        assert!(area.x >= 80 && area.right() < 200 && area.width > 40);
    }

    #[test]
    fn decode_qr_normally_and_inverted() {
        for invert in [true, false] {
            let codes = detect_codes(&make_qr("https://example.org/path?q=rust", invert));
            assert_eq!(codes.len(), 1);
            assert_eq!(codes[0].value, "https://example.org/path?q=rust");
            assert!(codes[0].bounds.unwrap().width > 80);
        }
    }

    #[test]
    fn multiple_symbols_with_duplicates() {
        let mut image = RgbaImage::from_pixel(810, 240, Rgba([255; 4]));
        for (x, text) in [(0, "first"), (270, "second"), (540, "first")] {
            image::imageops::overlay(&mut image, &make_qr(text, false), x, 0);
        }
        let codes = detect_codes(&image);
        assert_eq!(codes.len(), 2, "{codes:?}");
        assert!(codes.iter().any(|code| code.value == "second"));
    }

    #[test]
    fn linear_barcode_on_a_rotated_capture() {
        // EAN-13, leading 4 represented by the L G L L G G parity pattern.
        let bars = concat!(
            "101", "0001101", "0100111", "0101111", "0111101", "0001001", "0110011", "01010",
            "1000010", "1000010", "1000010", "1110100", "1000010", "1100110", "101",
        )
        .as_bytes();
        let image = RgbaImage::from_fn(357, 98, |x, y| {
            let ink =
                (9..89).contains(&y) && (36..321).contains(&x) && bars[x as usize / 3 - 12] == b'1';
            let v = if ink { 0 } else { 255 };
            Rgba([v, v, v, 255])
        });
        for shot in [image::imageops::rotate90(&image), image] {
            let codes = detect_codes(&shot);
            assert_eq!(codes.len(), 1, "{codes:?}");
            assert_eq!(codes[0].value, "4006381333931");
        }
    }

    #[test]
    fn only_web_links_can_open() {
        assert_eq!(
            web_url(" https://example.org/ ").unwrap().host_str(),
            Some("example.org")
        );
        for value in [
            "hello",
            "file:///C:/sample",
            "javascript:alert(0)",
            "//example.org",
            "https://a:b@example.org",
        ] {
            assert!(web_url(value).is_none());
        }
    }
}
