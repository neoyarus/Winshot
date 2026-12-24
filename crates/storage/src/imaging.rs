use crate::{NameContext, files};
use anyhow::{Context, Result, anyhow, ensure};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, RgbaImage};
use png::DeflateCompression;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Limits for each project image, sidecar and embedded stamp.
pub(crate) const MAX_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_PIXELS: u64 = 128 * 1024 * 1024;
const COMPACT_PNG: DeflateCompression = DeflateCompression::Level(1);
const FAST_PNG: DeflateCompression = DeflateCompression::FdeflateUltraFast;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Png,
    #[serde(alias = "jpg")]
    Jpeg,
    Webp,
    Heic,
    Avif,
}

impl Format {
    pub const ALL: [Self; 5] = [Self::Png, Self::Jpeg, Self::Heic, Self::Webp, Self::Avif];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Heic => "heic",
            Self::Avif => "avif",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Heic => "HEIC",
            Self::Avif => "AVIF",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Heic => "image/heic",
            Self::Avif => "image/avif",
        }
    }

    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        match path
            .as_ref()
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            "heic" | "heif" => Some(Self::Heic),
            "avif" => Some(Self::Avif),
            _ => None,
        }
    }

    /// HEIF support varies with installed Windows codecs. Some codecs silently
    /// substitute HEIC for AVIF, so test the container brand and decode a frame.
    pub fn available(self) -> bool {
        #[cfg(windows)]
        {
            static HEIC: OnceLock<bool> = OnceLock::new();
            static AVIF: OnceLock<bool> = OnceLock::new();
            let cached = match self {
                Self::Heic => &HEIC,
                Self::Avif => &AVIF,
                _ => return true,
            };
            *cached.get_or_init(|| {
                let probe = RgbaImage::from_pixel(256, 256, image::Rgba([255; 4]));
                crate::wic::encode(&probe, self, 85, None, 96.)
                    .and_then(|data| crate::wic::decode(&data))
                    .is_ok_and(|(image, _)| image.dimensions() == probe.dimensions())
            })
        }
        #[cfg(not(windows))]
        {
            !matches!(self, Self::Heic | Self::Avif)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Export {
    pub format: Format,
    /// Compression quality in percent, clamped to 10..=100.
    pub quality: u8,
    /// Divide dimensions by this factor for a 1x export. Use 1 to keep all pixels.
    pub scale: f32,
    /// Physical pixels per DIP of the original capture, independent of resizing.
    pub source_scale: f32,
    pub embed_srgb: bool,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            format: Format::Png,
            quality: 85,
            scale: 1.0,
            source_scale: 1.0,
            embed_srgb: true,
        }
    }
}

impl Export {
    fn output_scale(self) -> f32 {
        if (self.scale > 1. && self.scale.is_finite()) || !(0.25..=8.).contains(&self.source_scale)
        {
            1.
        } else {
            self.source_scale
        }
    }
}

pub(crate) fn check_dimensions(width: u32, height: u32) -> Result<()> {
    let area = u64::from(width) * u64::from(height);
    ensure!(
        (1..=MAX_PIXELS).contains(&area),
        "Unsupported image dimensions ({width} × {height})."
    );
    Ok(())
}

/// Decode an image by signature, applying EXIF orientation to imported images.
pub fn load_image(path: impl AsRef<Path>) -> Result<RgbaImage> {
    load_image_with_scale(path).map(|(image, _)| image)
}

/// Keep physical size on mixed-DPI displays when reopening a saved screenshot.
pub fn load_image_with_scale(path: impl AsRef<Path>) -> Result<(RgbaImage, f32)> {
    let data = files::read_file(path.as_ref(), MAX_PIXELS * 4)?;
    decode_image_with_scale(&data)
}

/// The same decoder is used for file imports and encoded clipboard data.
pub fn decode_image_with_scale(data: &[u8]) -> Result<(RgbaImage, f32)> {
    ensure!(
        data.len() as u64 <= MAX_PIXELS * 4,
        "Encoded image is too large."
    );
    #[cfg(windows)]
    // ISO-BMFF (HEIC/AVIF) and JPEG XR (.jxr or .wdp) use Windows codecs.
    if data.get(4..8) == Some(b"ftyp") || data.starts_with(b"II\xbc\x01") {
        return crate::wic::decode(data).context("Install the Windows image codec for this file.");
    }
    Ok((decode(data, true)?, encoded_scale(data).unwrap_or(1.)))
}

pub(crate) fn dpi_scale(dpi: f64) -> Option<f32> {
    let scale = dpi / 96.;
    (0.25..=8.)
        .contains(&scale)
        .then(|| ((scale * 1000.).round() / 1000.) as f32)
}

/// PNG pHYs and JPEG JFIF densities. Walk only metadata before the image data.
fn encoded_scale(data: &[u8]) -> Option<f32> {
    if let Some(mut rest) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        while rest.len() >= 12 {
            let len = u32::from_be_bytes(rest[..4].try_into().ok()?) as usize;
            let (chunk, tail) = rest.split_at_checked(len.checked_add(12)?)?;
            match &chunk[4..8] {
                b"pHYs" if len == 9 && chunk[16] == 1 => {
                    let x = u32::from_be_bytes(chunk[8..12].try_into().ok()?);
                    return dpi_scale(f64::from(x) * 0.0254);
                }
                b"IDAT" | b"IEND" => break,
                _ => rest = tail,
            }
        }
    } else if let Some(mut rest) = data.strip_prefix(b"\xff\xd8") {
        while let [0xff, marker, a, b, ..] = rest {
            if !matches!(marker, 0xe0..=0xef | 0xfe) {
                break;
            }
            let len = usize::from(u16::from_be_bytes([*a, *b]));
            let (chunk, tail) = rest[2..].split_at_checked(len)?;
            if *marker == 0xe0 && chunk.get(2..7) == Some(b"JFIF\0") {
                let x = f64::from(u16::from_be_bytes(chunk.get(10..12)?.try_into().ok()?));
                return match chunk[9] {
                    1 => dpi_scale(x),
                    2 => dpi_scale(x * 2.54),
                    _ => None,
                };
            }
            rest = tail;
        }
    }
    None
}

fn decode(bytes: &[u8], orient: bool) -> Result<RgbaImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height)?;
    ensure!(
        decoder.total_bytes() <= MAX_PIXELS * 4,
        "Decoded image is too large."
    );
    let orientation = orient.then(|| decoder.orientation().ok()).flatten();
    let mut image = DynamicImage::from_decoder(decoder)?;
    if let Some(value) = orientation {
        image.apply_orientation(value);
    }
    Ok(image.into_rgba8())
}

/// Require a single, complete PNG for editable content. Reject APNG, trailing
/// data, forged dimensions and incomplete files even if a decoder recovers.
/// Returns RGBA pixels and the saved scale, defaulting to 1 for unknown DPI.
pub fn decode_png(bytes: &[u8]) -> Result<(RgbaImage, f32)> {
    decode_png_bounded(bytes, MAX_PIXELS)
}

pub(crate) fn decode_png_bounded(bytes: &[u8], max_pixels: u64) -> Result<(RgbaImage, f32)> {
    ensure!(
        bytes.len() as u64 <= MAX_BYTES
            && bytes.len() >= 45
            && bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
        "Invalid saved PNG."
    );
    let number = |bytes: &[u8]| u32::from_be_bytes(bytes[..4].try_into().unwrap());
    let (w, h) = (number(&bytes[16..]), number(&bytes[20..]));
    check_dimensions(w, h)?;
    ensure!(
        u64::from(w) * u64::from(h) <= max_pixels,
        "Embedded images exceed the project pixel limit."
    );
    let mut rest = &bytes[8..];
    let mut has_data = false;
    loop {
        ensure!(rest.len() >= 12, "Unterminated PNG.");
        let len = number(rest) as usize;
        ensure!(len <= rest.len() - 12, "Invalid PNG chunk.");
        match &rest[4..8] {
            b"acTL" => anyhow::bail!("Animated PNGs are not supported in projects."),
            b"IDAT" => has_data = true,
            b"IEND" => {
                ensure!(
                    has_data && len == 0 && rest.len() == 12,
                    "Invalid PNG end marker."
                );
                break;
            }
            _ => {}
        }
        rest = &rest[len + 12..];
    }
    let image = decode(bytes, false)?;
    ensure!(image.dimensions() == (w, h), "Inconsistent PNG dimensions.");
    Ok((image, encoded_scale(bytes).unwrap_or(1.)))
}

pub(crate) fn encode_png(image: &RgbaImage, scale: f32, profile: Option<&[u8]>) -> Result<Vec<u8>> {
    png_bytes(image, scale, profile, file_png_compression(image)?)
}

fn file_png_compression(image: &RgbaImage) -> Result<DeflateCompression> {
    let (w, h) = image.dimensions();
    if image.len() < 2 * 1024 * 1024 || !(1..=16384).contains(&w) || h < 192 {
        return Ok(FAST_PNG);
    }
    // A few bands distinguish repeating interface detail from captures that
    // the faster encoder already compresses well.
    const BANDS: u32 = 6;
    let rows = (65536 / w).min(16);
    let stride = w as usize * 4;
    let mut sample = Vec::with_capacity(stride * (BANDS * rows) as usize);
    for band in 0..BANDS {
        let top = (u64::from(band) * u64::from(h - rows) / u64::from(BANDS - 1)) as usize;
        sample.extend_from_slice(&image.as_raw()[top * stride..(top + rows as usize) * stride]);
    }
    let sample = RgbaImage::from_raw(w, BANDS * rows, sample).expect("complete PNG sample");
    let fast = png_bytes(&sample, 1., None, FAST_PNG)?.len();
    let compact = png_bytes(&sample, 1., None, COMPACT_PNG)?.len();
    Ok(if compact * 8 < fast * 7 {
        COMPACT_PNG
    } else {
        FAST_PNG
    })
}

fn png_bytes(
    image: &RgbaImage,
    scale: f32,
    profile: Option<&[u8]>,
    compression: DeflateCompression,
) -> Result<Vec<u8>> {
    let (w, h) = image.dimensions();
    check_dimensions(w, h)?;
    let mut info = png::Info::with_size(w, h);
    info.color_type = png::ColorType::Rgba;
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = profile.map(Cow::Borrowed);
    let scale = if (0.25..=8.).contains(&scale) {
        scale
    } else {
        1.
    };
    let ppu = (scale * 96. / 0.0254).round() as u32;
    info.pixel_dims = Some(png::PixelDimensions {
        xppu: ppu,
        yppu: ppu,
        unit: png::Unit::Meter,
    });
    let mut data = Vec::new();
    let mut encoder = png::Encoder::with_info(&mut data, info)?;
    encoder.set_deflate_compression(compression);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(image)?;
    writer.finish()?;
    Ok(data)
}

/// Hamming downsampling preserves fine text. The resizer premultiplies alpha
/// during filtering, so transparent borders cannot darken a shadow.
fn resize(image: &RgbaImage, width: u32, height: u32) -> Result<RgbaImage> {
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Hamming));
    let mut output = RgbaImage::new(width, height);
    Resizer::new().resize(image, &mut output, &options)?;
    Ok(output)
}

pub(crate) fn thumbnail(image: &RgbaImage, bound: u32) -> Result<Cow<'_, RgbaImage>> {
    let (w, h) = image.dimensions();
    if w.max(h) <= bound {
        return Ok(Cow::Borrowed(image));
    }
    let size = |v| {
        ((f64::from(v) * f64::from(bound) / f64::from(w.max(h))).round_ties_even() as u32).max(1)
    };
    Ok(Cow::Owned(resize(image, size(w), size(h))?))
}

fn scaled(image: &RgbaImage, scale: f32) -> Result<Cow<'_, RgbaImage>> {
    let (w, h) = image.dimensions();
    check_dimensions(w, h)?;
    if scale <= 1. || !scale.is_finite() {
        return Ok(Cow::Borrowed(image));
    }
    let size = |v: u32| ((v as f32 / scale) as u32).max(1);
    Ok(Cow::Owned(resize(image, size(w), size(h))?))
}

/// Encode strictly in the requested format. Useful for uploads and clipboard
/// data where the bytes must always match the declared MIME type.
pub fn encode_image(image: &RgbaImage, options: &Export) -> Result<Vec<u8>> {
    encode(scaled(image, options.scale)?.as_ref(), *options, false)
}

fn encode(image: &RgbaImage, options: Export, clipboard: bool) -> Result<Vec<u8>> {
    let profile = if options.embed_srgb {
        static SRGB: OnceLock<Vec<u8>> = OnceLock::new();
        if SRGB.get().is_none() {
            let _ = SRGB.set(moxcms::ColorProfile::new_srgb().encode()?);
        }
        SRGB.get().map(Vec::as_slice)
    } else {
        None
    };
    let quality = options.quality.clamp(10, 100);
    let (width, height) = image.dimensions();
    match options.format {
        Format::Png if clipboard => png_bytes(image, options.output_scale(), profile, FAST_PNG),
        Format::Png => encode_png(image, options.output_scale(), profile),
        Format::Jpeg => {
            let mut data = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(&mut data, quality);
            encoder.set_pixel_density(PixelDensity::dpi(
                (options.output_scale() * 96.).round() as u16
            ));
            if let Some(icc) = profile {
                encoder.set_icc_profile(icc.to_vec())?;
            }
            let mut white = Vec::with_capacity(image.len() / 4 * 3);
            for p in image.pixels() {
                let a = u16::from(p[3]);
                for channel in &p.0[..3] {
                    white.push(((u16::from(*channel) * a + 127) / 255 + (255 - a)) as u8);
                }
            }
            encoder.write_image(&white, width, height, ExtendedColorType::Rgb8)?;
            Ok(data)
        }
        Format::Webp => {
            ensure!(
                width.max(height) <= 16383,
                "WebP supports dimensions up to 16,383 pixels."
            );
            let encoded = webp::Encoder::from_rgba(image, width, height)
                .encode_simple(quality == 100, f32::from(quality))
                .map_err(|e| anyhow!("WebP encoding failed: {e:?}"))?;
            match profile {
                Some(icc) => webp_with_profile(&encoded, icc, image),
                None => Ok(encoded.to_vec()),
            }
        }
        Format::Heic | Format::Avif => {
            #[cfg(windows)]
            return crate::wic::encode(
                image,
                options.format,
                quality,
                profile,
                96. * f64::from(options.output_scale()),
            )
            .context("The requested Windows image codec is unavailable.");
            #[cfg(not(windows))]
            anyhow::bail!("This format requires Windows image codecs.");
        }
    }
}

/// Insert an ICCP chunk before the pixel data. A simple WebP stream needs a
/// VP8X header first. An existing extended header carries the alpha flag.
fn webp_with_profile(bytes: &[u8], icc: &[u8], image: &RgbaImage) -> Result<Vec<u8>> {
    ensure!(
        bytes.len() >= 30 && &bytes[8..12] == b"WEBP",
        "Invalid WebP stream."
    );
    let mut header = [0; 10];
    let payload = if &bytes[12..16] == b"VP8X" {
        header.copy_from_slice(&bytes[20..30]);
        &bytes[30..]
    } else {
        header[4..7].copy_from_slice(&(image.width() - 1).to_le_bytes()[..3]);
        header[7..10].copy_from_slice(&(image.height() - 1).to_le_bytes()[..3]);
        &bytes[12..]
    };
    header[0] |= 0x20;
    if image.pixels().any(|p| p[3] != 255) {
        header[0] |= 0x10;
    }
    let mut data = Vec::with_capacity(bytes.len() + icc.len() + 27);
    data.extend_from_slice(b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0");
    data.extend_from_slice(&header);
    data.extend_from_slice(b"ICCP");
    data.extend_from_slice(&u32::try_from(icc.len())?.to_le_bytes());
    data.extend_from_slice(icc);
    if !icc.len().is_multiple_of(2) {
        data.push(0);
    }
    data.extend_from_slice(payload);
    let size = u32::try_from(data.len() - 8)?;
    data[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(data)
}

/// Atomically replace a user-confirmed destination. A recognized extension
/// takes priority over the default format. Encoding errors leave it untouched.
pub fn save_image(path: impl AsRef<Path>, image: &RgbaImage, options: &Export) -> Result<()> {
    let path = path.as_ref();
    let format = Format::from_path(path).unwrap_or(options.format);
    let bytes = encode_image(image, &Export { format, ..*options })?;
    files::replace(path, |file| Ok(file.write_all(&bytes)?))
}

/// Like [save_image], but if a Windows codec is unavailable, save a sibling
/// PNG with a unique filename. Always return the actual destination.
pub fn save_image_with_fallback(
    path: impl AsRef<Path>,
    image: &RgbaImage,
    options: &Export,
) -> Result<PathBuf> {
    let path = path.as_ref();
    let format = Format::from_path(path).unwrap_or(options.format);
    let (bytes, actual) = encode_with_fallback(image, Export { format, ..*options })?;
    if actual != format {
        return files::publish_unique(&path.with_extension(actual.extension()), &bytes);
    }
    files::replace(path, |file| Ok(file.write_all(&bytes)?))?;
    Ok(path.to_owned())
}

fn encode_with_fallback(image: &RgbaImage, options: Export) -> Result<(Vec<u8>, Format)> {
    let pixels = scaled(image, options.scale)?;
    match encode(&pixels, options, false) {
        Ok(data) => Ok((data, options.format)),
        Err(_) if matches!(options.format, Format::Heic | Format::Avif) => {
            let png = Export {
                format: Format::Png,
                ..options
            };
            Ok((encode(&pixels, png, false)?, png.format))
        }
        Err(e) => Err(e),
    }
}

/// Save without replacing any existing file, creating only template subfolders.
/// The configured destination root must already exist.
pub fn save_unique(
    dir: impl AsRef<Path>,
    template: &str,
    image: &RgbaImage,
    options: &Export,
) -> Result<PathBuf> {
    save_unique_with(dir, template, &NameContext::default(), image, options)
}

pub fn save_unique_with(
    dir: impl AsRef<Path>,
    template: &str,
    context: &NameContext<'_>,
    image: &RgbaImage,
    options: &Export,
) -> Result<PathBuf> {
    let mut relative = context.relative_path(template);
    let (bytes, format) = encode_with_fallback(image, *options)?;
    relative.add_extension(format.extension());
    files::create_subdirs(
        dir.as_ref(),
        relative.parent().context("Missing capture name.")?,
    )?;
    files::publish_unique(&dir.as_ref().join(relative), &bytes)
}

/// Image-only clipboard payloads, in preferred order. Register the string
/// formats by name, except "DIBV5" which uses the standard CF_DIBV5 (17).
pub fn clipboard_formats(
    image: &RgbaImage,
    options: &Export,
    configured: bool,
) -> Result<Vec<(&'static str, Vec<u8>)>> {
    let pixels = scaled(image, options.scale)?;
    let mut data = Vec::with_capacity(3);
    if configured
        && options.format != Format::Png
        && let Ok(bytes) = encode(&pixels, *options, true)
    {
        data.push((options.format.display_name(), bytes));
    }
    data.push((
        "PNG",
        encode(
            &pixels,
            Export {
                format: Format::Png,
                ..*options
            },
            true,
        )?,
    ));
    // A negative height indicates top-down rows. Pack straight-alpha BGRA.
    let mut dib = vec![0u8; 124];
    let mut field = |offset: usize, value: u32| {
        dib[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    };
    field(0, 124);
    field(4, pixels.width());
    field(8, pixels.height().wrapping_neg());
    field(12, 1 | (32 << 16));
    field(16, 3); // BI_BITFIELDS
    field(20, u32::try_from(pixels.len())?);
    let density = (options.output_scale() * 96. / 0.0254).round() as u32;
    field(24, density);
    field(28, density);
    field(40, 0x00ff_0000);
    field(44, 0x0000_ff00);
    field(48, 0x0000_00ff);
    field(52, 0xff00_0000);
    field(56, 0x7352_4742); // LCS_sRGB
    field(108, 4); // LCS_GM_IMAGES
    dib.reserve(pixels.len());
    for p in pixels.pixels() {
        dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    data.push(("DIBV5", dib));
    Ok(data)
}
