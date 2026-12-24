//! Annotation JSON, in the C# app's format.

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::ImageFormat;
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::sync::Arc;

use crate::color::Color;
use crate::geom::{Pt, Rect, pt};
use crate::measure::MeasureCalibration;
use crate::model::*;
use crate::rtf;

const MAX_COORDINATE: f64 = 1_000_000.0;
const MAX_PIXELS: u64 = 128 * 1024 * 1024;

fn color(c: Color) -> Value {
    json!(c.components())
}
fn point(p: Pt) -> Value {
    json!([p.x, p.y])
}
fn rect(r: Rect) -> Value {
    json!([r.x, r.y, r.w, r.h])
}

fn encode_png(picture: &Picture) -> Result<Cow<'_, [u8]>> {
    if let Some(png) = picture.original_png() {
        return Ok(Cow::Borrowed(png));
    }
    let mut png = std::io::Cursor::new(Vec::new());
    picture.image().write_to(&mut png, ImageFormat::Png)?;
    Ok(Cow::Owned(png.into_inner()))
}

fn png(p: &Option<Picture>) -> Result<Option<Value>> {
    p.as_ref().map(|p| Ok(Value::String(BASE64.encode(encode_png(p)?)))).transpose()
}

// A WPF pHYs chunk for 192 dpi (7,559 pixels per metre), including the CRC.
const DPI_192: &[u8] =
    &[0, 0, 0, 9, b'p', b'H', b'Y', b's', 0, 0, 0x1d, 0x87, 0, 0, 0x1d, 0x87, 1, 0x8f, 0xe5, 0xf1, 0x65];

fn snapshot_png(p: &Option<Picture>, rect: Option<Rect>) -> Result<Option<Value>> {
    if let (Some(image), Some(rect)) = (p, rect)
        && image.original_png().is_none()
        && (rect.w * 2.0 - f64::from(image.width())).abs() < 1.
        && (rect.h * 2.0 - f64::from(image.height())).abs() < 1.
    {
        let mut bytes = encode_png(image)?.into_owned();
        // The PNG signature and fixed-size IHDR occupy the first 33 bytes.
        bytes.splice(33..33, DPI_192.iter().copied());
        return Ok(Some(Value::String(BASE64.encode(bytes))));
    }
    png(p)
}

// Generate the known names from the writer, including nullable fields that it
// omits. A cleared picture, text run or baked censor must never be recovered
// from an earlier copy of the input object.
macro_rules! annotation_codec {
    ($a:ident => [$(($key:literal, $value:expr)),+ $(,)?]) => {
        fn known_field(key: &str) -> bool {
            matches!(key, $($key)|+)
        }

        pub(crate) fn encode($a: &Annotation) -> Result<Value> {
            let mut fields = $a.extra_fields.as_deref().cloned().unwrap_or_default();
            for (key, value) in [$(($key, $value)),+] {
                if let Some(value) = value {
                    fields.insert(key.to_owned(), value);
                }
            }
            Ok(Value::Object(fields))
        }
    };
}

annotation_codec! {
    a => [
        ("tool", Some(json!(a.tool as i32))),
        ("startX", Some(json!(a.start.x))),
        ("startY", Some(json!(a.start.y))),
        ("endX", Some(json!(a.end.x))),
        ("endY", Some(json!(a.end.y))),
        ("colorRGBA", Some(color(a.color))),
        ("strokeWidth", Some(json!(a.stroke_width))),
        ("text", a.text.as_ref().map(|t| json!(t))),
        ("attributedTextRTF", a.rich_text.as_ref().map(|r| json!(BASE64.encode(rtf::write(r))))),
        ("fontSize", Some(json!(a.font_size))),
        ("isBold", Some(json!(a.bold))),
        ("isItalic", Some(json!(a.italic))),
        ("isUnderline", Some(json!(a.underline))),
        ("isStrikethrough", Some(json!(a.strikethrough))),
        ("textDrawRect", a.text_rect.map(rect)),
        ("textBgColorRGBA", a.text_background.map(color)),
        ("textOutlineColorRGBA", a.text_outline.map(color)),
        ("textGlyphStrokeColorRGBA", a.text_stroke.map(color)),
        ("textAlignment", Some(json!(a.align as i32))),
        ("fontFamilyName", a.font_family.as_ref().map(|f| json!(&**f))),
        ("textImagePNG", snapshot_png(&a.text_image, a.text_rect)?),
        ("number", a.number.map(|n| json!(n))),
        ("numberFormat", Some(json!(a.number_format as i32))),
        ("points", a.points.as_ref().map(|p| p.iter().copied().map(point).collect())),
        ("pressures", a.pressures.as_ref().map(|p| json!(p))),
        ("controlPointXY", a.control.map(point)),
        ("anchorPoints", a.anchors.as_ref().map(|p| p.iter().copied().map(point).collect())),
        ("rotation", Some(json!(a.rotation))),
        ("isRounded", a.is_rounded.then_some(json!(true))),
        ("rectCornerRadius", Some(json!(a.corner_radius))),
        ("lineStyle", Some(json!(a.line_style as i32))),
        ("arrowStyle", Some(json!(a.arrow_style as i32))),
        ("arrowReversed", Some(json!(a.arrow_reversed))),
        ("rectFillStyle", Some(json!(a.fill as i32))),
        ("outlineColorRGBA", a.outline_color.map(color)),
        ("stampImagePNG", png(&a.stamp)?),
        ("isCaptureStamp", a.is_image_layer.then_some(json!(true))),
        ("bakedBlurPNG", snapshot_png(&a.baked, (a.tool.is_censor() && a.effective_censor() == CensorMode::Pixelate).then(|| a.bounds()))?),
        ("loupeMagnification", Some(json!(a.loupe_magnification))),
        ("loupeSourceRect", a.loupe_source.map(rect)),
        ("loupeOutlineEnabled", Some(json!(a.loupe_outline))),
        ("measureInPoints", Some(json!(a.measure_in_points))),
        ("measureCalibration", a.calibration.map(|c| json!(c))),
        ("censorMode", Some(json!(a.censor_mode as i32))),
        ("groupID", a.group.as_ref().map(|g| json!(g))),
        ("randomSeed", Some(json!(a.random_seed))),
        ("dimOpacity", Some(json!(a.dim_opacity))),
    ]
}

// Keep unknown settings, but never carry copies of document data into a layer
// (including a pasted one), even when nested inside an extension object.
fn has_payload(key: &str, value: &Value) -> bool {
    const CONTENT: &[&str] = &[
        "edit",
        "editState",
        "annotations",
        "image",
        "raw",
        "flattened",
        "rawPixels",
        "bakedPixels",
        "text",
        "richText",
        "attributedTextRTF",
        "textImagePNG",
        "stampImagePNG",
        "bakedBlurPNG",
        "customBeautifyBackgroundPNG",
    ];
    (!key.is_empty() && CONTENT.iter().any(|name| key.eq_ignore_ascii_case(name)))
        || match value {
            Value::Object(map) => map.iter().any(|(k, v)| has_payload(k, v)),
            Value::Array(items) => items.iter().any(|v| has_payload("", v)),
            _ => false,
        }
}

fn extra_fields(fields: &Map<String, Value>) -> Option<Arc<Map<String, Value>>> {
    let extra: Map<_, _> = fields
        .iter()
        .filter(|(k, v)| !known_field(k) && !has_payload(k, v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (!extra.is_empty()).then(|| Arc::new(extra))
}

struct Fields<'a>(&'a Map<String, Value>);

impl Fields<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }
    fn number(&self, key: &str, range: (f64, f64), fallback: f64) -> f64 {
        self.get(key).and_then(Value::as_f64).map_or(fallback, |v| v.clamp(range.0, range.1))
    }
    fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
    fn raw(&self, key: &str) -> i64 {
        self.get(key).and_then(Value::as_i64).unwrap_or(-1)
    }
    fn text(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }
    fn color(&self, key: &str) -> Option<Color> {
        let list = self.get(key)?.as_array()?;
        let v: Option<Vec<f64>> = list.iter().take(4).map(Value::as_f64).collect();
        Some(match v.as_deref() {
            Some([r, g, b, a]) => Color::from_components(*r, *g, *b, *a),
            _ => Color::rgb(255, 0, 0),
        })
    }
    fn rect(&self, key: &str) -> Option<Rect> {
        match numbers(self.get(key)?)?[..] {
            [x, y, w, h] if w >= 0.0 && h >= 0.0 => Some(Rect::new(x, y, w, h)),
            _ => None,
        }
    }
    /// Pictures and rich text are all or nothing: losing a censor's pixels would uncover what it hides.
    fn payload(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let Some(value) = self.get(key) else { return Ok(None) };
        let text = value.as_str().with_context(|| format!("{key} is not base64"))?;
        if text.len() > limit.div_ceil(3) * 4 {
            bail!("{key} is too large");
        }
        let bytes = BASE64.decode(text).with_context(|| format!("{key} is not base64"))?;
        if bytes.len() > limit {
            bail!("{key} is too large");
        }
        Ok(Some(bytes))
    }
    fn picture(&self, key: &str, remaining: &mut u64) -> Result<Option<Picture>> {
        let Some(bytes) = self.payload(key, 128 * 1024 * 1024)? else { return Ok(None) };
        if !complete_png(&bytes) {
            bail!("{key} is not a complete single PNG");
        }
        let reader = || image::ImageReader::with_format(std::io::Cursor::new(&bytes), ImageFormat::Png);
        let (w, h) = reader().into_dimensions().with_context(|| format!("{key} is not a PNG"))?;
        *remaining = remaining.checked_sub(u64::from(w) * u64::from(h)).context("too many embedded pixels")?;
        let image = reader().decode().with_context(|| format!("{key} is damaged"))?;
        Ok(Some(Picture::new(image.into_rgba8(), Some(bytes.into_boxed_slice()))))
    }
}

/// A decoder can return the first frame without reading the last chunk.
/// Match WPF's SavedCaptureValidation before preserving the original bytes.
fn complete_png(bytes: &[u8]) -> bool {
    let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else { return false };
    if !rest.starts_with(b"\0\0\0\rIHDR") {
        return false;
    }
    let mut pixels = false;
    while let Some((header, body)) = rest.split_first_chunk::<8>() {
        let length = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        let Some(next) = body.get(length.saturating_add(4)..) else { return false };
        match &header[4..] {
            b"acTL" => return false,
            b"IDAT" => pixels = true,
            b"IEND" => return pixels && length == 0 && next.is_empty(),
            _ => {}
        }
        rest = next;
    }
    false
}

fn numbers(value: &Value) -> Option<Vec<f64>> {
    value.as_array()?.iter().map(|v| v.as_f64().filter(|v| v.abs() <= MAX_COORDINATE)).collect()
}

fn read_point(value: &Value) -> Option<Pt> {
    match numbers(value)?[..] {
        [x, y] => Some(pt(x, y)),
        _ => None,
    }
}

/// Projects and clipboard data take the same all-or-nothing path. Check the
/// amount of work before changing the canvas or baking any legacy censors.
pub(crate) fn decode_all<T>(value: &Value, wrap: impl Fn(Annotation) -> T) -> Result<Vec<T>> {
    let list = value.as_array().context("annotations must be a list")?;
    if list.len() > 128 * 1024 {
        bail!("too many annotation layers");
    }
    let mut pictures = MAX_PIXELS;
    let mut censors = MAX_PIXELS;
    let mut annotations = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let a = decode_layer(value, &mut pictures).with_context(|| format!("annotation {index}"))?;
        if a.tool.is_censor() {
            // Keep in sync with effects::bake. A tiny JSON rectangle can request a large raster.
            let bounds = a.bounds();
            if bounds.w * bounds.h > MAX_PIXELS as f64 {
                bail!("censor {index} is too large");
            }
            let pixels = crate::effects::baked_pixels(&a);
            censors = censors.checked_sub(pixels).context("too many censor pixels")?;
        }
        annotations.push(wrap(a));
    }
    Ok(annotations)
}

fn decode_layer(value: &Value, pictures: &mut u64) -> Result<Annotation> {
    let f = Fields(value.as_object().context("an annotation must be an object")?);
    let tool = f.get("tool").and_then(Value::as_i64).context("an annotation needs a tool")?;
    let tool = Tool::from_raw(tool).with_context(|| format!("unknown tool {tool}"))?;
    let coordinate = |key| f.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let start = pt(coordinate("startX"), coordinate("startY"));
    let end = pt(coordinate("endX"), coordinate("endY"));
    if [start.x, start.y, end.x, end.y].iter().any(|v| v.abs() > MAX_COORDINATE) {
        bail!("coordinates are out of range");
    }
    let text = f.text("text");
    if text.is_some_and(|t| t.len() > rtf::MAX_BYTES) {
        bail!("text is too long");
    }
    let ink = f.color("colorRGBA").unwrap_or(Color::rgb(255, 0, 0));
    let mut a = Annotation::new(tool, start, end, ink, f.number("strokeWidth", (0.0, 1024.0), 3.0));
    a.line_style = LineStyle::from_raw(f.raw("lineStyle")).unwrap_or_default();
    a.outline_color = f.color("outlineColorRGBA");
    a.rotation = f.number("rotation", (-1e6, 1e6), 0.0);
    a.control = f.get("controlPointXY").and_then(read_point);
    a.anchors = f.get("anchorPoints").and_then(Value::as_array).map(|v| v.iter().filter_map(read_point).collect());
    a.arrow_style = ArrowStyle::from_raw(f.raw("arrowStyle")).unwrap_or_default();
    a.arrow_reversed = f.flag("arrowReversed");
    if let Some(seed) = f.get("randomSeed").and_then(Value::as_u64).filter(|s| *s > 0) {
        a.random_seed = seed.min(u32::MAX as u64) as u32;
    }
    a.fill = RectFill::from_raw(f.raw("rectFillStyle")).unwrap_or_default();
    a.corner_radius = f.number("rectCornerRadius", (0.0, 1024.0), 0.0);
    a.is_rounded = f.flag("isRounded");
    if let Some(points) = f.get("points").and_then(Value::as_array) {
        let pressures = f.get("pressures").and_then(Value::as_array);
        let kept: Vec<(usize, Pt)> = points.iter().enumerate().filter_map(|(i, p)| Some((i, read_point(p)?))).collect();
        let pressure =
            |i: usize| pressures.and_then(|p| p.get(i)).and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0);
        a.pressures = pressures.map(|_| kept.iter().map(|(i, _)| pressure(*i)).collect());
        a.points = Some(kept.into_iter().map(|(_, p)| p).collect());
    }
    a.text = text.map(str::to_owned);
    a.rich_text = match f.payload("attributedTextRTF", rtf::MAX_BYTES)? {
        Some(bytes) => Some(rtf::read(&bytes).context("attributedTextRTF is damaged")?),
        None => None,
    };
    a.text_image = f.picture("textImagePNG", pictures)?.filter(|_| tool == Tool::Text || !a.has_text());
    a.text_rect = f.rect("textDrawRect");
    a.font_family = f.text("fontFamilyName").map(Into::into);
    a.font_size = f.number("fontSize", (1.0, 4096.0), 20.0);
    a.bold = f.flag("isBold");
    a.italic = f.flag("isItalic");
    a.underline = f.flag("isUnderline");
    a.strikethrough = f.flag("isStrikethrough");
    a.align = TextAlign::from_raw(f.raw("textAlignment")).unwrap_or_default();
    a.text_background = f.color("textBgColorRGBA");
    a.text_outline = f.color("textOutlineColorRGBA");
    a.text_stroke = f.color("textGlyphStrokeColorRGBA");
    a.number = f.get("number").and_then(Value::as_i64).and_then(|n| n.try_into().ok());
    a.number_format = NumberFormat::from_raw(f.raw("numberFormat")).unwrap_or_default();
    a.stamp = f.picture("stampImagePNG", pictures)?;
    a.is_image_layer = f.flag("isCaptureStamp");
    if a.is_image_layer && tool == Tool::Loupe {
        bail!("a loupe cannot be part of its own magnified image");
    }
    a.censor_mode = CensorMode::from_raw(f.raw("censorMode")).unwrap_or_default();
    a.baked = f.picture("bakedBlurPNG", pictures)?;
    a.loupe_magnification = f.number("loupeMagnification", (0.1, 100.0), 2.0);
    a.loupe_source = f.rect("loupeSourceRect");
    a.loupe_outline = f.flag("loupeOutlineEnabled");
    a.measure_in_points = f.flag("measureInPoints");
    a.calibration = f
        .get("measureCalibration")
        .and_then(|c| serde_json::from_value::<MeasureCalibration>(c.clone()).ok())
        .filter(|c| c.is_valid());
    let dim = f.get("dimOpacity").and_then(Value::as_f64).filter(|d| *d > 0.0);
    a.dim_opacity = dim.map_or(Annotation::DEFAULT_DIM, |d| d.min(1.0));
    a.group =
        f.text("groupID").filter(|value| windows_core::GUID::try_from(*value).is_ok()).map(str::to_ascii_lowercase);
    a.extra_fields = extra_fields(f.0);
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(value: &Value) -> Result<Annotation> {
        let mut remaining = MAX_PIXELS;
        decode_layer(value, &mut remaining)
    }

    #[test]
    fn layers_share_the_picture_and_generated_censor_budgets() -> Result<()> {
        let picture = Picture::from(image::RgbaImage::new(2, 2));
        let layer = json!({"tool":Tool::Stamp, "stampImagePNG": BASE64.encode(encode_png(&picture)?)});
        let mut pixels = 7;
        decode_layer(&layer, &mut pixels)?;
        assert_eq!(pixels, 3);
        assert!(decode_layer(&layer, &mut pixels).is_err());
        // Decoding checks dimensions only. No large bitmap is allocated.
        let erase = json!({"tool": Tool::Pixelate, "censorMode": CensorMode::Erase, "endX":8192, "endY":8192});
        assert!(decode_all(&json!([erase, erase]), drop).is_ok());
        assert!(decode_all(&json!([erase, erase, erase]), drop).is_err());
        Ok(())
    }

    fn populated() -> Annotation {
        let picture: Picture = image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 255])).into();
        let style = TextStyle { bold: true, font_size: Some(24.4), ..TextStyle::default() };
        let mut a = Annotation::new(Tool::Arrow, pt(12.5, 34.25), pt(150.0, 130.0), Color::BLUE, 7.0);
        a.line_style = LineStyle::Dotted;
        a.outline_color = Some(Color::PINK);
        a.rotation = -0.35;
        a.points = Some(vec![pt(10.0, 20.0), pt(40.0, 25.0), pt(60.0, 30.0)]);
        a.pressures = Some(vec![0.2, 0.5, 0.9]);
        a.control = Some(pt(40.0, 60.0));
        a.anchors = Some(vec![pt(5.0, 10.0), pt(22.0, 35.0), pt(90.0, 80.0)]);
        a.arrow_style = ArrowStyle::Sketchy;
        a.arrow_reversed = true;
        a.random_seed = 44;
        a.fill = RectFill::StrokeAndFill;
        a.corner_radius = 11.0;
        a.is_rounded = true;
        a.text = Some("Rich\ntext".into());
        a.rich_text = Some(RichText::plain("Rich\ntext", style, TextAlign::Center));
        a.text_rect = Some(Rect::new(7.0, 5.0, 160.0, 45.0));
        a.font_family = Some("Segoe UI".into());
        a.font_size = 32.0;
        (a.bold, a.italic, a.underline, a.strikethrough) = (true, true, true, true);
        a.align = TextAlign::Center;
        a.text_background = Some(Color::WHITE);
        a.text_outline = Some(Color::BLACK);
        a.text_stroke = Some(Color::GREEN);
        a.number = Some(27);
        a.number_format = NumberFormat::Alpha;
        a.stamp = Some(picture.clone());
        a.is_image_layer = true;
        a.censor_mode = CensorMode::Erase;
        a.baked = Some(picture);
        a.loupe_magnification = 2.8;
        a.loupe_source = Some(Rect::new(50.0, 58.0, 40.0, 45.0));
        a.loupe_outline = true;
        a.measure_in_points = true;
        a.calibration = Some(MeasureCalibration { points_per_unit: 2.5, unit: crate::measure::MeasureUnit::Inches });
        a.dim_opacity = 0.72;
        a.group = Some("0c864c56-2a7b-46a3-8fff-6c4193c1dbe3".into());
        a
    }

    #[test]
    fn every_property_survives_a_round_trip() {
        let original = populated();
        let mut restored = decode(&encode(&original).unwrap()).unwrap();
        assert_ne!(restored.id, original.id);
        for (saved, loaded) in [(&original.stamp, &mut restored.stamp), (&original.baked, &mut restored.baked)] {
            assert_eq!(saved.as_ref().unwrap().image(), loaded.as_ref().unwrap().image());
            *loaded = saved.clone();
        }
        restored.id = original.id;
        assert_eq!(restored, original);
    }

    #[test]
    fn extensions_never_restore_old_content_after_an_edit() -> Result<()> {
        let mut old = encode(&populated())?;
        old["futureStyle"] = json!({"method":3, "enabled":true});
        old["textImagePNG"] = old["stampImagePNG"].clone();
        old["edit"] = json!({"customBeautifyBackgroundPNG": "removed"});
        old["unrecognizedBackup"] = json!([{"bakedBlurPNG": "removed"}]);
        old["Text"] = json!("removed");
        let mut layer = decode(&old)?;
        assert_eq!(layer.extra_fields.as_deref().unwrap().len(), 1);
        layer.text = Some("Replacement".into());
        layer.rich_text = None;
        layer.baked = None;
        layer.stamp = None;
        layer.is_image_layer = false;
        layer.points = None;
        layer.pressures = None;
        layer.group = None;
        let updated = encode(&layer)?;
        assert_eq!(updated["futureStyle"], old["futureStyle"]);
        assert_eq!(updated["text"], "Replacement");
        for key in [
            "Text",
            "edit",
            "unrecognizedBackup",
            "attributedTextRTF",
            "textImagePNG",
            "stampImagePNG",
            "bakedBlurPNG",
            "isCaptureStamp",
            "points",
            "pressures",
            "groupID",
        ] {
            assert!(updated.get(key).is_none(), "{key} survived a change that removed it");
        }
        layer.text = None;
        assert!(encode(&layer)?.get("text").is_none());
        Ok(())
    }

    #[test]
    fn damaged_numbers_fall_back_and_points_keep_their_pressure() {
        let a = decode(&json!({
            "tool": 0, "fontSize": "NaN", "strokeWidth": "Infinity", "rotation": "NaN", "dimOpacity": -1,
            "points": [[0, 0], [42], [10, 10], null, [15, 19]], "pressures": [0.2, 0.8, 0.9],
            "anchorPoints": [[1, 2, 3], [3, 4]], "colorRGBA": [9, -1, 0, 5], "textDrawRect": [0, 0, -4, 7],
            "loupeMagnification": "NaN", "controlPointXY": [3], "arrowStyle": 999, "future": {"field": true}
        }))
        .unwrap();
        assert_eq!(a.points, Some(vec![pt(0.0, 0.0), pt(10.0, 10.0), pt(15.0, 19.0)]));
        assert_eq!(a.pressures, Some(vec![0.2, 0.9, 1.0]));
        assert_eq!(a.anchors, Some(vec![pt(3.0, 4.0)]));
        assert_eq!((a.color, a.stroke_width, a.font_size), (Color::rgb(255, 0, 0), 3.0, 20.0));
        assert_eq!((a.dim_opacity, a.loupe_magnification), (0.55, 2.0));
        assert_eq!((a.control, a.text_rect, a.arrow_style), (None, None, ArrowStyle::Single));
        assert_ne!(a.random_seed, 0);
    }

    #[test]
    fn embedded_png_metadata_survives_and_incomplete_files_are_rejected() -> Result<()> {
        let picture = Picture::from(image::RgbaImage::new(32, 24));
        let mut png = encode_png(&picture)?.into_owned();
        // pHYs for a 192 dpi WPF bitmap (7,559 pixels per metre).
        png.splice(33..33, DPI_192.iter().copied());
        let record = |png: &[u8]| json!({"tool":Tool::Stamp,"stampImagePNG":BASE64.encode(png)});
        let layer = decode(&record(&png))?;
        assert_eq!(encode(&layer)?["stampImagePNG"], record(&png)["stampImagePNG"]);
        assert!(decode(&record(&png[..png.len() - 5])).is_err());
        png.push(0);
        assert!(decode(&record(&png)).is_err());
        Ok(())
    }

    #[test]
    fn a_damaged_censor_is_an_error_instead_of_a_gap() {
        for payload in [json!(false), json!("invalid base64"), json!("AAAA")] {
            assert!(decode(&json!({"tool": 9, "bakedBlurPNG": payload})).is_err());
        }
        assert!(decode(&json!({"startX": 9})).is_err());
        assert!(decode(&json!({"tool": 999})).is_err());
        assert!(decode(&json!({"tool": 1, "startX": 9_999_999_999i64})).is_err());
        assert!(decode(&json!({"tool": Tool::Loupe, "isCaptureStamp":true})).is_err());
    }
}
