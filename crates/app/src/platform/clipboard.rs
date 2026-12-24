//! Native clipboard access. Every call blocks briefly while another program
//! holds the clipboard, and can run on any thread.
//!
//! Text is pinned as an image. Rich formats are read as data only: nothing in
//! an HTML or RTF fragment can load a resource, run a script or embed an object.

use anyhow::{Context, Result, bail, ensure};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, RgbaImage};
use std::ffi::OsString;
use std::io::Cursor;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_TIFF, CF_UNICODETEXT};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};
use windows_sys::core::w;
use winshot_resources::tr;
use winshot_storage::Export;

const MAX_IMAGE_BYTES: usize = 128 * 1024 * 1024;
const MAX_PIXELS: u64 = 128 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINK_BYTES: usize = 64 * 1024;
const MAX_GIF_BYTES: u64 = 32_000_000;
const MAX_MEDIA_BYTES: u64 = 150_000_000;
/// Encoded formats in order of preference.
#[rustfmt::skip]
const IMAGE_FORMATS: [&str; 9] = [
    "PNG", "TIFF", "JPEG", "JFIF", "HEIC", "HEIF", "GIF", "WebP", "AVIF",
];
static COPIES: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Writing

/// Copy an image as PNG and DIBV5, preceded by the export format when
/// `configured` is set. Encoding a large image takes a while, so a copy that
/// was overtaken by a newer one, from any program, leaves that one in place.
pub fn copy_image(image: &RgbaImage, options: &Export, configured: bool) -> Result<()> {
    let ticket = COPIES.fetch_add(1, Ordering::AcqRel) + 1;
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let formats = winshot_storage::clipboard_formats(image, options, configured)?;
    let mut data = Vec::with_capacity(formats.len());
    for (name, bytes) in formats {
        let format = if name == "DIBV5" {
            Ok(u32::from(CF_DIBV5))
        } else {
            register(name)
        };
        if let Ok(format) = format {
            data.push((format, bytes));
        }
    }
    publish(data, None, || {
        COPIES.load(Ordering::Acquire) == ticket
            && unsafe { GetClipboardSequenceNumber() } == sequence
    })
}

pub fn copy_text(text: &str) -> Result<()> {
    publish(
        vec![(u32::from(CF_UNICODETEXT), text_bytes(text))],
        None,
        || true,
    )
}

/// Studio also offers a MIME payload to clients that cannot paste a file drop.
fn media_formats(path: &Path, size: u64) -> &'static [&'static str] {
    if size == 0 || size > MAX_MEDIA_BYTES {
        return &[];
    }
    let Some(extension) = path.extension() else {
        return &[];
    };
    if extension.eq_ignore_ascii_case("gif") {
        if size <= MAX_GIF_BYTES {
            &["image/gif", "GIF"]
        } else {
            &["image/gif"]
        }
    } else if extension.eq_ignore_ascii_case("mp4") {
        &["video/mp4"]
    } else {
        &[]
    }
}

pub fn copy_file(path: &Path) -> Result<()> {
    let path = shell_path(path)?;
    let size = std::fs::metadata(&path)
        .with_context(|| format!("Could not open {}", path.display()))?
        .len();
    let mut data = vec![(u32::from(CF_HDROP), drop_files(&path))];
    let formats = media_formats(&path, size);
    if !formats.is_empty()
        && let Ok(file) = std::fs::File::open(&path)
    {
        use std::io::Read;
        let mut bytes = Vec::with_capacity(size as usize + 1);
        if file.take(size + 1).read_to_end(&mut bytes).is_ok() && bytes.len() as u64 == size {
            if let Some(extra) = formats.get(1)
                && let Ok(id) = register(extra)
            {
                data.push((id, bytes.clone()));
            }
            if let Ok(id) = register(formats[0]) {
                data.push((id, bytes));
            }
        }
    }
    publish(data, Some(u32::from(CF_HDROP)), || true)
}

#[test]
fn exported_media_also_offers_bytes_up_to_studios_limit() {
    assert_eq!(
        media_formats(Path::new("copy.MP4"), 150_000_000),
        ["video/mp4"]
    );
    assert_eq!(
        media_formats(Path::new("copy.GIF"), 250),
        ["image/gif", "GIF"]
    );
    assert_eq!(
        media_formats(Path::new("copy.gif"), 80_000_000),
        ["image/gif"]
    );
    assert!(media_formats(Path::new("copy.gif"), 150_000_001).is_empty());
    assert!(media_formats(Path::new("copy.png"), 90).is_empty());
}

fn text_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A DROPFILES header followed by a double-terminated list of wide paths.
fn drop_files(path: &Path) -> Vec<u8> {
    let mut data = vec![0u8; 20];
    data[0] = 20; // pFiles
    data[16] = 1; // fWide
    data.extend(
        path.as_os_str()
            .encode_wide()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes),
    );
    data
}

/// An absolute path without the verbatim prefix, which shell targets reject.
pub(super) fn shell_path(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut parts = path.components();
    let root = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(drive) => OsString::from(format!("{}:", char::from(drive))),
            Prefix::VerbatimUNC(server, share) => {
                let mut root = OsString::from(r"\\");
                root.push(server);
                root.push(r"\");
                root.push(share);
                root
            }
            _ => return Ok(path),
        },
        _ => return Ok(path),
    };
    let mut plain = root;
    plain.push(parts.as_path().as_os_str());
    Ok(plain.into())
}

fn register(name: &str) -> Result<u32> {
    let id = unsafe { RegisterClipboardFormatW(super::wide(name).as_ptr()) };
    if id == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Could not register a clipboard format");
    }
    Ok(id)
}

/// One unsupported representation must not prevent the others from reaching
/// applications. File copies always require CF_HDROP, even with MIME extras.
fn representations<T, U>(
    formats: Vec<(u32, T)>,
    required: Option<u32>,
    mut apply: impl FnMut(u32, T) -> Result<U>,
) -> Result<Vec<(u32, U)>> {
    let mut ready = Vec::with_capacity(formats.len());
    let mut failure = None;
    for (format, data) in formats {
        match apply(format, data) {
            Ok(result) => ready.push((format, result)),
            Err(error) if required == Some(format) => return Err(error),
            Err(error) => failure = Some(error),
        }
    }
    if ready.is_empty() || required.is_some_and(|id| !ready.iter().any(|(format, _)| *format == id))
    {
        return Err(failure.unwrap_or_else(|| anyhow::anyhow!("No clipboard format was available")));
    }
    Ok(ready)
}

/// Allocate before replacing anything. Opening the clipboard may involve a
/// retry, so check the generation again under the lock, before EmptyClipboard.
fn publish(
    formats: Vec<(u32, Vec<u8>)>,
    required: Option<u32>,
    current: impl Fn() -> bool,
) -> Result<()> {
    let blocks = representations(formats, required, |_, bytes| Global::new(&bytes))?;
    let owner = Owner::new()?;
    let _open = Open::new(owner.0)?;
    ensure!(
        current(),
        "The clipboard changed while the image was being copied. Please try again."
    );
    unsafe {
        if EmptyClipboard() == 0 {
            return Err(std::io::Error::last_os_error()).context("Could not clear the clipboard");
        }
        representations(blocks, required, |format, block| {
            if SetClipboardData(format, block.0).is_null() {
                return Err(std::io::Error::last_os_error())
                    .context("Could not write to the clipboard");
            }
            std::mem::forget(block); // Windows owns it now.
            Ok(())
        })?;
    }
    Ok(())
}

struct Global(HGLOBAL);

impl Global {
    fn new(bytes: &[u8]) -> Result<Self> {
        unsafe {
            let block = Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)));
            ensure!(!block.0.is_null(), "Not enough memory for the clipboard");
            let target = GlobalLock(block.0);
            ensure!(!target.is_null(), "Not enough memory for the clipboard");
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
            GlobalUnlock(block.0);
            Ok(block)
        }
    }
}

impl Drop for Global {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GlobalFree(self.0) };
        }
    }
}

/// Writes need an owner window. None of our formats are rendered later, so it
/// does not have to outlive the call.
struct Owner(HWND);

impl Owner {
    fn new() -> Result<Self> {
        let window = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if window.is_null() {
            return Err(std::io::Error::last_os_error()).context("Could not open the clipboard");
        }
        Ok(Self(window))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

struct Open;

impl Open {
    /// Clipboard managers and remote sessions hold the clipboard for moments.
    fn new(owner: HWND) -> Result<Self> {
        retry_open(|| unsafe { OpenClipboard(owner) != 0 }, std::thread::sleep)?;
        Ok(Self)
    }
}

fn retry_open(mut try_open: impl FnMut() -> bool, mut wait: impl FnMut(Duration)) -> Result<()> {
    // Keep the short WPF retries, with two extra chances for a busy manager.
    for attempt in 1..=8 {
        if try_open() {
            return Ok(());
        }
        if attempt < 8 {
            wait(Duration::from_millis(20 * attempt));
        }
    }
    bail!("Another program is using the clipboard")
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

// ---------------------------------------------------------------------------
// Reading

/// Read an image, or the first copied file if it is one. With `allow_text`,
/// fall back to a picture of the copied text and its formatting.
pub fn image(allow_text: bool) -> Result<RgbaImage> {
    image_with_scale(allow_text).map(|(image, _)| image)
}

/// Preserve the physical size of clipboard content when pinning or editing.
pub fn image_with_scale(allow_text: bool) -> Result<(RgbaImage, f32)> {
    if let Some(image) = copied_image()? {
        return Ok(image);
    }
    if allow_text {
        if let Some(image) = copied_text()? {
            return Ok(image);
        }
        bail!(tr("No Image or Text on Clipboard"));
    }
    bail!(tr("No Image on Clipboard"))
}

fn copied_image() -> Result<Option<(RgbaImage, f32)>> {
    for name in IMAGE_FORMATS {
        if let Some(bytes) = read(register(name)?, MAX_IMAGE_BYTES)?
            && let Some(image) = decode(&bytes)
        {
            return Ok(Some(image));
        }
    }
    // Windows converts between bitmap handles and both packed layouts.
    for format in [CF_DIBV5, CF_DIB] {
        if let Some(bytes) = read(format.into(), MAX_PIXELS as usize * 4 + 4096)?
            && let Some(image) = decode_dib(&bytes)
        {
            return Ok(Some((image, dib_scale(&bytes))));
        }
    }
    if let Some(bytes) = read(CF_TIFF.into(), MAX_IMAGE_BYTES)?
        && let Some(image) = decode(&bytes)
    {
        return Ok(Some(image));
    }
    if let Some(bytes) = read(CF_HDROP.into(), MAX_TEXT_BYTES)? {
        return Ok(first_dropped(&bytes).and_then(|path| from_file(&path)));
    }
    for name in ["UniformResourceLocatorW", "UniformResourceLocator"] {
        if let Some(bytes) = read(register(name)?, MAX_LINK_BYTES)?
            && let Some(path) = linked_file(&bytes, name.ends_with('W'))
            && let Some(image) = from_file(&path)
        {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

fn copied_text() -> Result<Option<(RgbaImage, f32)>> {
    let limits = text::Limits::primary_screen();
    if let Some(bytes) = read(register("Rich Text Format")?, MAX_TEXT_BYTES)?
        && let Ok(Some(image)) = text::render_rtf(&bytes, limits)
    {
        return Ok(Some((image, limits.scale)));
    }
    if let Some(bytes) = read(register("HTML Format")?, MAX_TEXT_BYTES)?
        && let Ok(Some(image)) = text::render_html(&bytes, limits)
    {
        return Ok(Some((image, limits.scale)));
    }
    // Even a supplementary character needs at most two UTF-16 units. The
    // renderer shows 20,000 characters and an ellipsis for longer text.
    match read_block(CF_UNICODETEXT.into(), (text::MAX_CHARACTERS + 1) * 4, true)? {
        Some(bytes) => {
            Ok(text::render_plain(&wide_text(&bytes), limits)?.map(|image| (image, limits.scale)))
        }
        None => Ok(None),
    }
}

/// Copy one format out. Decoding happens after the clipboard is closed again.
fn read(format: u32, limit: usize) -> Result<Option<Vec<u8>>> {
    read_block(format, limit, false)
}

fn read_block(format: u32, limit: usize, prefix_only: bool) -> Result<Option<Vec<u8>>> {
    unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return Ok(None);
        }
        let _open = Open::new(null_mut())?;
        let block = GetClipboardData(format);
        if block.is_null() {
            return Ok(None);
        }
        let size = GlobalSize(block);
        if size == 0 || (!prefix_only && size > limit) {
            return Ok(None);
        }
        let source = GlobalLock(block);
        if source.is_null() {
            return Ok(None);
        }
        let bytes = std::slice::from_raw_parts(source.cast::<u8>(), size.min(limit)).to_vec();
        GlobalUnlock(block);
        Ok(Some(bytes))
    }
}

fn units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect()
}

/// Clipboard blocks can be larger than their terminated text.
fn wide_text(bytes: &[u8]) -> String {
    let units = units(bytes);
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn first_dropped(data: &[u8]) -> Option<PathBuf> {
    let start = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let wide = data.get(16..20)? != [0; 4];
    let list = data.get(start.max(20)..)?;
    let name: Vec<u16> = if wide {
        units(list)
    } else {
        let end = list.iter().position(|&c| c == 0).unwrap_or(list.len());
        text::decode_bytes(&list[..end], 0)
    };
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    (end > 0).then(|| OsString::from_wide(&name[..end]).into())
}

fn linked_file(data: &[u8], wide: bool) -> Option<PathBuf> {
    let link = if wide {
        wide_text(data)
    } else {
        String::from_utf8_lossy(data.split(|&c| c == 0).next()?).into_owned()
    };
    let link = url::Url::parse(link.trim()).ok()?;
    (link.scheme() == "file")
        .then(|| link.to_file_path().ok())
        .flatten()
}

fn from_file(path: &Path) -> Option<(RgbaImage, f32)> {
    path.is_file()
        .then(|| winshot_storage::load_image_with_scale(path).ok())
        .flatten()
}

fn fits(width: u32, height: u32) -> bool {
    (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height)))
}

fn decode(bytes: &[u8]) -> Option<(RgbaImage, f32)> {
    winshot_storage::decode_image_with_scale(bytes).ok()
}

fn dib_scale(data: &[u8]) -> f32 {
    if data.len() < 32 || u32::from_le_bytes(data[0..4].try_into().unwrap()) < 40 {
        return 1.;
    }
    let density = u32::from_le_bytes(data[24..28].try_into().unwrap());
    let scale = density as f32 * 0.0254 / 96.;
    if (0.25..=8.).contains(&scale) {
        (scale * 1000.).round() / 1000.
    } else {
        1.
    }
}

fn finish_decoding(mut decoder: impl ImageDecoder) -> Option<RgbaImage> {
    let (width, height) = decoder.dimensions();
    if !fits(width, height) || decoder.total_bytes() > MAX_PIXELS * 4 {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image.into_rgba8())
}

fn decode_dib(data: &[u8]) -> Option<RgbaImage> {
    decode_dib32(data).or_else(|| {
        let decoder =
            image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(data)).ok()?;
        finish_decoding(decoder)
    })
}

/// The layout nearly every program writes: 32-bit BGR with optional alpha.
fn decode_dib32(data: &[u8]) -> Option<RgbaImage> {
    let field = |offset: usize| {
        let bytes = data.get(offset..offset + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let header = field(0)?;
    let masked = field(16)? == 3;
    if !matches!(header, 40 | 52 | 56 | 108 | 124)
        || field(12)? != 1 | (32 << 16)
        || !(masked || field(16)? == 0)
        || (masked && (field(40)?, field(44)?, field(48)?) != (0xff_0000, 0xff00, 0xff))
    {
        return None;
    }
    let width = field(4)?;
    let signed_height = field(8)?.cast_signed();
    let height = signed_height.unsigned_abs();
    if width > i32::MAX as u32 || !fits(width, height) {
        return None;
    }
    let stride = width as usize * 4;
    let size = stride * height as usize;
    let masks = if header == 40 && masked { 12 } else { 0 };
    let palette = (field(32)? as usize).checked_mul(4)?;
    let mut start = (header as usize + masks).checked_add(palette)?;
    if header == 124 && matches!(field(56)?, 0x4d42_4544 | 0x4c49_4e4b) {
        // A color profile normally follows the pixels, but some programs put it first.
        let end = (field(112)? as usize).checked_add(field(116)? as usize)?;
        if field(112)? as usize == start && data.len().checked_sub(end)? >= size {
            start = end;
        }
    }
    let source = data.get(start..start.checked_add(size)?)?;
    let mut pixels = Vec::with_capacity(size);
    for row in 0..height as usize {
        let row = if signed_height < 0 {
            row
        } else {
            height as usize - row - 1
        };
        for p in source[row * stride..][..stride].as_chunks::<4>().0 {
            pixels.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    // Respect an explicit alpha mask even if the entire image is transparent.
    // Revealing previously invisible RGB in that case changes the capture.
    let alpha = header >= 56 && field(52)? == 0xff00_0000;
    if !alpha {
        pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p[3] = 255);
    }
    RgbaImage::from_raw(width, height, pixels)
}

// ---------------------------------------------------------------------------
// Text rendering

/// Turns plain text, HTML and RTF into one small document model, then draws it
/// with DirectWrite. All sizes are device-independent pixels until drawing.
mod text {
    use super::{MAX_TEXT_BYTES, RgbaImage};
    use anyhow::{Context, Result};
    use image::Rgba;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::rc::Rc;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows_core::{
        BOOL, HSTRING, IUnknown, IUnknown_Vtbl, Interface, Ref, implement, interface,
    };
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Globalization::{GetUserDefaultLocaleName, MultiByteToWideChar};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    pub(super) const MAX_CHARACTERS: usize = 20_000;
    const MAX_NODES: usize = 20_000;
    const MAX_DEPTH: usize = 64;
    /// Tables are measured before they are placed, so nesting multiplies work.
    const MAX_NESTED_TABLES: u8 = 3;
    const MAX_COLUMNS: usize = 200;
    const PADDING_X: f32 = 24.;
    const PADDING_Y: f32 = 22.;
    const SYSTEM_FONT: &str = "Segoe UI Variable Text,Segoe UI";
    const MONO_FONT: &str = "Cascadia Mono,Consolas";
    const BLACK: Color = [0, 0, 0, 255];
    const WHITE: Color = [255; 4];
    const NEWLINE: u16 = b'\n' as u16;

    type Color = [u8; 4];

    /// The largest readable pin for a screen.
    #[derive(Clone, Copy, Debug)]
    pub struct Limits {
        width: f32,
        height: f32,
        pub(super) scale: f32,
    }

    impl Limits {
        pub fn primary_screen() -> Self {
            unsafe {
                let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
                    return Self::new(1440., 900., 1.);
                }
                let (mut x, mut y) = (96, 96);
                GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                let scale = (x as f32 / 96.).clamp(0.5, 8.);
                let work = info.rcWork;
                Self::new(
                    (work.right - work.left) as f32 / scale,
                    (work.bottom - work.top) as f32 / scale,
                    scale,
                )
            }
        }

        fn new(width: f32, height: f32, scale: f32) -> Self {
            Self {
                width: (width * 0.72).clamp(320., 980.),
                height: (height * 0.82).max(240.),
                scale,
            }
        }
    }

    pub fn render_plain(text: &str, limits: Limits) -> Result<Option<RgbaImage>> {
        let style = Style {
            family: MONO_FONT.into(),
            size: 18.,
            ..Style::default()
        };
        let mut paragraph = Paragraph::default();
        let text = match text.char_indices().nth(MAX_CHARACTERS) {
            Some((end, _)) => format!("{}\n…", &text[..end]),
            None => text.to_owned(),
        };
        paragraph.push(&text, &style);
        render(&[Block::Paragraph(paragraph)], limits)
    }

    pub fn render_html(data: &[u8], limits: Limits) -> Result<Option<RgbaImage>> {
        render(&html::document(data), limits)
    }

    pub fn render_rtf(data: &[u8], limits: Limits) -> Result<Option<RgbaImage>> {
        render(&rtf::document(data), limits)
    }

    /// Decode a legacy Windows code page. Zero is the system's own.
    pub fn decode_bytes(bytes: &[u8], page: u32) -> Vec<u16> {
        if bytes.is_empty() {
            return Vec::new();
        }
        let mut result = vec![0; bytes.len() * 2];
        let length = unsafe {
            MultiByteToWideChar(
                page,
                0,
                bytes.as_ptr(),
                bytes.len() as i32,
                result.as_mut_ptr(),
                result.len() as i32,
            )
        };
        if length <= 0 {
            return bytes.iter().map(|&b| b.into()).collect();
        }
        result.truncate(length as usize);
        result
    }

    // ----- Document model -----

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    enum Align {
        #[default]
        Left,
        Center,
        Right,
        Justify,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Style {
        /// A CSS family list.
        family: Rc<str>,
        size: f32,
        weight: i32,
        italic: bool,
        underline: bool,
        strike: bool,
        color: Color,
        /// Painted behind the characters.
        highlight: Option<Color>,
        /// Painted by an enclosing block.
        backdrop: Option<Color>,
        /// Baseline offset, positive downwards.
        shift: f32,
        align: Align,
        preserve: bool,
    }

    impl Default for Style {
        fn default() -> Self {
            Self {
                family: SYSTEM_FONT.into(),
                size: 16.,
                weight: 400,
                italic: false,
                underline: false,
                strike: false,
                color: BLACK,
                highlight: None,
                backdrop: None,
                shift: 0.,
                align: Align::Left,
                preserve: false,
            }
        }
    }

    #[derive(Debug, Default)]
    struct Paragraph {
        text: Vec<u16>,
        /// Each style with the text offset where it ends.
        runs: Vec<(usize, Style)>,
        /// Sizes an empty line and aligns the whole paragraph.
        base: Option<Style>,
        /// The text ends in a space that a following one collapses into.
        soft: bool,
    }

    impl Paragraph {
        fn push(&mut self, text: &str, style: &Style) {
            self.push_units(&text.encode_utf16().collect::<Vec<_>>(), style);
        }

        fn push_units(&mut self, units: &[u16], style: &Style) {
            self.base.get_or_insert_with(|| style.clone());
            if units.is_empty() {
                return;
            }
            self.text.extend_from_slice(units);
            self.soft = false;
            match self.runs.last_mut() {
                Some((end, last)) if last == style => *end = self.text.len(),
                _ => self.runs.push((self.text.len(), style.clone())),
            }
        }

        fn push_collapsed(&mut self, text: &str, style: &Style) {
            let mut word = String::new();
            for ch in text.chars() {
                if !matches!(ch, ' ' | '\t' | '\r' | '\n' | '\x0c') {
                    word.push(ch);
                    continue;
                }
                if !word.is_empty() {
                    self.push(&word, style);
                    word.clear();
                }
                if !self.soft && self.text.last().is_some_and(|&c| c != NEWLINE) {
                    self.push(" ", style);
                    self.soft = true;
                }
            }
            if !word.is_empty() {
                self.push(&word, style);
            }
        }

        fn push_break(&mut self, style: &Style) {
            if self.soft {
                self.pop();
            }
            self.push("\n", style);
        }

        fn pop(&mut self) {
            self.text.pop();
            self.soft = false;
            let end = self.text.len();
            while self.runs.len() > 1 && self.runs[self.runs.len() - 2].0 >= end {
                self.runs.pop();
            }
            match self.runs.last_mut() {
                Some(last) if end > 0 => last.0 = end,
                _ => self.runs.clear(),
            }
        }

        /// Close an HTML paragraph. A final line break does not start a new
        /// line, but one on its own is a blank line.
        fn finish(&mut self, blocks: &mut Vec<Block>) {
            let mut done = std::mem::take(self);
            let broken = done.text.last() == Some(&NEWLINE);
            if broken || done.soft {
                done.pop();
            }
            if broken || !done.text.is_empty() {
                blocks.push(Block::Paragraph(done));
            }
        }

        fn is_blank(&self) -> bool {
            char::decode_utf16(self.text.iter().copied())
                .all(|c| c.is_ok_and(|c| c.is_whitespace() || c == '\u{200b}'))
        }
    }

    #[derive(Debug, Default)]
    struct Group {
        blocks: Vec<Block>,
        left: f32,
        bottom: f32,
        background: Option<Color>,
        marker: Option<Paragraph>,
    }

    #[derive(Debug)]
    struct Cell {
        blocks: Vec<Block>,
        columns: usize,
        rows: usize,
        background: Option<Color>,
    }

    #[derive(Debug, Default)]
    struct Row {
        cells: Vec<Cell>,
        background: Option<Color>,
    }

    #[derive(Debug)]
    enum Block {
        Paragraph(Paragraph),
        Group(Group),
        Table(Vec<Row>),
        Rule,
    }

    fn visit<'a>(blocks: &'a [Block], action: &mut impl FnMut(&'a Paragraph)) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => action(p),
                Block::Group(group) => visit(&group.blocks, action),
                Block::Table(rows) => {
                    for cell in rows.iter().flat_map(|row| &row.cells) {
                        visit(&cell.blocks, action);
                    }
                }
                Block::Rule => {}
            }
        }
    }

    /// The color behind most of the text fills the pin, so a snippet from a
    /// dark editor stays dark to its edges.
    fn dominant_background(blocks: &[Block]) -> Color {
        let mut counts: Vec<(Color, usize)> = Vec::new();
        visit(blocks, &mut |p| {
            let mut start = 0;
            for (end, style) in &p.runs {
                if let Some(color) = style.highlight.or(style.backdrop) {
                    match counts.iter_mut().find(|(c, _)| *c == color) {
                        Some((_, count)) => *count += end - start,
                        None => counts.push((color, end - start)),
                    }
                }
                start = *end;
            }
        });
        let color = counts.iter().rev().max_by_key(|(_, count)| count);
        color.map_or(WHITE, |&(color, _)| over(WHITE, color, 255))
    }

    fn over(back: Color, front: Color, coverage: u8) -> Color {
        let alpha = u32::from(front[3]) * u32::from(coverage);
        let mut result = back;
        for (out, value) in result.iter_mut().zip(front).take(3) {
            let sum = u32::from(value) * alpha + u32::from(*out) * (255 * 255 - alpha);
            *out = ((sum + 32512) / 65025) as u8;
        }
        result
    }

    // ----- Layout -----

    enum Item {
        Fill {
            area: [f32; 4],
            color: Color,
        },
        Text {
            layout: IDWriteTextLayout,
            x: f32,
            y: f32,
        },
    }

    #[derive(Default)]
    struct Page {
        items: Vec<Item>,
        /// Lowest and rightmost extent of the actual text.
        right: f32,
        bottom: f32,
        /// Width the text would need if it were aligned to the left.
        natural: f32,
        limit: f32,
    }

    struct Typesetter {
        factory: IDWriteFactory2,
        fonts: IDWriteFontCollection,
        locale: HSTRING,
        families: RefCell<HashMap<Rc<str>, HSTRING>>,
    }

    impl Typesetter {
        fn new() -> Result<Self> {
            unsafe {
                let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let mut fonts = None;
                factory.GetSystemFontCollection(&mut fonts, false)?;
                let mut name = [0u16; 85];
                let length = GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32);
                Ok(Self {
                    factory,
                    fonts: fonts.context("No system fonts")?,
                    locale: HSTRING::from_wide(&name[..(length - 1).max(0) as usize]),
                    families: RefCell::default(),
                })
            }
        }

        /// The first installed family of a CSS list.
        fn family(&self, list: &Rc<str>) -> HSTRING {
            if let Some(found) = self.families.borrow().get(list) {
                return found.clone();
            }
            let found = list
                .split(',')
                .chain(SYSTEM_FONT.split(','))
                .map(|name| {
                    let name = name.trim().trim_matches(['"', '\'']).trim();
                    HSTRING::from(match name.to_ascii_lowercase().as_str() {
                        "sans-serif" | "system-ui" | "-apple-system" | "ui-sans-serif" => {
                            "Segoe UI"
                        }
                        "monospace" | "ui-monospace" => "Consolas",
                        "serif" | "ui-serif" => "Times New Roman",
                        _ => name,
                    })
                })
                .find(|name| unsafe {
                    let (mut index, mut exists) = (0, BOOL(0));
                    self.fonts
                        .FindFamilyName(name, &mut index, &mut exists)
                        .is_ok()
                        && exists.as_bool()
                })
                .unwrap_or_else(|| "Segoe UI".into());
            self.families
                .borrow_mut()
                .insert(list.clone(), found.clone());
            found
        }

        fn layout(&self, paragraph: &Paragraph, width: f32) -> Result<IDWriteTextLayout> {
            let fallback = Style::default();
            let base = paragraph.base.as_ref().unwrap_or(&fallback);
            let slant = |style: &Style| match style.italic {
                true => DWRITE_FONT_STYLE_ITALIC,
                false => DWRITE_FONT_STYLE_NORMAL,
            };
            unsafe {
                let format = self.factory.CreateTextFormat(
                    &self.family(&base.family),
                    None,
                    DWRITE_FONT_WEIGHT(base.weight),
                    slant(base),
                    DWRITE_FONT_STRETCH_NORMAL,
                    base.size,
                    &self.locale,
                )?;
                let layout =
                    self.factory
                        .CreateTextLayout(&paragraph.text, &format, width.max(1.), 1e6)?;
                layout.SetTextAlignment(match base.align {
                    Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                    Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    Align::Justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED,
                })?;
                let mut start = 0;
                for (end, style) in &paragraph.runs {
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: start as u32,
                        length: (end - start) as u32,
                    };
                    start = *end;
                    if style.family != base.family {
                        layout.SetFontFamilyName(&self.family(&style.family), range)?;
                    }
                    layout.SetFontSize(style.size, range)?;
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT(style.weight), range)?;
                    layout.SetFontStyle(slant(style), range)?;
                    layout.SetUnderline(style.underline, range)?;
                    layout.SetStrikethrough(style.strike, range)?;
                    if style.color != BLACK || style.shift != 0. {
                        let ink: IInk = Ink {
                            color: style.color,
                            shift: style.shift,
                        }
                        .into();
                        layout.SetDrawingEffect(&ink.cast::<IUnknown>()?, range)?;
                    }
                }
                Ok(layout)
            }
        }

        fn paragraph(
            &self,
            paragraph: &Paragraph,
            x: f32,
            y: f32,
            width: f32,
            page: &mut Page,
        ) -> Result<f32> {
            let layout = self.layout(paragraph, width)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics)? };
            if !paragraph.is_blank() {
                page.right = page.right.max(x + metrics.left + metrics.width);
                page.natural = page.natural.max(x + metrics.width);
                page.bottom = page.bottom.max(y + metrics.height);
                let mut start = 0;
                for (end, style) in &paragraph.runs {
                    if let Some(color) = style.highlight {
                        for area in areas(&layout, start as u32, (end - start) as u32, x, y)? {
                            page.items.push(Item::Fill { area, color });
                        }
                    }
                    start = *end;
                }
                page.items.push(Item::Text { layout, x, y });
            }
            Ok(y + metrics.height)
        }

        /// Place blocks from `y` down and return where the next one goes.
        /// Everything beyond the page limit would be cut off, so leave it out.
        fn place(
            &self,
            blocks: &[Block],
            x: f32,
            mut y: f32,
            width: f32,
            page: &mut Page,
        ) -> Result<f32> {
            for block in blocks {
                if y > page.limit {
                    break;
                }
                y = match block {
                    Block::Paragraph(p) => self.paragraph(p, x, y, width, page)?,
                    Block::Rule => {
                        page.items.push(Item::Fill {
                            area: [x, y + 8., width, 1.],
                            color: [128, 128, 128, 255],
                        });
                        page.bottom = page.bottom.max(y + 9.);
                        y + 17.
                    }
                    Block::Group(group) => {
                        let fill = page.items.len();
                        if let Some(marker) = &group.marker {
                            let layout = self.layout(marker, 1000.)?;
                            let mut metrics = DWRITE_TEXT_METRICS::default();
                            unsafe { layout.GetMetrics(&mut metrics)? };
                            page.items.push(Item::Text {
                                layout,
                                x: (x - 8. - metrics.width).max(0.),
                                y,
                            });
                            page.bottom = page.bottom.max(y + metrics.height);
                        }
                        let (x, width) = (x + group.left, width - group.left);
                        let end = self.place(&group.blocks, x, y, width, page)?;
                        if let Some(color) = group.background {
                            let area = [x, y, width, end - y];
                            page.items.insert(fill, Item::Fill { area, color });
                        }
                        end + group.bottom
                    }
                    Block::Table(rows) => self.table(rows, x, y, width, page)? + 8.,
                };
            }
            Ok(y)
        }

        fn table(
            &self,
            rows: &[Row],
            x: f32,
            mut y: f32,
            width: f32,
            page: &mut Page,
        ) -> Result<f32> {
            const PAD_X: f32 = 4.;
            const PAD_Y: f32 = 1.;
            // Assign columns, skipping those held by a taller cell from above.
            let mut held: Vec<usize> = Vec::new();
            let mut grid = Vec::with_capacity(rows.len());
            for (index, row) in rows.iter().enumerate() {
                let mut column = 0;
                let mut line = Vec::with_capacity(row.cells.len());
                for cell in &row.cells {
                    while held.get(column).is_some_and(|&until| until > index) {
                        column += 1;
                    }
                    if column >= MAX_COLUMNS {
                        break;
                    }
                    let end = (column + cell.columns).min(MAX_COLUMNS);
                    held.resize(held.len().max(end), 0);
                    held[column..end].fill(index + cell.rows);
                    line.push((column, end, cell));
                    column = end;
                }
                grid.push(line);
            }

            let mut natural = vec![0f32; held.len()];
            for &(start, end, cell) in grid.iter().flatten() {
                let mut trial = Page {
                    limit: page.limit,
                    ..Page::default()
                };
                self.place(&cell.blocks, 0., 0., width, &mut trial)?;
                let spare: f32 = natural[start..end - 1].iter().sum();
                let need = trial.natural.ceil() + 1. + 2. * PAD_X;
                natural[end - 1] = natural[end - 1].max(need - spare);
            }
            let mut edges = vec![x];
            for column in fit_columns(&natural, width) {
                edges.push(edges[edges.len() - 1] + column);
            }

            let first = page.items.len();
            let mut spans: Vec<(usize, f32)> = Vec::new();
            let mut tops = vec![y];
            for (index, line) in grid.iter().enumerate() {
                if y > page.limit {
                    break;
                }
                let mut bottom = y;
                for &(start, end, cell) in line {
                    let (left, right) = (edges[start], edges[end]);
                    let inner = right - left - 2. * PAD_X;
                    let top = y + PAD_Y;
                    let end = self.place(&cell.blocks, left + PAD_X, top, inner, page)? + PAD_Y;
                    let last = (index + cell.rows - 1).min(rows.len() - 1);
                    if last == index {
                        bottom = bottom.max(end);
                    } else {
                        spans.push((last, end));
                    }
                }
                for &(last, end) in &spans {
                    if last == index {
                        bottom = bottom.max(end);
                    }
                }
                y = bottom;
                tops.push(y);
            }

            // Cells cover their rows, and a tall cell covers the rows below it.
            let mut fills = Vec::new();
            let mut fill = |left: f32, right: f32, row: usize, last: usize, color| {
                if let (Some(color), Some(&top)) = (color, tops.get(row))
                    && row + 1 < tops.len()
                {
                    let bottom = tops[(last + 1).min(tops.len() - 1)];
                    let area = [left, top, right - left, bottom - top];
                    fills.push(Item::Fill { area, color });
                }
            };
            for (index, row) in rows.iter().enumerate() {
                fill(
                    edges[0],
                    edges[edges.len() - 1],
                    index,
                    index,
                    row.background,
                );
            }
            for (index, line) in grid.iter().enumerate() {
                for &(start, end, cell) in line {
                    let last = index + cell.rows - 1;
                    fill(edges[start], edges[end], index, last, cell.background);
                }
            }
            page.items.splice(first..first, fills);
            Ok(y)
        }
    }

    /// Keep narrow columns at their natural width and share out the rest.
    fn fit_columns(natural: &[f32], available: f32) -> Vec<f32> {
        let mut order: Vec<usize> = (0..natural.len()).collect();
        order.sort_by(|&a, &b| natural[a].total_cmp(&natural[b]));
        let mut widths = vec![0.; natural.len()];
        let mut rest = available;
        for (placed, &column) in order.iter().enumerate() {
            widths[column] = natural[column].min(rest / (natural.len() - placed) as f32);
            rest -= widths[column];
        }
        widths
    }

    fn areas(
        layout: &IDWriteTextLayout,
        start: u32,
        length: u32,
        x: f32,
        y: f32,
    ) -> Result<Vec<[f32; 4]>> {
        let mut found = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut count = 0;
        unsafe {
            let first = layout.HitTestTextRange(start, length, x, y, Some(&mut found), &mut count);
            if first.is_err() {
                // The only expected failure is a short buffer, which sets the count.
                found.resize(count as usize, DWRITE_HIT_TEST_METRICS::default());
                layout.HitTestTextRange(start, length, x, y, Some(&mut found), &mut count)?;
            }
        }
        found.truncate(count as usize);
        Ok(found
            .iter()
            .map(|m| [m.left, m.top, m.width, m.height])
            .collect())
    }

    // ----- Drawing -----

    /// Color and baseline offset, attached to a range as its drawing effect.
    #[interface("7e0f6c1c-3f0e-4a37-9d53-52b6f7e6a5c1")]
    unsafe trait IInk: IUnknown {
        unsafe fn read(&self, color: *mut Color, shift: *mut f32);
    }

    #[implement(IInk)]
    struct Ink {
        color: Color,
        shift: f32,
    }

    impl IInk_Impl for Ink_Impl {
        unsafe fn read(&self, color: *mut Color, shift: *mut f32) {
            unsafe {
                *color = self.color;
                *shift = self.shift;
            }
        }
    }

    fn ink(effect: Ref<IUnknown>) -> (Color, f32) {
        let mut result = (BLACK, 0.);
        if let Some(ink) = effect.as_ref().and_then(|e| e.cast::<IInk>().ok()) {
            unsafe { ink.read(&mut result.0, &mut result.1) };
        }
        result
    }

    struct Canvas {
        image: RgbaImage,
        /// Exclusive right and bottom edges for text, inside the padding.
        clip: (i32, i32),
        scale: f32,
    }

    impl Canvas {
        /// Fill an area, snapped to whole pixels but never thinner than one.
        fn fill(&mut self, [x, y, width, height]: [f32; 4], color: Color, clip: (i32, i32)) {
            let edges = |start: f32, length: f32, limit: i32| {
                let first = (start * self.scale).round() as i32;
                let last = ((start + length) * self.scale).round() as i32;
                (first.max(0), last.max(first + 1).min(limit))
            };
            let (left, right) = edges(x, width, clip.0);
            let (top, bottom) = edges(y, height, clip.1);
            for y in top..bottom {
                for x in left..right {
                    let pixel = self.image.get_pixel_mut(x as u32, y as u32);
                    *pixel = Rgba(over(pixel.0, color, 255));
                }
            }
        }

        fn mask(&mut self, area: [i32; 4], coverage: &[u8], color: Color) {
            let [left, top, right, bottom] = area;
            let width = (right - left) as usize;
            for (row, y) in coverage.chunks_exact(width).zip(top..bottom) {
                for (&value, x) in row.iter().zip(left..) {
                    if value != 0 && x >= 0 && y >= 0 && x < self.clip.0 && y < self.clip.1 {
                        let pixel = self.image.get_pixel_mut(x as u32, y as u32);
                        *pixel = Rgba(over(pixel.0, color, value));
                    }
                }
            }
        }
    }

    #[implement(IDWriteTextRenderer)]
    struct Painter {
        factory: IDWriteFactory2,
        canvas: Rc<RefCell<Canvas>>,
    }

    impl Painter {
        /// Draw a run that is already scaled to physical pixels.
        unsafe fn glyphs(
            &self,
            run: *const DWRITE_GLYPH_RUN,
            x: f32,
            y: f32,
            color: Color,
        ) -> windows_core::Result<()> {
            unsafe {
                let analysis = self.factory.CreateGlyphRunAnalysis(
                    run,
                    None,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                    DWRITE_MEASURING_MODE_NATURAL,
                    DWRITE_GRID_FIT_MODE_DISABLED,
                    DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                    x,
                    y,
                )?;
                // Grayscale antialiasing uses the one-byte-per-pixel texture.
                let bounds = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)?;
                let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
                if width <= 0 || height <= 0 {
                    return Ok(());
                }
                let mut coverage = vec![0; width as usize * height as usize];
                analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &bounds, &mut coverage)?;
                let area = [bounds.left, bounds.top, bounds.right, bounds.bottom];
                self.canvas.borrow_mut().mask(area, &coverage, color);
                Ok(())
            }
        }

        fn line(&self, x: f32, y: f32, width: f32, thickness: f32, effect: Ref<IUnknown>) {
            let (color, shift) = ink(effect);
            let mut canvas = self.canvas.borrow_mut();
            let clip = canvas.clip;
            canvas.fill([x, y + shift, width, thickness], color, clip);
        }
    }

    impl IDWritePixelSnapping_Impl for Painter_Impl {
        fn IsPixelSnappingDisabled(&self, _: *const c_void) -> windows_core::Result<BOOL> {
            Ok(false.into())
        }

        fn GetCurrentTransform(
            &self,
            _: *const c_void,
            transform: *mut DWRITE_MATRIX,
        ) -> windows_core::Result<()> {
            unsafe {
                *transform = DWRITE_MATRIX {
                    m11: 1.,
                    m22: 1.,
                    ..Default::default()
                };
            }
            Ok(())
        }

        fn GetPixelsPerDip(&self, _: *const c_void) -> windows_core::Result<f32> {
            Ok(self.canvas.borrow().scale)
        }
    }

    impl IDWriteTextRenderer_Impl for Painter_Impl {
        fn DrawGlyphRun(
            &self,
            _: *const c_void,
            x: f32,
            y: f32,
            mode: DWRITE_MEASURING_MODE,
            run: *const DWRITE_GLYPH_RUN,
            _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
            effect: Ref<IUnknown>,
        ) -> windows_core::Result<()> {
            unsafe {
                let run = &*run;
                let count = run.glyphCount as usize;
                if count == 0 {
                    return Ok(());
                }
                let (color, shift) = ink(effect);
                let scale = self.canvas.borrow().scale;
                let scaled = |value: f32| value * scale;
                let advances: Vec<f32> = match run.glyphAdvances.is_null() {
                    true => Vec::new(),
                    false => std::slice::from_raw_parts(run.glyphAdvances, count)
                        .iter()
                        .map(|&advance| scaled(advance))
                        .collect(),
                };
                let offsets: Vec<DWRITE_GLYPH_OFFSET> = match run.glyphOffsets.is_null() {
                    true => Vec::new(),
                    false => std::slice::from_raw_parts(run.glyphOffsets, count)
                        .iter()
                        .map(|offset| DWRITE_GLYPH_OFFSET {
                            advanceOffset: scaled(offset.advanceOffset),
                            ascenderOffset: scaled(offset.ascenderOffset),
                        })
                        .collect(),
                };
                let pointer = |empty: bool, value| if empty { std::ptr::null() } else { value };
                let large = DWRITE_GLYPH_RUN {
                    // Borrowed for this call: ManuallyDrop never releases it.
                    fontFace: std::ptr::read(&run.fontFace),
                    fontEmSize: scaled(run.fontEmSize),
                    glyphCount: run.glyphCount,
                    glyphIndices: run.glyphIndices,
                    glyphAdvances: pointer(advances.is_empty(), advances.as_ptr()),
                    glyphOffsets: match offsets.is_empty() {
                        true => std::ptr::null(),
                        false => offsets.as_ptr(),
                    },
                    isSideways: run.isSideways,
                    bidiLevel: run.bidiLevel,
                };
                let (x, y) = (scaled(x), scaled(y + shift).round());
                // Emoji have colored layers. Other fonts report that they have none.
                let Ok(layers) = self
                    .factory
                    .TranslateColorGlyphRun(x, y, &large, None, mode, None, 0)
                else {
                    return self.glyphs(&large, x, y, color);
                };
                while layers.MoveNext()?.as_bool() {
                    let layer = &*layers.GetCurrentRun()?;
                    let channel = |value: f32| (value * 255.).round().clamp(0., 255.) as u8;
                    let paint = match layer.paletteIndex {
                        0xffff => color,
                        _ => [
                            channel(layer.runColor.r),
                            channel(layer.runColor.g),
                            channel(layer.runColor.b),
                            channel(layer.runColor.a),
                        ],
                    };
                    self.glyphs(
                        &layer.glyphRun,
                        layer.baselineOriginX,
                        layer.baselineOriginY,
                        paint,
                    )?;
                }
                Ok(())
            }
        }

        fn DrawUnderline(
            &self,
            _: *const c_void,
            x: f32,
            y: f32,
            underline: *const DWRITE_UNDERLINE,
            effect: Ref<IUnknown>,
        ) -> windows_core::Result<()> {
            let line = unsafe { &*underline };
            self.line(x, y + line.offset, line.width, line.thickness, effect);
            Ok(())
        }

        fn DrawStrikethrough(
            &self,
            _: *const c_void,
            x: f32,
            y: f32,
            strikethrough: *const DWRITE_STRIKETHROUGH,
            effect: Ref<IUnknown>,
        ) -> windows_core::Result<()> {
            let line = unsafe { &*strikethrough };
            self.line(x, y + line.offset, line.width, line.thickness, effect);
            Ok(())
        }

        fn DrawInlineObject(
            &self,
            _: *const c_void,
            _: f32,
            _: f32,
            _: Ref<IDWriteInlineObject>,
            _: BOOL,
            _: BOOL,
            _: Ref<IUnknown>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
    }

    fn render(blocks: &[Block], limits: Limits) -> Result<Option<RgbaImage>> {
        let mut blank = true;
        visit(blocks, &mut |p| blank &= p.is_blank());
        if blank {
            return Ok(None);
        }
        let setter = Typesetter::new()?;
        let mut page = Page {
            limit: limits.height,
            ..Page::default()
        };
        setter.place(blocks, PADDING_X, PADDING_Y, limits.width, &mut page)?;

        let width = (page.right - PADDING_X).min(limits.width) + 2. * PADDING_X;
        let height = (page.bottom + PADDING_Y).min(limits.height);
        let width = width.ceil().max(2. * PADDING_X + 1.);
        let height = height.ceil().max(2. * PADDING_Y + 1.);
        let pixels = |value: f32| ((value * limits.scale).round() as u32).max(1);
        let background = dominant_background(blocks);
        let image = RgbaImage::from_pixel(pixels(width), pixels(height), Rgba(background));
        let edges = (image.width() as i32, image.height() as i32);
        let canvas = Rc::new(RefCell::new(Canvas {
            clip: (edges.0, pixels(height - PADDING_Y) as i32),
            image,
            scale: limits.scale,
        }));
        let painter: IDWriteTextRenderer = Painter {
            factory: setter.factory.clone(),
            canvas: canvas.clone(),
        }
        .into();
        for item in &page.items {
            match item {
                Item::Fill { area, color } => canvas.borrow_mut().fill(*area, *color, edges),
                Item::Text { layout, x, y } => unsafe { layout.Draw(None, &painter, *x, *y)? },
            }
        }
        let image = std::mem::take(&mut canvas.borrow_mut().image);
        Ok(Some(image))
    }

    // ----- HTML -----

    mod html {
        use super::*;

        const RAW_TEXT: [&str; 7] = [
            "script", "style", "title", "textarea", "iframe", "noframes", "xmp",
        ];
        #[rustfmt::skip]
        const EXCLUDED: [&str; 10] = [
            "head", "object", "video", "audio", "picture", "svg", "math", "template", "select",
            "noembed",
        ];
        #[rustfmt::skip]
        const VOID: [&str; 12] = [
            "img", "link", "source", "track", "input", "embed", "meta", "base", "col", "wbr",
            "area", "param",
        ];
        #[rustfmt::skip]
        const BLOCKS: [&str; 44] = [
            "p", "div", "pre", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol",
            "li", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "hr", "html", "body",
            "article", "section", "main", "header", "footer", "nav", "aside", "figure",
            "figcaption", "address", "center", "dl", "dt", "dd", "details", "summary",
            "fieldset", "legend", "form", "caption", "hgroup",
        ];
        const HEADINGS: [f32; 6] = [32., 24., 19., 16., 13., 11.];

        /// An element, or text if it has no tag.
        #[derive(Debug, Default)]
        pub(super) struct Node {
            pub tag: String,
            pub text: String,
            pub children: Vec<Node>,
            attributes: Vec<(String, String)>,
            /// This element or one inside it starts a new block.
            block: bool,
        }

        impl Node {
            fn attribute(&self, name: &str) -> Option<&str> {
                let found = self.attributes.iter().find(|(key, _)| key == name)?;
                Some(&found.1)
            }

            fn number(&self, name: &str) -> usize {
                let value = self.attribute(name).and_then(|v| v.trim().parse().ok());
                value.filter(|v| (1..=100).contains(v)).unwrap_or(1)
            }

            fn is_blank(&self) -> bool {
                self.tag.is_empty() && self.text.trim().is_empty()
            }

            fn is_row(&self) -> bool {
                matches!(self.tag.as_str(), "tr" | "thead" | "tbody" | "tfoot")
            }
        }

        pub(super) fn document(data: &[u8]) -> Vec<Block> {
            let mut blocks = Vec::new();
            if data.len() <= MAX_TEXT_BYTES {
                let (nodes, clipped) = parse(&fragment(data));
                add_blocks(&nodes, &Style::default(), 0, &mut blocks);
                if clipped {
                    ellipsis(&mut blocks);
                }
            }
            blocks
        }

        /// Follow the byte offsets of a clipboard header, or detect the encoding
        /// of a bare document.
        pub(super) fn fragment(data: &[u8]) -> String {
            if data.starts_with(b"Version:") {
                let header = String::from_utf8_lossy(&data[..data.len().min(1024)]).to_lowercase();
                let offset = |label: &str| -> Option<usize> {
                    let rest = &header[header.find(label)? + label.len()..];
                    rest.lines().next()?.trim().parse().ok()
                };
                if let (Some(start), Some(end)) = (offset("startfragment:"), offset("endfragment:"))
                    && let Some(part) = data.get(start..end)
                {
                    return String::from_utf8_lossy(part).into_owned();
                }
            }
            let wide = |rest: &[u8], order: fn([u8; 2]) -> u16| {
                let units: Vec<u16> = rest.as_chunks::<2>().0.iter().copied().map(order).collect();
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .to_owned()
            };
            match data {
                [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
                [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
                _ => {
                    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
                    match std::str::from_utf8(&data[..end]) {
                        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
                        Err(_) => data[..end].iter().map(|&b| char::from(b)).collect(),
                    }
                }
            }
        }

        struct Tree {
            /// Open elements. The first is the document itself.
            stack: Vec<Node>,
            characters: usize,
            nodes: usize,
        }

        impl Tree {
            fn text(&mut self, text: String) -> bool {
                if text.is_empty() {
                    return true;
                }
                let end = text.char_indices().nth(self.characters).map(|(i, _)| i);
                self.characters -= text[..end.unwrap_or(text.len())].chars().count();
                let fits = end.is_none() && self.nodes > 0;
                self.nodes = self.nodes.saturating_sub(1);
                let mut text = text;
                text.truncate(end.unwrap_or(text.len()));
                self.add(Node {
                    text,
                    ..Node::default()
                });
                fits
            }

            fn add(&mut self, node: Node) {
                let parent = self.stack.last_mut().expect("document node");
                parent.block |= node.block;
                parent.children.push(node);
            }

            /// Close the nearest open element with one of these tags, along with
            /// everything inside it. Never reach out of a boundary element.
            fn close(&mut self, tags: &[&str], boundaries: &[&str]) {
                for index in (1..self.stack.len()).rev() {
                    let open = self.stack[index].tag.as_str();
                    if tags.contains(&open) {
                        while self.stack.len() > index {
                            let node = self.stack.pop().expect("open element");
                            self.add(node);
                        }
                        return;
                    }
                    if boundaries.contains(&open) {
                        return;
                    }
                }
            }

            fn open(&mut self, tag: String, attributes: Vec<(String, String)>) -> bool {
                match tag.as_str() {
                    "li" => self.close(&["li"], &["ul", "ol", "table"]),
                    "dt" | "dd" => self.close(&["dt", "dd"], &["dl", "table"]),
                    "td" | "th" => self.close(&["td", "th"], &["tr", "table"]),
                    "tr" => self.close(&["tr"], &["table"]),
                    "thead" | "tbody" | "tfoot" => {
                        self.close(&["thead", "tbody", "tfoot"], &["table"]);
                    }
                    _ => {}
                }
                let block = BLOCKS.contains(&tag.as_str());
                if block {
                    self.close(&["p"], &["td", "th", "table"]);
                }
                if self.nodes == 0 || self.stack.len() > MAX_DEPTH {
                    return false;
                }
                self.nodes -= 1;
                let leaf = matches!(tag.as_str(), "br" | "hr");
                let node = Node {
                    tag,
                    attributes,
                    block,
                    ..Node::default()
                };
                if leaf {
                    self.add(node);
                } else {
                    self.stack.push(node);
                }
                true
            }
        }

        /// Build a tolerant tree of allowed content. The flag reports whether a
        /// limit cut it short.
        pub(super) fn parse(source: &str) -> (Vec<Node>, bool) {
            // ASCII lowercasing keeps every byte offset.
            let lower = source.to_ascii_lowercase();
            let mut tree = Tree {
                stack: vec![Node::default()],
                characters: MAX_CHARACTERS,
                nodes: MAX_NODES,
            };
            let mut skipped: Option<(String, usize)> = None;
            let mut complete = true;
            let mut at = 0;
            while at < source.len() && complete {
                let rest = &source[at..];
                let next = rest.as_bytes().get(1).copied().unwrap_or(0);
                let markup = rest.starts_with('<')
                    && (next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?'));
                if !markup {
                    let first = rest.chars().next().map_or(1, char::len_utf8);
                    let end = rest[first..].find('<').map_or(rest.len(), |i| i + first);
                    if skipped.is_none() {
                        complete = tree.text(unescape(&rest[..end]));
                    }
                    at += end;
                    continue;
                }
                if let Some(comment) = rest.strip_prefix("<!--") {
                    at += comment.find("-->").map_or(rest.len(), |i| i + 7);
                    continue;
                }
                if matches!(next, b'!' | b'?') {
                    at += rest.find('>').map_or(rest.len(), |i| i + 1);
                    continue;
                }
                let closing = next == b'/';
                let name_start = at + if closing { 2 } else { 1 };
                let name_length = lower[name_start..]
                    .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '<'))
                    .unwrap_or(lower.len() - name_start);
                let tag = lower[name_start..name_start + name_length].to_owned();
                let (attributes, end, self_closed) = attributes(source, name_start + name_length);
                at = end;

                if let Some((outer, depth)) = &mut skipped {
                    if tag == *outer {
                        match closing {
                            true => *depth -= 1,
                            false if !self_closed => *depth += 1,
                            false => {}
                        }
                    }
                    // An unclosed head must not hide the document.
                    if *depth == 0 || (outer == "head" && tag == "body" && !closing) {
                        skipped = None;
                    }
                    continue;
                }
                if closing {
                    let table_part = matches!(
                        tag.as_str(),
                        "td" | "th" | "tr" | "thead" | "tbody" | "tfoot"
                    );
                    let boundaries: &[&str] = match tag.as_str() {
                        "table" => &[],
                        _ if table_part => &["table"],
                        _ => &["td", "th", "table"],
                    };
                    tree.close(&[tag.as_str()], boundaries);
                } else if VOID.contains(&tag.as_str()) {
                    // Nothing to draw.
                } else if RAW_TEXT.contains(&tag.as_str()) {
                    let close = format!("</{tag}");
                    at += lower[at..].find(&close).unwrap_or(lower.len() - at);
                } else if EXCLUDED.contains(&tag.as_str()) {
                    if !self_closed {
                        skipped = Some((tag, 1));
                    }
                } else {
                    complete = tree.open(tag, attributes);
                }
            }
            while tree.stack.len() > 1 {
                let node = tree.stack.pop().expect("open element");
                tree.add(node);
            }
            (tree.stack.pop().expect("document node").children, !complete)
        }

        /// Read attributes up to and including the closing bracket.
        fn attributes(source: &str, mut at: usize) -> (Vec<(String, String)>, usize, bool) {
            const KEPT: [&str; 8] = [
                "style", "color", "bgcolor", "align", "colspan", "rowspan", "start", "face",
            ];
            let bytes = source.as_bytes();
            let skip_space = |mut at: usize| {
                while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                    at += 1;
                }
                at
            };
            let until = |from: usize, stop: &dyn Fn(u8) -> bool| {
                let length = bytes[from..].iter().position(|&b| stop(b));
                length.map_or(bytes.len(), |length| from + length)
            };
            let mut found = Vec::new();
            let mut closed = false;
            loop {
                at = skip_space(at);
                match bytes.get(at) {
                    None => return (found, at, closed),
                    Some(b'>') => return (found, at + 1, closed),
                    Some(b'/') => {
                        closed = true;
                        at += 1;
                        continue;
                    }
                    Some(_) => closed = false,
                }
                // Consume at least one byte, so a stray '=' cannot stall.
                let end = until(at + 1, &|b| {
                    b.is_ascii_whitespace() || matches!(b, b'=' | b'>' | b'/')
                });
                let name = source.get(at..end).unwrap_or("").to_ascii_lowercase();
                at = skip_space(end);
                if bytes.get(at) != Some(&b'=') {
                    continue;
                }
                at = skip_space(at + 1);
                let (start, end) = match bytes.get(at) {
                    Some(&quote @ (b'"' | b'\'')) => (at + 1, until(at + 1, &|b| b == quote)),
                    _ => (at, until(at, &|b| b.is_ascii_whitespace() || b == b'>')),
                };
                if KEPT.contains(&name.as_str()) && !found.iter().any(|(key, _)| *key == name) {
                    found.push((name, unescape(&source[start..end])));
                }
                at = if start > at {
                    (end + 1).min(bytes.len())
                } else {
                    end
                };
            }
        }

        pub(super) fn unescape(text: &str) -> String {
            let mut result = String::with_capacity(text.len());
            let mut rest = text;
            while let Some(start) = rest.find('&') {
                result.push_str(&rest[..start]);
                rest = &rest[start..];
                let body = &rest[1..];
                let length = body
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '#')
                    .unwrap_or(body.len());
                match entity(&body[..length]) {
                    Some(ch) => {
                        result.push(ch);
                        let end = 1 + length;
                        rest = &rest[end + usize::from(rest[end..].starts_with(';'))..];
                    }
                    None => {
                        result.push('&');
                        rest = body;
                    }
                }
            }
            result.push_str(rest);
            result
        }

        fn entity(name: &str) -> Option<char> {
            if let Some(number) = name.strip_prefix('#') {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                return char::from_u32(code).filter(|&c| c != '\0');
            }
            Some(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "ensp" => '\u{2002}',
                "emsp" => '\u{2003}',
                "thinsp" => '\u{2009}',
                "zwnj" => '\u{200c}',
                "zwj" => '\u{200d}',
                "shy" => '\u{ad}',
                "ndash" => '–',
                "mdash" => '—',
                "lsquo" => '‘',
                "rsquo" => '’',
                "sbquo" => '‚',
                "ldquo" => '“',
                "rdquo" => '”',
                "bdquo" => '„',
                "laquo" => '«',
                "raquo" => '»',
                "bull" => '•',
                "middot" => '·',
                "hellip" => '…',
                "copy" => '©',
                "reg" => '®',
                "trade" => '™',
                "deg" => '°',
                "plusmn" => '±',
                "times" => '×',
                "divide" => '÷',
                "euro" => '€',
                "pound" => '£',
                "yen" => '¥',
                "cent" => '¢',
                "sect" => '§',
                "para" => '¶',
                "larr" => '←',
                "rarr" => '→',
                "uarr" => '↑',
                "darr" => '↓',
                _ => return None,
            })
        }

        fn add_blocks(nodes: &[Node], style: &Style, tables: u8, out: &mut Vec<Block>) {
            let mut line = Paragraph::default();
            let mut index = 0;
            while let Some(node) = nodes.get(index) {
                index += 1;
                if node.is_row() && tables < MAX_NESTED_TABLES {
                    // Spreadsheets copy bare rows, with the table outside the fragment.
                    let rest = &nodes[index..];
                    let more = rest.iter().take_while(|n| n.is_row() || n.is_blank());
                    let end = index + more.count();
                    line.finish(out);
                    out.push(Block::Table(rows(
                        &nodes[index - 1..end],
                        style,
                        tables + 1,
                    )));
                    index = end;
                } else if node.block {
                    line.finish(out);
                    add_block(node, style, tables, out);
                } else {
                    add_inline(node, style, &mut line);
                }
            }
            line.finish(out);
        }

        fn add_block(node: &Node, parent: &Style, tables: u8, out: &mut Vec<Block>) {
            let (mut style, background) = styled(parent, node);
            style.backdrop = background.or(style.backdrop);
            let mut group = Group {
                background,
                ..Group::default()
            };
            match node.tag.as_str() {
                "hr" => return out.push(Block::Rule),
                "ul" | "ol" => {
                    group.left = 26.;
                    group.bottom = 12.;
                    let mut number = node.number("start");
                    for child in node.children.iter().filter(|child| !child.is_blank()) {
                        if child.tag != "li" {
                            // Word and Google Docs nest lists without an item.
                            add_blocks(
                                std::slice::from_ref(child),
                                &style,
                                tables,
                                &mut group.blocks,
                            );
                            continue;
                        }
                        let (mut style, background) = styled(&style, child);
                        style.backdrop = background.or(style.backdrop);
                        let mut item = Group {
                            background,
                            ..Group::default()
                        };
                        add_blocks(&child.children, &style, tables, &mut item.blocks);
                        let mut marker = Paragraph::default();
                        let label = match node.tag.as_str() {
                            "ul" => "•".to_owned(),
                            _ => format!("{number}."),
                        };
                        let plain = Style {
                            align: Align::Left,
                            underline: false,
                            strike: false,
                            ..style
                        };
                        marker.push(&label, &plain);
                        item.marker = Some(marker);
                        number += 1;
                        group.blocks.push(Block::Group(item));
                    }
                    return out.push(Block::Group(group));
                }
                "blockquote" => (group.left, group.bottom) = (26., 8.),
                "dd" => group.left = 26.,
                "p" | "pre" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => group.bottom = 8.,
                _ => {}
            }
            add_blocks(&node.children, &style, tables, &mut group.blocks);
            out.push(Block::Group(group));
        }

        fn rows(nodes: &[Node], style: &Style, tables: u8) -> Vec<Row> {
            let mut result = Vec::new();
            for node in nodes {
                let (mut style, background) = styled(style, node);
                style.backdrop = background.or(style.backdrop);
                if node.tag != "tr" {
                    if node.is_row() {
                        result.extend(rows(&node.children, &style, tables));
                    }
                    continue;
                }
                let cells = node.children.iter();
                let cells = cells.filter(|n| matches!(n.tag.as_str(), "td" | "th"));
                result.push(Row {
                    background,
                    cells: cells
                        .map(|cell| {
                            let (mut style, background) = styled(&style, cell);
                            style.backdrop = background.or(style.backdrop);
                            let mut blocks = Vec::new();
                            add_blocks(&cell.children, &style, tables, &mut blocks);
                            Cell {
                                blocks,
                                columns: cell.number("colspan"),
                                rows: cell.number("rowspan"),
                                background,
                            }
                        })
                        .collect(),
                });
            }
            result
        }

        fn add_inline(node: &Node, parent: &Style, line: &mut Paragraph) {
            if node.tag.is_empty() {
                return match parent.preserve {
                    true => line.push(&node.text.replace("\r\n", "\n"), parent),
                    false => line.push_collapsed(&node.text, parent),
                };
            }
            if node.tag == "br" {
                return line.push_break(parent);
            }
            let (mut style, background) = styled(parent, node);
            style.highlight = background.or(style.highlight);
            for child in &node.children {
                add_inline(child, &style, line);
            }
        }

        /// The style inside an element, and the element's own background.
        fn styled(parent: &Style, node: &Node) -> (Style, Option<Color>) {
            let mut style = parent.clone();
            let mut background = None;
            match node.tag.as_str() {
                "b" | "strong" | "th" => style.weight = 700,
                "i" | "em" | "cite" | "var" | "dfn" => style.italic = true,
                "u" | "ins" => style.underline = true,
                "s" | "del" | "strike" => style.strike = true,
                "sub" => (style.shift, style.size) = (style.size * 0.2, 12.),
                "sup" => (style.shift, style.size) = (style.size * -0.35, 12.),
                "code" | "kbd" | "samp" | "tt" => style.family = MONO_FONT.into(),
                "pre" => (style.family, style.preserve) = (MONO_FONT.into(), true),
                "mark" => background = Some([255, 255, 0, 255]),
                "center" => style.align = Align::Center,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    style.weight = 700;
                    style.size = HEADINGS[usize::from(node.tag.as_bytes()[1] - b'1')];
                }
                _ => {}
            }
            let presentation = [
                ("color", node.attribute("color")),
                ("background-color", node.attribute("bgcolor")),
                ("text-align", node.attribute("align")),
                ("font-family", node.attribute("face")),
            ];
            let inline = node.attribute("style").unwrap_or("");
            let declarations = inline.split(';').take(64).filter_map(|d| d.split_once(':'));
            for (key, value) in presentation
                .iter()
                .filter_map(|&(key, value)| Some((key, value?)))
                .chain(declarations)
            {
                let value = value.trim();
                if !value.is_empty() && value.len() <= 256 {
                    declare(
                        &key.trim().to_ascii_lowercase(),
                        value,
                        parent.size,
                        &mut style,
                        &mut background,
                    );
                }
            }
            (style, background)
        }

        fn declare(
            key: &str,
            value: &str,
            parent_size: f32,
            style: &mut Style,
            background: &mut Option<Color>,
        ) {
            let lower = value.to_ascii_lowercase();
            let lower = lower.trim_end_matches("!important").trim_end();
            match key {
                "color" => {
                    if let Some(color) = parse_color(lower) {
                        style.color = color;
                    }
                }
                "background" | "background-color" => {
                    if let Some(color) = parse_color(lower) {
                        *background = (color[3] > 2).then_some(color);
                    }
                }
                "font-weight" => match lower {
                    "normal" => style.weight = 400,
                    "bold" | "bolder" => style.weight = 700,
                    _ => {
                        if let Ok(weight @ 1..=999) = lower.parse() {
                            style.weight = weight;
                        }
                    }
                },
                "font-style" => match lower {
                    "italic" | "oblique" => style.italic = true,
                    "normal" => style.italic = false,
                    _ => {}
                },
                "font-family" => style.family = value.into(),
                "font-size" => {
                    if let Some(size) = font_size(lower, parent_size) {
                        style.size = size;
                    }
                }
                "text-align" => match lower {
                    "left" | "start" => style.align = Align::Left,
                    "center" => style.align = Align::Center,
                    "right" | "end" => style.align = Align::Right,
                    "justify" => style.align = Align::Justify,
                    _ => {}
                },
                "text-decoration" | "text-decoration-line" => {
                    for word in lower.split_ascii_whitespace() {
                        match word {
                            "none" => (style.underline, style.strike) = (false, false),
                            "underline" => style.underline = true,
                            "line-through" => style.strike = true,
                            _ => {}
                        }
                    }
                }
                "white-space" => match lower {
                    "pre" | "pre-wrap" | "pre-line" | "break-spaces" => style.preserve = true,
                    "normal" | "nowrap" => style.preserve = false,
                    _ => {}
                },
                _ => {}
            }
        }

        fn font_size(value: &str, parent: f32) -> Option<f32> {
            let units = [
                ("px", 1.),
                ("pt", 4. / 3.),
                ("rem", 16.),
                ("em", parent),
                ("%", parent / 100.),
            ];
            let (number, unit) = units
                .iter()
                .find_map(|(name, unit)| Some((value.strip_suffix(name)?, unit)))?;
            let size = number.trim().parse::<f32>().ok()? * unit;
            (size.is_finite() && size > 0.).then(|| size.clamp(8., 128.))
        }

        pub(super) fn parse_color(value: &str) -> Option<Color> {
            if let Some(hex) = value.strip_prefix('#') {
                let digits: Option<Vec<u8>> = hex
                    .chars()
                    .map(|c| c.to_digit(16).map(|d| d as u8))
                    .collect();
                return Some(match *digits?.as_slice() {
                    [r, g, b] => [r * 17, g * 17, b * 17, 255],
                    [r, g, b, a] => [r * 17, g * 17, b * 17, a * 17],
                    [r, r2, g, g2, b, b2] => [r * 16 + r2, g * 16 + g2, b * 16 + b2, 255],
                    [r, r2, g, g2, b, b2, a, a2] => {
                        [r * 16 + r2, g * 16 + g2, b * 16 + b2, a * 16 + a2]
                    }
                    _ => return None,
                });
            }
            if let Some(body) = value.strip_prefix("rgb") {
                let body = body.strip_prefix('a').unwrap_or(body);
                let body = body.trim().strip_prefix('(')?.strip_suffix(')')?;
                let parts: Vec<&str> = body
                    .split([',', '/', ' '])
                    .filter(|part| !part.is_empty())
                    .collect();
                if !matches!(parts.len(), 3 | 4) {
                    return None;
                }
                let mut color = [255; 4];
                for (index, part) in parts.iter().enumerate() {
                    let (number, unit) = match part.strip_suffix('%') {
                        Some(number) => (number, 2.55),
                        None if index == 3 => (*part, 255.),
                        None => (*part, 1.),
                    };
                    let number = number.parse::<f32>().ok().filter(|n| n.is_finite())?;
                    color[index] = (number * unit).round().clamp(0., 255.) as u8;
                }
                return Some(color);
            }
            if value == "transparent" {
                return Some([0; 4]);
            }
            let mut words = NAMED_COLORS.split_ascii_whitespace();
            words.find(|word| *word == value)?;
            let code = u32::from_str_radix(words.next()?, 16).ok()?;
            let [_, r, g, b] = code.to_be_bytes();
            Some([r, g, b, 255])
        }

        const NAMED_COLORS: &str = "\
            aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff \
            beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff \
            blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 \
            chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c \
            cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 \
            darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b \
            darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 \
            darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f \
            darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 \
            deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 \
            floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc \
            ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 \
            greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c \
            indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 \
            lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 \
            lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 \
            lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa \
            lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 \
            lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 \
            magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd \
            mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 \
            mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc \
            mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 \
            moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 \
            olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa \
            palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 \
            peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 \
            purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 \
            saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee \
            sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 \
            slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c \
            teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee \
            wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";
    }

    fn ellipsis(blocks: &mut Vec<Block>) {
        let mut paragraph = Paragraph::default();
        paragraph.push("…", &Style::default());
        blocks.push(Block::Paragraph(paragraph));
    }

    // ----- RTF -----

    mod rtf {
        use super::*;

        const MAX_GROUPS: usize = 1000;
        #[rustfmt::skip]
        const SKIPPED: [&str; 24] = [
            "stylesheet", "info", "pict", "object", "header", "headerl", "headerr", "headerf",
            "footer", "footerl", "footerr", "footerf", "footnote", "fldinst", "generator",
            "listtable", "listoverridetable", "revtbl", "rsidtbl", "themedata", "datastore",
            "nonshppict", "xmlnstbl", "filetbl",
        ];

        #[derive(Clone, Copy, PartialEq)]
        enum Target {
            Text,
            Fonts,
            Colors,
            Nothing,
        }

        #[derive(Clone)]
        struct State {
            target: Target,
            style: Style,
            page: u32,
            /// Plain characters that follow each Unicode escape.
            fallback: usize,
            hidden: bool,
            in_table: bool,
            left: f32,
            after: f32,
        }

        #[derive(Clone, Default)]
        struct Font {
            name: Vec<u8>,
            charset: i32,
        }

        struct Reader {
            state: State,
            stack: Vec<State>,
            fonts: HashMap<i32, Font>,
            font: i32,
            default_font: i32,
            default_page: u32,
            colors: Vec<Option<Color>>,
            channels: [u8; 3],
            colored: bool,
            /// Bytes in the current code page. Some characters span two escapes.
            bytes: Vec<u8>,
            skip: usize,
            line: Paragraph,
            blocks: Vec<Block>,
            cell: Vec<Block>,
            row: Row,
            table: Vec<Row>,
            length: usize,
        }

        pub(super) fn document(data: &[u8]) -> Vec<Block> {
            if data.len() > MAX_TEXT_BYTES || !data.starts_with(br"{\rtf") {
                return Vec::new();
            }
            let mut reader = Reader {
                state: State {
                    target: Target::Text,
                    style: Style::default(),
                    page: 1252,
                    fallback: 1,
                    hidden: false,
                    in_table: false,
                    left: 0.,
                    after: 0.,
                },
                stack: Vec::new(),
                fonts: HashMap::new(),
                font: 0,
                default_font: 0,
                default_page: 1252,
                colors: Vec::new(),
                channels: [0; 3],
                colored: false,
                bytes: Vec::new(),
                skip: 0,
                line: Paragraph::default(),
                blocks: Vec::new(),
                cell: Vec::new(),
                row: Row::default(),
                table: Vec::new(),
                length: 0,
            };
            reader.read(data);
            reader.flush();
            if !reader.line.text.is_empty() {
                reader.end_line();
            }
            if !reader.cell.is_empty() {
                reader.end_cell();
            }
            reader.end_row();
            reader.end_table();
            if reader.length >= MAX_CHARACTERS {
                ellipsis(&mut reader.blocks);
            }
            reader.blocks
        }

        impl Reader {
            fn read(&mut self, data: &[u8]) {
                let mut at = 0;
                while at < data.len() && self.length < MAX_CHARACTERS {
                    let byte = data[at];
                    at += 1;
                    match byte {
                        b'{' => {
                            self.flush();
                            self.skip = 0;
                            if self.stack.len() >= MAX_GROUPS {
                                return;
                            }
                            self.stack.push(self.state.clone());
                        }
                        b'}' => {
                            self.flush();
                            self.skip = 0;
                            match self.stack.pop() {
                                Some(state) => self.state = state,
                                None => return,
                            }
                            if self.stack.is_empty() {
                                return;
                            }
                        }
                        b'\\' => at = self.control(data, at),
                        b'\r' | b'\n' | 0 => {}
                        _ => self.byte(byte),
                    }
                }
            }

            /// Handle one control and return the offset after it.
            fn control(&mut self, data: &[u8], at: usize) -> usize {
                let Some(&symbol) = data.get(at) else {
                    return at;
                };
                if !symbol.is_ascii_alphabetic() {
                    match symbol {
                        b'\'' => {
                            let hex = data.get(at + 1..at + 3);
                            let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
                            if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok())
                            {
                                self.byte(byte);
                                return at + 3;
                            }
                        }
                        b'\\' | b'{' | b'}' => self.byte(symbol),
                        b'*' => self.state.target = Target::Nothing,
                        b'~' => self.text("\u{a0}"),
                        b'_' => self.text("\u{2011}"),
                        b'\r' | b'\n' => self.word("par", None),
                        _ => {}
                    }
                    return at + 1;
                }
                let letters = data[at..].iter().take_while(|b| b.is_ascii_alphabetic());
                let mut end = at + letters.count();
                let word = String::from_utf8_lossy(&data[at..end]).into_owned();
                let number = end;
                end += usize::from(data.get(end) == Some(&b'-'));
                end += data[end..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let value = std::str::from_utf8(&data[number..end]);
                let value = value.ok().and_then(|value| value.parse::<i32>().ok());
                if value.is_none() {
                    end = number;
                }
                end += usize::from(data.get(end) == Some(&b' '));
                if word == "bin" {
                    return end.saturating_add(value.unwrap_or(0).max(0) as usize);
                }
                self.word(&word, value);
                end
            }

            fn byte(&mut self, byte: u8) {
                if self.skip > 0 {
                    self.skip -= 1;
                    return;
                }
                match self.state.target {
                    Target::Nothing => {}
                    Target::Text => self.bytes.push(byte),
                    Target::Fonts if byte != b';' => {
                        let name = &mut self.fonts.entry(self.font).or_default().name;
                        if name.len() < 128 {
                            name.push(byte);
                        }
                    }
                    Target::Fonts => {}
                    Target::Colors => {
                        if byte == b';' {
                            let [r, g, b] = std::mem::take(&mut self.channels);
                            let colored = std::mem::take(&mut self.colored);
                            self.colors.push(colored.then_some([r, g, b, 255]));
                        }
                    }
                }
            }

            /// Move decoded bytes into the paragraph, before the style changes.
            fn flush(&mut self) {
                if !self.bytes.is_empty() {
                    let units = decode_bytes(&std::mem::take(&mut self.bytes), self.state.page);
                    self.units(&units);
                }
            }

            fn text(&mut self, text: &str) {
                self.flush();
                self.units(&text.encode_utf16().collect::<Vec<_>>());
            }

            fn units(&mut self, units: &[u16]) {
                if self.state.target == Target::Text && !self.state.hidden {
                    self.length += units.len();
                    self.line.push_units(units, &self.state.style);
                }
            }

            fn color(&self, value: Option<i32>) -> Option<Color> {
                *self.colors.get(usize::try_from(value?).ok()?)?
            }

            fn select_font(&mut self, index: i32) {
                let font = self.fonts.get(&index);
                self.state.page = font
                    .and_then(|font| code_page(font.charset))
                    .unwrap_or(self.default_page);
                let name = font.map(|font| {
                    let name = decode_bytes(&font.name, self.state.page);
                    String::from_utf16_lossy(&name).trim().to_owned()
                });
                self.state.style.family = match name {
                    Some(name) if !name.is_empty() => name.into(),
                    _ => SYSTEM_FONT.into(),
                };
            }

            fn plain(&mut self) {
                let align = self.state.style.align;
                self.state.style = Style {
                    align,
                    ..Style::default()
                };
                self.state.hidden = false;
                self.select_font(self.default_font);
            }

            fn word(&mut self, word: &str, value: Option<i32>) {
                if word == "u" {
                    self.flush();
                    if let Some(value) = value {
                        self.units(&[value as u16]);
                    }
                    self.skip = self.state.fallback;
                    return;
                }
                if self.skip > 0 {
                    self.skip -= 1;
                    return;
                }
                self.flush();
                if SKIPPED.contains(&word) {
                    self.state.target = Target::Nothing;
                    return;
                }
                let on = value != Some(0);
                match self.state.target {
                    Target::Nothing => return,
                    Target::Fonts => {
                        match word {
                            "f" => self.font = value.unwrap_or(0),
                            "fcharset" => {
                                let font = self.fonts.entry(self.font).or_default();
                                font.charset = value.unwrap_or(0);
                            }
                            _ => {}
                        }
                        return;
                    }
                    Target::Colors => {
                        let channel = match word {
                            "red" => 0,
                            "green" => 1,
                            "blue" => 2,
                            _ => return,
                        };
                        self.channels[channel] = value.unwrap_or(0).clamp(0, 255) as u8;
                        self.colored = true;
                        return;
                    }
                    Target::Text => {}
                }
                let twips = value.unwrap_or(0) as f32 / 15.;
                match word {
                    "fonttbl" => self.state.target = Target::Fonts,
                    "colortbl" => self.state.target = Target::Colors,
                    "ansicpg" => {
                        self.default_page = value.map_or(1252, i32::unsigned_abs);
                        self.state.page = self.default_page;
                    }
                    "deff" => self.default_font = value.unwrap_or(0),
                    "uc" => self.state.fallback = value.unwrap_or(1).clamp(0, 16) as usize,
                    "plain" => self.plain(),
                    "f" => self.select_font(value.unwrap_or(0)),
                    "fs" => {
                        let size = value.unwrap_or(24) as f32 * 2. / 3.;
                        self.state.style.size = size.clamp(8., 128.);
                    }
                    "b" => self.state.style.weight = if on { 700 } else { 400 },
                    "i" => self.state.style.italic = on,
                    "ul" | "uld" | "uldash" | "uldb" | "ulw" | "ulth" | "ulwave" => {
                        self.state.style.underline = on;
                    }
                    "ulnone" => self.state.style.underline = false,
                    "strike" | "striked" => self.state.style.strike = on,
                    "v" => self.state.hidden = on,
                    "cf" => self.state.style.color = self.color(value).unwrap_or(BLACK),
                    "highlight" | "cb" | "chcbpat" => {
                        self.state.style.highlight = self.color(value);
                    }
                    "sub" => self.state.style.shift = self.state.style.size * 0.2,
                    "super" => self.state.style.shift = self.state.style.size * -0.35,
                    "nosupersub" => self.state.style.shift = 0.,
                    "pard" => {
                        self.state.style.align = Align::Left;
                        self.state.in_table = false;
                        (self.state.left, self.state.after) = (0., 0.);
                    }
                    "ql" => self.state.style.align = Align::Left,
                    "qc" => self.state.style.align = Align::Center,
                    "qr" => self.state.style.align = Align::Right,
                    "qj" => self.state.style.align = Align::Justify,
                    "li" => self.state.left = twips.clamp(0., 200.),
                    "sa" => self.state.after = twips.clamp(0., 8.),
                    "intbl" => self.state.in_table = true,
                    "par" | "sect" | "page" => self.end_line(),
                    "line" => self.text("\n"),
                    "tab" | "nestcell" => self.text("\t"),
                    "cell" => self.end_cell(),
                    "row" => self.end_row(),
                    "emdash" => self.text("—"),
                    "endash" => self.text("–"),
                    "emspace" => self.text("\u{2003}"),
                    "enspace" => self.text("\u{2002}"),
                    "bullet" => self.text("•"),
                    "lquote" => self.text("‘"),
                    "rquote" => self.text("’"),
                    "ldblquote" => self.text("“"),
                    "rdblquote" => self.text("”"),
                    _ => {}
                }
            }

            fn end_line(&mut self) {
                let mut line = std::mem::take(&mut self.line);
                // The mark at the end decides, since alignment often follows the text.
                let base = line.base.get_or_insert_with(|| self.state.style.clone());
                base.align = self.state.style.align;
                self.length += 1;
                let block = Block::Group(Group {
                    blocks: vec![Block::Paragraph(line)],
                    left: self.state.left,
                    bottom: self.state.after,
                    ..Group::default()
                });
                if self.state.in_table {
                    self.cell.push(block);
                } else {
                    self.end_row();
                    self.end_table();
                    self.blocks.push(block);
                }
            }

            fn end_cell(&mut self) {
                self.state.in_table = true;
                self.end_line();
                self.row.cells.push(Cell {
                    blocks: std::mem::take(&mut self.cell),
                    columns: 1,
                    rows: 1,
                    background: None,
                });
            }

            fn end_row(&mut self) {
                let row = std::mem::take(&mut self.row);
                if !row.cells.is_empty() {
                    self.table.push(row);
                }
            }

            fn end_table(&mut self) {
                let table = std::mem::take(&mut self.table);
                if !table.is_empty() {
                    self.blocks.push(Block::Table(table));
                }
            }
        }

        fn code_page(charset: i32) -> Option<u32> {
            Some(match charset {
                77 => 10000,
                128 => 932,
                129 => 949,
                134 => 936,
                136 => 950,
                161 => 1253,
                162 => 1254,
                163 => 1258,
                177 => 1255,
                178 => 1256,
                186 => 1257,
                204 => 1251,
                222 => 874,
                238 => 1250,
                _ => return None,
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn limits() -> Limits {
            Limits::new(1440., 900., 1.)
        }

        fn flat(blocks: &[Block]) -> Vec<String> {
            let mut lines = Vec::new();
            visit(blocks, &mut |p| {
                lines.push(String::from_utf16_lossy(&p.text))
            });
            lines
        }

        fn style_of(blocks: &[Block], word: &str) -> Style {
            let mut found = None;
            visit(blocks, &mut |p| {
                let mut start = 0;
                for (end, style) in &p.runs {
                    if String::from_utf16_lossy(&p.text[start..*end]).contains(word) {
                        found = Some(style.clone());
                    }
                    start = *end;
                }
            });
            found.unwrap_or_else(|| panic!("no run contains {word:?}"))
        }

        fn count(image: &RgbaImage, matches: impl Fn(&Rgba<u8>) -> bool) -> usize {
            image.pixels().filter(|p| matches(p)).count()
        }

        #[test]
        fn plain_text_fits_its_content_and_scale() {
            let short = render_plain("Hello", limits()).unwrap().unwrap();
            assert_eq!(short.get_pixel(0, 0).0, WHITE);
            assert!(count(&short, |p| p[0] < 60) > 20);
            assert!(short.width() < 200 && short.height() < 100);
            let twice = Limits {
                scale: 2.,
                ..limits()
            };
            let large = render_plain("Hello", twice).unwrap().unwrap();
            assert_eq!(large.dimensions(), (short.width() * 2, short.height() * 2));
            assert!(render_plain(" \r\n\t", limits()).unwrap().is_none());

            let long = "word ".repeat(10_000);
            let long = render_plain(&long, limits()).unwrap().unwrap();
            assert!(long.width() <= 980 + 48 && long.height() <= 738);
        }

        #[test]
        fn text_outside_the_padding_is_clipped() {
            let text = "line\n".repeat(500);
            let image = render_plain(&text, limits()).unwrap().unwrap();
            let edge = image.height() - PADDING_Y as u32;
            for (_, y, pixel) in image.enumerate_pixels() {
                assert!(y < edge || pixel.0 == WHITE);
            }
        }

        #[test]
        fn emoji_are_drawn_in_color() {
            let image = render_plain("\u{1f600}", limits()).unwrap().unwrap();
            assert!(count(&image, |p| p[0] > 200 && p[1] > 120 && p[2] < 100) > 10);
        }

        #[test]
        fn html_uses_the_clipboard_fragment() {
            let body = "<b>skip</b><p>caf\u{e9}</p><b>skip</b>";
            let (start, end) = (body.find("<p>").unwrap(), body.rfind("<b>").unwrap());
            let size = format!(
                "Version:0.9\r\nStartFragment:{:08}\r\nEndFragment:{:08}\r\n",
                0, 0
            );
            let data = format!(
                "Version:0.9\r\nStartFragment:{:08}\r\nEndFragment:{:08}\r\n{body}",
                size.len() + start,
                size.len() + end
            );
            assert_eq!(flat(&html::document(data.as_bytes())), ["caf\u{e9}"]);
            let wide: Vec<u8> = "\u{feff}<p>wide</p>"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            assert_eq!(flat(&html::document(&wide)), ["wide"]);
            // Offsets that point nowhere fall back to the whole text.
            let broken = b"Version:1\r\nStartFragment:9\r\nEndFragment:999999\r\n<p>x</p>";
            assert!(flat(&html::document(broken)).contains(&"x".to_owned()));
        }

        #[test]
        fn html_drops_active_and_external_content() {
            let blocks = html::document(
                b"<head><title>t</title></head><script>if (a<b) x('</p>')</script>\
                <style>p{}</style><svg><text>svg</text></svg><img src=x alt=y><!-- <p>c</p> -->\
                <p onclick='bad()'>safe<object>o<object>o</object>o</object> text</p>",
            );
            assert_eq!(flat(&blocks), ["safe text"]);
        }

        #[test]
        fn html_collapses_space_and_keeps_breaks() {
            let blocks = html::document(
                b"<div>  one\n <b> two </b> three </div>\n<br><p>four<br>five<br></p>\
                <pre>a\n  b</pre><p>&lt;&amp;&nbsp;&#x41;&#66; &bogus; & 1 < 2</p>",
            );
            assert_eq!(
                flat(&blocks),
                [
                    "one two three",
                    "",
                    "four\nfive",
                    "a\n  b",
                    "<&\u{a0}AB &bogus; & 1 < 2"
                ]
            );
        }

        #[test]
        fn html_repairs_unclosed_and_misnested_elements() {
            let blocks = html::document(
                b"<ul><li>one<li>two</ul><p>three<p>four</b></i><b><i>five</b> six</i>\
                <table><tr><td>a<td>b<tr><td>c</table>",
            );
            assert_eq!(
                flat(&blocks),
                ["one", "two", "three", "fourfive six", "a", "b", "c"]
            );
            // Google Docs wraps paragraphs in an inline element.
            let blocks = html::document(b"<b style='font-weight:normal'><p>x</p><p>y</p></b>");
            assert_eq!(flat(&blocks), ["x", "y"]);
            assert_eq!(style_of(&blocks, "x").weight, 400);
            // Malformed markup must finish without panicking.
            for text in [
                "<", "</", "<p", "<p a", "<p a=", "<p a='", "&", "&#", "é<", "<p =>é", "<\u{e9}",
            ] {
                html::document(text.as_bytes());
            }
        }

        #[test]
        fn html_styles_cascade() {
            let blocks = html::document(
                b"<div style=\"color:#d4d4d4; background-color:rgb(30, 30, 30);\
                font-family:Consolas, 'Courier New', monospace; font-size:12pt; white-space:pre\">\
                <span style='color:#569cd6'>let</span>  <i>x</i></div>\
                <font color=red>r</font><h2 align=center>h</h2><mark>m</mark>",
            );
            let word = style_of(&blocks, "let");
            assert_eq!(word.color, [0x56, 0x9c, 0xd6, 255]);
            assert_eq!(word.backdrop, Some([30, 30, 30, 255]));
            assert!((word.size - 16.).abs() < 0.01 && word.family.starts_with("Consolas"));
            assert_eq!(flat(&blocks)[0], "let  x");
            assert!(style_of(&blocks, "x").italic);
            assert_eq!(style_of(&blocks, "r").color, [255, 0, 0, 255]);
            let heading = style_of(&blocks, "h");
            assert_eq!((heading.size, heading.weight), (24., 700));
            assert_eq!(heading.align, Align::Center);
            assert!(style_of(&blocks, "m").highlight.is_some());
        }

        #[test]
        fn colors_follow_css() {
            for (text, color) in [
                ("#abc", Some([0xaa, 0xbb, 0xcc, 255])),
                ("#11223344", Some([0x11, 0x22, 0x33, 0x44])),
                ("rgba(1, 2, 3, .5)", Some([1, 2, 3, 128])),
                ("rgb(1 2 3 / 50%)", Some([1, 2, 3, 128])),
                ("transparent", Some([0; 4])),
                ("tomato", Some([255, 99, 71, 255])),
                ("#12", None),
                ("url(http://x)", None),
                ("windowtext", None),
                ("ff6347", None),
            ] {
                assert_eq!(html::parse_color(text), color, "{text}");
            }
        }

        #[test]
        fn dark_snippet_fills_the_pin() {
            let image = render_html(
                b"<div style='background:#1e1e1e;color:#fff;white-space:pre'><div>fn main() {}</div></div>",
                limits(),
            )
            .unwrap()
            .unwrap();
            assert_eq!(image.get_pixel(0, 0).0, [30, 30, 30, 255]);
            assert!(count(&image, |p| p[0] > 200) > 20);
            assert!(
                render_html(b"<p> </p><img src=x>", limits())
                    .unwrap()
                    .is_none()
            );
        }

        #[test]
        fn tables_size_columns_to_their_content() {
            assert_eq!(fit_columns(&[10., 500., 500.], 210.), [10., 100., 100.]);
            assert_eq!(fit_columns(&[10., 20.], 210.), [10., 20.]);
            let html = b"<table><tr><td rowspan=2 bgcolor=red>a</td><td colspan=2>b</td></tr>\
                <tr><td>c</td><td>d</td></tr></table>";
            let image = render_html(html, limits()).unwrap().unwrap();
            assert!(image.width() < 200, "{}", image.width());
            // The tall cell's color, the only one here, also fills the pin.
            assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
            let html = b"<p><span style='background:white'>much more text</span></p><table>\
                <tr><td rowspan=2 bgcolor=red>a</td><td>b</td></tr><tr><td>c</td></tr></table>";
            let image = render_html(html, limits()).unwrap().unwrap();
            let red = |p: &Rgba<u8>| p.0 == [255, 0, 0, 255];
            let rows = image.rows().filter(|row| row.clone().any(red)).count();
            assert!(rows > 40, "{rows}");
            // Rows without their table, as a spreadsheet fragment has them.
            let rows = html::document(b"<tr><td>1</td><td>2</td></tr>\n<tr><td>3</td></tr>");
            assert!(matches!(rows.as_slice(), [Block::Table(rows)] if rows.len() == 2));
        }

        #[test]
        fn limits_bound_hostile_documents() {
            let deep = "<div>".repeat(5000) + "x";
            assert!(flat(&html::document(deep.as_bytes())).contains(&"…".to_owned()));
            let tables = "<table><tr><td>x".repeat(20);
            render_html(tables.as_bytes(), limits()).unwrap();
            let spans = "<tr>".to_owned() + &"<td colspan=100 rowspan=100>x".repeat(2000);
            render_html(spans.as_bytes(), limits()).unwrap();
            let long = format!("<p>{}</p>", "é".repeat(MAX_CHARACTERS + 5));
            let lines = flat(&html::document(long.as_bytes()));
            assert_eq!(lines[0].chars().count(), MAX_CHARACTERS);
            assert_eq!(lines[1], "…");
            assert!(
                rtf::document(("{\\rtf1 ".to_owned() + &"{".repeat(100_000)).as_bytes()).is_empty()
            );
            let long = format!("{{\\rtf1 {}}}", "a\\par ".repeat(MAX_CHARACTERS));
            assert_eq!(flat(&rtf::document(long.as_bytes())).last().unwrap(), "…");
        }

        #[test]
        fn rtf_reads_text_and_styles() {
            let blocks = rtf::document(
                br"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fcharset204 Arial;}}
{\colortbl ;\red255\green0\blue0;\red255\green255\blue0;}{\*\generator Bad;}{\info{\title Bad}}
\pard\plain\f0\fs22 Caf\'e9 {\b bold} \cf1\i red\i0\cf0\par
\qc\highlight2 yellow\highlight0\line \u8364? \u-10179?\u-8704?\par
{\f1\'cf\'f0\'e8}{\pict\pngblip 89504e47}{\v hidden}\{\}\~x{\field{\*\fldinst HYPERLINK}{\fldrslt link}}\par}",
            );
            assert_eq!(
                flat(&blocks),
                ["Café bold red", "yellow\n€ \u{1f600}", "При{}\u{a0}xlink"]
            );
            let bold = style_of(&blocks, "bold");
            assert_eq!((bold.weight, &*bold.family), (700, "Calibri"));
            assert!((bold.size - 14.667).abs() < 0.01);
            let red = style_of(&blocks, "red");
            assert!(red.italic && red.color == [255, 0, 0, 255]);
            assert_eq!(
                style_of(&blocks, "yellow").highlight,
                Some([255, 255, 0, 255])
            );
            assert_eq!(style_of(&blocks, "При").family.as_ref(), "Arial");
        }

        #[test]
        fn rtf_reads_tables_and_rejects_other_data() {
            let blocks = rtf::document(
                br"{\rtf1 before\par\trowd\intbl a\cell b\cell\row\trowd\intbl c\cell d\cell\row\pard after\par}",
            );
            assert!(matches!(
                blocks.as_slice(),
                [Block::Group(_), Block::Table(rows), Block::Group(_)]
                    if rows.len() == 2 && rows.iter().all(|row| row.cells.len() == 2)
            ));
            assert_eq!(flat(&blocks), ["before", "a", "b", "c", "d", "after"]);
            assert!(rtf::document(b"plain text").is_empty());
            for text in [
                &br"{\rtf1\"[..],
                br"{\rtf1\'",
                br"{\rtf1\bin99999 x",
                br"{\rtf1}}x",
            ] {
                rtf::document(text);
            }
            assert!(render_rtf(br"{\rtf1 rich}", limits()).unwrap().is_some());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dib(header: u32, height: i32, compression: u32, alpha: u32, pixels: &[u8]) -> Vec<u8> {
        let mut data = vec![0; header as usize];
        let mut set = |offset: usize, value: u32| {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        set(0, header);
        set(4, 1);
        set(8, height.cast_unsigned());
        set(12, 1 | 32 << 16);
        set(16, compression);
        if header >= 56 {
            set(40, 0xff_0000);
            set(44, 0xff00);
            set(48, 0xff);
            set(52, alpha);
        }
        data.extend_from_slice(pixels);
        data
    }

    #[test]
    fn clipboard_contention_retries_then_reports_a_busy_program() {
        let mut attempts = 0;
        let mut waits = Vec::new();
        retry_open(
            || {
                attempts += 1;
                attempts == 7
            },
            |delay| waits.push(delay.as_millis()),
        )
        .unwrap();
        assert_eq!(waits, [20, 40, 60, 80, 100, 120]);
        let mut waited = Duration::ZERO;
        assert!(retry_open(|| false, |delay| waited += delay).is_err());
        assert_eq!(waited, Duration::from_millis(560));
        retry_open(|| true, |_| panic!("No delay when available")).unwrap();
    }

    #[test]
    fn optional_format_failure_does_not_block_png_dib_or_file_drop() {
        let dib = u32::from(CF_DIBV5);
        let file = u32::from(CF_HDROP);
        let reject = |format, data| {
            ensure!(format != 1234, "Synthetic clipboard rejection");
            Ok(data)
        };
        let images = vec![(1234, "JPEG"), (1235, "PNG"), (dib, "DIBV5")];
        let kept = representations(images, None, reject).unwrap();
        assert_eq!(kept, [(1235, "PNG"), (dib, "DIBV5")]);
        let media = vec![(file, "file"), (1234, "video/mp4")];
        assert_eq!(
            representations(media.clone(), Some(file), reject).unwrap(),
            [(file, "file")]
        );
        assert!(
            representations(media, Some(file), |id, data| {
                ensure!(id != file, "File drop rejected");
                Ok(data)
            })
            .is_err()
        );
        assert!(representations(vec![(1234, "unsupported")], None, reject).is_err());
    }

    #[test]
    fn clipboard_image_densities_match_at_non_integral_scale() {
        let options = Export {
            source_scale: 1.25,
            ..Default::default()
        };
        let pixels = RgbaImage::new(11, 8);
        for (name, data) in winshot_storage::clipboard_formats(&pixels, &options, false).unwrap() {
            let scale = if name == "DIBV5" {
                dib_scale(&data)
            } else {
                decode(&data).unwrap().1
            };
            assert_eq!(scale, 1.25);
        }
        assert_eq!(dib_scale(&[]), 1.);
    }

    #[test]
    fn stored_formats_round_trip() {
        let image = RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 * 40, y as u8 * 90, 7, 100 + x as u8])
        });
        let formats = winshot_storage::clipboard_formats(&image, &Export::default(), true).unwrap();
        assert!(!formats.is_empty());
        for (name, bytes) in formats {
            let decoded = match name {
                "DIBV5" => decode_dib(&bytes),
                _ => decode(&bytes).map(|(image, _)| image),
            };
            assert_eq!(decoded.unwrap(), image, "{name}");
        }
    }

    #[test]
    fn dib_direction_and_alpha() {
        let pixels = [3, 2, 1, 9, 6, 5, 4, 8];
        let read = |data: Vec<u8>| decode_dib(&data).unwrap().into_raw();
        assert_eq!(
            read(dib(124, -2, 3, 0xff00_0000, &pixels)),
            [1, 2, 3, 9, 4, 5, 6, 8]
        );
        assert_eq!(
            read(dib(124, 2, 3, 0, &pixels)),
            [4, 5, 6, 255, 1, 2, 3, 255]
        );
        assert_eq!(
            read(dib(40, 2, 0, 0, &pixels)),
            [4, 5, 6, 255, 1, 2, 3, 255]
        );
        // A fully transparent DIB with an explicit mask stays transparent.
        let empty = [3, 2, 1, 0, 6, 5, 4, 0];
        assert_eq!(
            read(dib(124, -2, 3, 0xff00_0000, &empty)),
            [1, 2, 3, 0, 4, 5, 6, 0]
        );
    }

    #[test]
    fn dib_profile_may_precede_pixels() {
        let mut data = dib(124, -1, 3, 0xff00_0000, &[0xee; 8]);
        data.extend_from_slice(&[3, 2, 1, 255]);
        data[56..60].copy_from_slice(&0x4d42_4544u32.to_le_bytes());
        data[112..116].copy_from_slice(&124u32.to_le_bytes());
        data[116..120].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(decode_dib(&data).unwrap().into_raw(), [1, 2, 3, 255]);
    }

    #[test]
    fn dib_other_depths_and_malformed_data() {
        let mut data = dib(40, 1, 0, 0, &[3, 2, 1, 0]);
        data[14] = 24;
        assert_eq!(decode_dib(&data).unwrap().into_raw(), [1, 2, 3, 255]);
        assert!(decode_dib(&dib(124, 2, 3, 0, &[0; 4])).is_none());
        assert!(decode_dib(&dib(124, i32::MIN, 3, 0, &[0; 4])).is_none());
        assert!(decode_dib(&dib(124, 0, 3, 0, &[0; 4])).is_none());
        assert!(decode_dib(&[]).is_none());
        assert!(decode(b"not an image").is_none());
    }

    #[test]
    fn file_lists_round_trip() {
        let path = Path::new(r"C:\Bilder\Café 😀.png");
        let data = drop_files(path);
        assert_eq!(data[..4], [20, 0, 0, 0]);
        assert_eq!(data[data.len() - 4..], [0; 4]);
        assert_eq!(first_dropped(&data).unwrap(), path);
        let mut narrow = vec![0; 20];
        narrow[0] = 20;
        narrow.extend_from_slice(b"C:\\a.png\0C:\\b.png\0\0");
        assert_eq!(first_dropped(&narrow).unwrap(), Path::new(r"C:\a.png"));
        assert!(first_dropped(&[20, 0, 0, 0]).is_none());
        assert!(first_dropped(&[0xff; 40]).is_none());
    }

    #[test]
    fn paths_and_links_suit_the_shell() {
        let plain = |path: &str| shell_path(Path::new(path)).unwrap();
        assert_eq!(plain(r"\\?\C:\a\b.png"), Path::new(r"C:\a\b.png"));
        assert_eq!(plain(r"\\?\UNC\srv\s\b.png"), Path::new(r"\\srv\s\b.png"));
        assert_eq!(plain(r"C:\a\b.png"), Path::new(r"C:\a\b.png"));
        assert!(plain("b.png").is_absolute());

        let link = text_bytes("file:///C:/a%20b.png");
        assert_eq!(linked_file(&link, true).unwrap(), Path::new(r"C:\a b.png"));
        assert_eq!(
            linked_file(b"file:///C:/x.png\0junk", false).unwrap(),
            Path::new(r"C:\x.png")
        );
        assert!(linked_file(b"https://example.com/x.png\0", false).is_none());
    }

    #[test]
    fn text_is_terminated() {
        assert_eq!(text_bytes("é"), [0xe9, 0, 0, 0]);
        assert_eq!(wide_text(&text_bytes("a\r\nb😀")), "a\r\nb😀");
        assert_eq!(wide_text(&[b'x', 0, 0, 0, b'y', 0]), "x");
    }

    #[test]
    fn copying_a_missing_file_fails_before_the_clipboard() {
        let folder = tempfile::tempdir().unwrap();
        assert!(copy_file(&folder.path().join("missing.gif")).is_err());
    }
}
