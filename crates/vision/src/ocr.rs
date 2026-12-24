use crate::{Line, Rect, Word, geometry::tiles, on_white, resize_visible, text};
use anyhow::{Context, Result, bail, ensure};
use image::{RgbaImage, imageops};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Globalization::Language,
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap,
    },
    Media::{FaceAnalysis::FaceDetector, Ocr::OcrEngine},
    System::UserProfile::GlobalizationPreferences,
    Win32::System::WinRT::{
        IMemoryBufferByteAccess, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
    },
    core::{HSTRING, Interface, RuntimeType},
};
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CROP_READS: usize = 400;

struct Apartment;
impl Apartment {
    fn initialize() -> Result<Self> {
        // SAFETY: the guard balances each successful call on this worker,
        // after its WinRT objects have been dropped.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: only created after RoInitialize succeeds, never shared.
        unsafe { RoUninitialize() }
    }
}

fn wait<T: RuntimeType + 'static>(op: IAsyncOperation<T>) -> Result<T> {
    let (tx, rx) = mpsc::channel();
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))?;
    if rx.recv_timeout(TIMEOUT).is_err() {
        let _ = op.Cancel();
        bail!("Image recognition timed out. Please try again.");
    }
    Ok(op.GetResults()?)
}

fn bitmap(image: &RgbaImage) -> Result<SoftwareBitmap> {
    let bitmap = SoftwareBitmap::CreateWithAlpha(
        BitmapPixelFormat::Bgra8,
        i32::try_from(image.width())?,
        i32::try_from(image.height())?,
        BitmapAlphaMode::Ignore,
    )?;
    {
        let lock = bitmap.LockBuffer(BitmapBufferAccessMode::Write)?;
        let plane = lock.GetPlaneDescription(0)?;
        let reference = lock.CreateReference()?;
        let access: IMemoryBufferByteAccess = reference.cast()?;
        let (mut bytes, mut capacity) = (std::ptr::null_mut(), 0);
        // SAFETY: this pointer remains valid while the bitmap lock and its reference are held.
        unsafe { access.GetBuffer(&mut bytes, &mut capacity)? };
        let (start, stride) = (
            usize::try_from(plane.StartIndex)?,
            usize::try_from(plane.Stride)?,
        );
        let row = image.width() as usize * 4;
        ensure!(row > 0 && image.height() > 0, "The bitmap is empty.");
        let span = (image.height() as usize - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(row))
            .context("Bitmap dimensions are too large.")?;
        ensure!(
            !bytes.is_null()
                && row <= stride
                && start <= capacity as usize
                && span <= capacity as usize - start,
            "The Windows bitmap buffer is too small."
        );
        // SAFETY: the exclusive write lock covers every byte in the checked span.
        let target = unsafe { std::slice::from_raw_parts_mut(bytes.add(start), span) };
        for (from, to) in image
            .as_raw()
            .chunks_exact(row)
            .zip(target.chunks_mut(stride))
        {
            for (&pixel, out) in from
                .as_chunks::<4>()
                .0
                .iter()
                .zip(to[..row].as_chunks_mut::<4>().0)
            {
                let [r, g, b] = on_white(pixel);
                *out = [b, g, r, 255];
            }
        }
    }
    Ok(bitmap)
}

#[derive(PartialEq)]
struct Tag {
    language: String,
    script: String,
    region: String,
}

fn tag(value: &str) -> Tag {
    let value = value.to_ascii_lowercase();
    let mut parts = value.split(['-', '_']);
    let language = parts.next().unwrap_or_default().to_owned();
    let region = parts
        .clone()
        .find(|s| s.len() == 2 || (s.len() == 3 && s.starts_with(|c: char| c.is_ascii_digit())))
        .unwrap_or_default()
        .to_owned();
    let mut script = parts.find(|s| s.len() == 4).unwrap_or_default().to_owned();
    if language == "zh" && script.is_empty() {
        script = if matches!(region.as_str(), "tw" | "hk" | "mo") {
            "hant"
        } else {
            "hans"
        }
        .into();
    }
    Tag {
        language,
        script,
        region,
    }
}

fn select_languages<'a>(preferred: &[&str], installed: &'a [String]) -> Vec<&'a str> {
    let available: Vec<_> = installed
        .iter()
        .map(|name| (tag(name), name.as_str()))
        .collect();
    let mut chosen = Vec::new();
    for &name in preferred {
        let key = tag(name);
        let best = available
            .iter()
            .filter(|(k, _)| k.language == key.language && k.script == key.script)
            .min_by_key(|(k, _)| k.region != key.region);
        if let Some((_, name)) = best
            && !chosen.contains(name)
        {
            chosen.push(*name);
        }
    }
    if !chosen.iter().any(|name| tag(name).language == "en")
        && let Some((_, name)) = available
            .iter()
            .filter(|(k, _)| k.language == "en")
            .min_by_key(|(k, _)| k.region != "us")
    {
        chosen.push(*name);
    }
    chosen
}

fn engines(preferred: &[&str]) -> Result<Vec<OcrEngine>> {
    let installed: Vec<_> = OcrEngine::AvailableRecognizerLanguages()?
        .into_iter()
        .filter_map(|language| language.LanguageTag().ok().map(|name| name.to_string()))
        .collect();
    let profile: Vec<_> = GlobalizationPreferences::Languages()?
        .into_iter()
        .map(|name| name.to_string())
        .collect();
    // VisionOCR.UserLanguages uses the Windows user's script first. An app
    // language override supplements it without forcing OCR into the UI language.
    let mut names: Vec<_> = profile.iter().map(String::as_str).collect();
    names.extend_from_slice(preferred);
    let mut engines: Vec<_> = select_languages(&names, &installed)
        .into_iter()
        .filter_map(|tag| {
            let language = Language::CreateLanguage(&HSTRING::from(tag)).ok()?;
            OcrEngine::TryCreateFromLanguage(&language).ok()
        })
        .take(2)
        .collect();
    if engines.is_empty()
        && let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages()
    {
        engines.push(engine);
    }
    ensure!(
        !engines.is_empty(),
        "Install an OCR language pack in Windows Settings to recognize text."
    );
    Ok(engines)
}

fn read(engine: &OcrEngine, input: &RgbaImage, region: Rect) -> Result<Vec<Line>> {
    let pixels = bitmap(input)?;
    let result = wait(engine.RecognizeAsync(&pixels)?)?;
    let (sx, sy) = (
        region.width as f32 / input.width() as f32,
        region.height as f32 / input.height() as f32,
    );
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let text = line.Text()?.to_string();
        if text.trim().is_empty() {
            continue;
        }
        let mut bounds = Rect::default();
        let mut words = Vec::new();
        let mut offset = 0;
        for word in line.Words()? {
            let b = word.BoundingRect()?;
            let rect = Rect::enclosing(
                region.x as f32 + b.X * sx,
                region.y as f32 + b.Y * sy,
                region.x as f32 + (b.X + b.Width) * sx,
                region.y as f32 + (b.Y + b.Height) * sy,
            )
            .intersect(region);
            if !rect.valid() {
                continue;
            }
            bounds = bounds.union(rect);
            let value = word.Text()?.to_string();
            if !value.is_empty()
                && let Some(index) = text[offset..].find(&value)
            {
                let start = offset + index;
                offset = start + value.len();
                words.push(Word {
                    text: value,
                    start,
                    bounds: rect,
                });
            }
        }
        if bounds.valid() {
            lines.push(Line {
                text,
                bounds,
                words,
            });
        }
    }
    Ok(lines)
}

fn pass(engine: &OcrEngine, image: &RgbaImage, limit: u32, fast: bool) -> Result<Vec<Line>> {
    let max_side = image.width().max(image.height());
    if fast || max_side <= limit {
        let region = Rect::new(0, 0, image.width(), image.height());
        if max_side <= limit {
            return read(engine, image, region);
        }
        let ratio = limit as f32 / max_side as f32;
        let dimension = |size| ((size as f32 * ratio).round() as u32).clamp(1, limit);
        let resized = resize_visible(image, dimension(image.width()), dimension(image.height()));
        return read(engine, &resized, region);
    }

    // A single downscaled scroll capture can lose every small glyph. Keep
    // native pixels in overlapping tiles, preferring complete edge readings.
    let mut all: Vec<Line> = Vec::new();
    for area in tiles(image.width(), image.height(), limit, 128.min(limit / 4)) {
        let tile = imageops::crop_imm(image, area.x, area.y, area.width, area.height).to_image();
        for line in read(engine, &tile, area)? {
            let dupe = all.iter_mut().find(|prior| {
                let (a, b) = (prior.bounds, line.bounds);
                a.intersect(b).area() * 5 >= a.area().min(b.area()) * 4
            });
            if let Some(prior) = dupe {
                if line.text.chars().count() > prior.text.chars().count() {
                    *prior = line;
                }
            } else {
                all.push(line);
            }
        }
    }
    Ok(text::reading_order(all))
}

fn read_crop(
    engine: &OcrEngine,
    image: &RgbaImage,
    rect: Rect,
    side: text::Margin,
    limit: u32,
) -> Result<Vec<Line>> {
    let padding = if side == text::Margin::Wide { 8 } else { 3 };
    let mut area = rect.pad(padding, image.dimensions());
    match side {
        text::Margin::NoLeft => {
            area.width = area.right().saturating_sub(rect.x);
            area.x = rect.x;
        }
        text::Margin::NoRight => area.width = rect.right().saturating_sub(area.x),
        _ => (),
    }
    if area.width < 2 || area.height < 2 {
        return Ok(Vec::new());
    }
    let scale = (48.0 / rect.height as f32)
        .clamp(1.0, 6.0)
        .min(limit as f32 / area.width.max(area.height) as f32);
    let dimension = |size| ((size as f32 * scale).round() as u32).clamp(1, limit);
    let crop = imageops::crop_imm(image, area.x, area.y, area.width, area.height);
    let enlarged = resize_visible(
        &crop.to_image(),
        dimension(area.width),
        dimension(area.height),
    );
    read(engine, &enlarged, area)
}

pub(crate) fn recognize(
    image: &RgbaImage,
    preferred: &[&str],
    complete: bool,
) -> Result<Vec<Line>> {
    let _guard = Apartment::initialize()?;
    let engine = engines(preferred)?;
    // Keep the bitmap under 64 MiB even on systems that accept much larger inputs.
    let limit = OcrEngine::MaxImageDimension()?.clamp(1, 4096);
    let (lines, regions) = std::thread::scope(|scope| {
        let detection = scope.spawn(|| text::detect(image));
        let fast_limit = limit.min(1600);
        let lines = match pass(&engine[0], image, limit, false) {
            Ok(lines) if !lines.is_empty() => Ok(lines),
            Ok(lines) if engine.len() == 1 && image.width().max(image.height()) <= fast_limit => {
                Ok(lines)
            }
            _ => pass(engine.get(1).unwrap_or(&engine[0]), image, fast_limit, true),
        };
        (lines, detection.join().ok().and_then(Result::ok))
    });
    let lines = lines.context("Could not read text with Windows OCR.")?;
    let Some(regions) = regions else {
        return Ok(lines);
    };
    let deadline = Instant::now() + TIMEOUT;
    let mut reads = 0;
    Ok(text::combine(
        image,
        &lines,
        &regions,
        complete,
        |area, side| {
            if reads >= MAX_CROP_READS || Instant::now() > deadline {
                return Vec::new();
            }
            reads += 1;
            read_crop(&engine[0], image, area, side, limit).unwrap_or_default()
        },
    ))
}

/// Windows fallback for machines with no local RetinaFace model.
pub(crate) fn windows_faces(image: &RgbaImage) -> Result<Vec<Rect>> {
    let _guard = Apartment::initialize()?;
    ensure!(
        FaceDetector::IsSupported()?,
        "Windows face detection is unavailable."
    );
    let format = if FaceDetector::IsBitmapPixelFormatSupported(BitmapPixelFormat::Gray8)? {
        BitmapPixelFormat::Gray8
    } else {
        FaceDetector::GetSupportedBitmapPixelFormats()?.GetAt(0)?
    };
    let detector = wait(FaceDetector::CreateAsync()?)?;
    let mut faces = Vec::new();
    for rect in tiles(image.width(), image.height(), 4096, 400) {
        let tile = imageops::crop_imm(image, rect.x, rect.y, rect.width, rect.height).to_image();
        let converted = SoftwareBitmap::Convert(&bitmap(&tile)?, format)?;
        for face in wait(detector.DetectFacesAsync(&converted)?)? {
            let b = face.FaceBox()?;
            let found = Rect::new(rect.x + b.X, rect.y + b.Y, b.Width, b.Height).intersect(rect);
            if found.valid() && !faces.iter().any(|r: &Rect| r.contains_center(found)) {
                faces.push(found);
            }
        }
    }
    Ok(faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_selection_preserves_script_region_and_order() {
        let installed = ["en-US", "zh-Hans", "zh-Hant", "pt-BR", "pt-PT"].map(String::from);
        assert_eq!(
            select_languages(&["zh_TW", "pt-PT", "zz", "zh-TW"], &installed),
            ["zh-Hant", "pt-PT", "en-US"]
        );
        assert_eq!(
            select_languages(&["zh-CN"], &installed),
            ["zh-Hans", "en-US"]
        );
        assert_eq!(select_languages(&["en"], &installed), ["en-US"]);
        assert!(select_languages(&["fr"], &[]).is_empty());
    }
}
