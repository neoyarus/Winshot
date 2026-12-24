//! Text layout and drawing with DirectWrite and Direct2D, so letters and color emoji look as they do in Windows.

use std::ops::Range;
use std::{cell::RefCell, collections::HashSet, rc::Rc};

use tiny_skia::{PixmapPaint, PixmapRef, Transform};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, ID2D1SimplifiedGeometrySink,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_core::{BOOL, HSTRING, IUnknown, Interface, Ref, Result, implement, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::color::Color;
use crate::geom::{Pt, Rect, pt};
use crate::model::{Picture, RichText, TextAlign, TextRun, TextStyle};
use crate::picture::demultiply;
use crate::raster::Surface;

const EMOJI_FONT: &str = "Segoe UI Emoji";

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct Engine {
    write: IDWriteFactory,
    draw: ID2D1Factory,
    imaging: IWICImagingFactory,
    families: Vec<String>,
    known: HashSet<String>,
    system: &'static str,
    mono: &'static str,
    // Must outlive the COM interfaces declared above.
    _apartment: Apartment,
}

impl Engine {
    fn new() -> Result<Engine> {
        unsafe {
            // Apartment threaded, because the window library asks for the same on the main thread.
            // It fails when the thread already chose another model, which is as good.
            let apartment = Apartment(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut collection = None;
            write.GetSystemFontCollection(&mut collection, false)?;
            let mut families = Vec::new();
            if let Some(fonts) = collection {
                for i in 0..fonts.GetFontFamilyCount() {
                    families.extend(fonts.GetFontFamily(i).and_then(|f| family_name(&f)).ok());
                }
            }
            families.sort_by_key(|f| f.to_lowercase());
            families.dedup();
            let known: HashSet<String> = families.iter().map(|f| f.to_lowercase()).collect();
            let pick =
                |names: [&'static str; 2]| if known.contains(&names[0].to_lowercase()) { names[0] } else { names[1] };
            Ok(Engine {
                _apartment: apartment,
                system: pick(["Segoe UI Variable Text", "Segoe UI"]),
                mono: pick(["Cascadia Mono", "Consolas"]),
                write,
                draw: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                imaging: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                families,
                known,
            })
        }
    }

    fn font<'a>(&self, name: Option<&'a str>) -> &'a str {
        name.filter(|n| self.known.contains(&n.to_lowercase())).unwrap_or(self.system)
    }
}

thread_local!(static ENGINE: RefCell<Option<Rc<Engine>>> = const {RefCell::new(None)});

fn with_engine<R>(f: impl FnOnce(&Engine) -> R) -> R {
    let engine = ENGINE.with(|cell| {
        cell.borrow_mut()
            .get_or_insert_with(|| Rc::new(Engine::new().expect("DirectWrite, Direct2D and WIC are part of Windows")))
            .clone()
    });
    f(&engine)
}

/// Release this thread's Direct2D device before leaving the UI session.
/// At process detach, Windows may have already stopped WARP worker threads,
/// making it too late for the renderer's thread-local destructor to run.
pub fn release_thread_resources() {
    ENGINE.with(|cell| drop(cell.take()));
}

unsafe fn family_name(family: &IDWriteFontFamily) -> Result<String> {
    unsafe {
        let names = family.GetFamilyNames()?;
        let (mut index, mut exists) = (0, BOOL(0));
        names.FindLocaleName(w!("en-us"), &mut index, &mut exists)?;
        let index = if exists.as_bool() { index } else { 0 };
        let mut buffer = vec![0u16; names.GetStringLength(index)? as usize + 1];
        names.GetString(index, &mut buffer)?;
        Ok(String::from_utf16_lossy(&buffer[..buffer.len() - 1]))
    }
}

/// The installed font families, in alphabetical order.
pub fn font_families() -> Vec<String> {
    with_engine(|e| e.families.clone())
}

/// True when the emoji font has a glyph for `c`.
pub(crate) fn emoji_font_has(chars: impl Iterator<Item = char>) -> Vec<bool> {
    with_engine(|e| unsafe {
        let font = || -> Result<IDWriteFont> {
            let mut fonts = None;
            e.write.GetSystemFontCollection(&mut fonts, false)?;
            let fonts = fonts.ok_or_else(windows_core::Error::empty)?;
            let (mut index, mut exists) = (0, BOOL(0));
            fonts.FindFamilyName(&HSTRING::from(EMOJI_FONT), &mut index, &mut exists)?;
            fonts.GetFontFamily(index)?.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )
        }();
        chars.map(|c| font.as_ref().is_ok_and(|f| f.HasCharacter(c as u32).is_ok_and(BOOL::as_bool))).collect()
    })
}

/// Laid out text. Positions into it count UTF-16 units, as DirectWrite does.
pub(crate) struct Layout {
    layout: IDWriteTextLayout,
    ink: Color,
    inks: Vec<(DWRITE_TEXT_RANGE, Color)>,
    font_size: f64,
}

pub(crate) struct Line {
    pub start: usize,
    /// Length without the line break, and with it.
    pub text: usize,
    pub total: usize,
}

impl Layout {
    /// Lays out styled text, wrapped at `width`. Runs without a size or color take the given ones.
    pub fn new(rich: &RichText, width: f64, font_size: f64, color: Color) -> Layout {
        Layout::build(rich, Some(width), font_size, color, 400)
    }

    /// Lays out styled text that only breaks at its line breaks.
    pub fn unwrapped(rich: &RichText, font_size: f64) -> Layout {
        Layout::build(rich, None, font_size, Color::BLACK, 400)
    }

    /// One line of interface text.
    pub fn label(content: &str, font_size: f64, color: Color, weight: i32, mono: bool) -> Layout {
        let font = with_engine(|e| mono.then_some(e.mono));
        let style = TextStyle { font_family: font.map(Into::into), ..TextStyle::default() };
        Layout::build(&RichText::plain(content, style, TextAlign::Left), None, font_size, color, weight)
    }

    pub fn wrapped(content: &str, width: f64, font_size: f64, color: Color, weight: i32) -> Layout {
        let rich = RichText::plain(content, TextStyle::default(), TextAlign::Left);
        Layout::build(&rich, Some(width), font_size, color, weight)
    }

    fn build(rich: &RichText, width: Option<f64>, font_size: f64, color: Color, weight: i32) -> Layout {
        let font_size = if font_size.is_finite() { font_size.clamp(1.0, 4096.0) } else { 20.0 };
        with_engine(|e| unsafe {
            let make = || -> Result<Layout> {
                let format = e.write.CreateTextFormat(
                    &HSTRING::from(e.system),
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size as f32,
                    w!("en-us"),
                )?;
                format.SetTextAlignment(match rich.align {
                    TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                    TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    TextAlign::Justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED,
                })?;
                if width.is_none() {
                    format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                }
                let units: Vec<u16> = rich.runs.iter().flat_map(|r| r.text.encode_utf16()).collect();
                let limit = width.map_or(0.0, |w| w.max(1.0) as f32);
                let layout = e.write.CreateTextLayout(&units, &format, limit, f32::MAX)?;
                let mut inks = Vec::new();
                let mut at = 0;
                for TextRun { text, style } in &rich.runs {
                    let range = DWRITE_TEXT_RANGE { startPosition: at, length: text.encode_utf16().count() as u32 };
                    at += range.length;
                    if range.length == 0 {
                        continue;
                    }
                    if let Some(name) = style.font_family.as_deref() {
                        layout.SetFontFamilyName(&HSTRING::from(e.font(Some(name))), range)?;
                    }
                    if let Some(size) = style.font_size.filter(|s| s.is_finite()) {
                        layout.SetFontSize(size.clamp(1.0, 4096.0) as f32, range)?;
                    }
                    if style.bold {
                        layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range)?;
                    }
                    if style.italic {
                        layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                    }
                    layout.SetUnderline(style.underline, range)?;
                    layout.SetStrikethrough(style.strikethrough, range)?;
                    inks.extend(style.color.map(|c| (range, c)));
                }
                Ok(Layout { layout, ink: color, inks, font_size })
            };
            make().expect("DirectWrite lays out any text")
        })
    }

    /// Width with trailing spaces, and height.
    pub fn size(&self) -> (f64, f64) {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        (m.widthIncludingTrailingWhitespace as f64, m.height as f64)
    }

    /// Draws with the top left corner at `origin`, with an optional stroke behind the letters.
    pub fn draw(&self, s: &mut Surface, origin: Pt, stroke: Option<(Color, f64)>) {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        // Italic letters and accents reach past the measured box.
        let reach = self.font_size * 0.5 + stroke.map_or(0.0, |(_, w)| w) + 2.0;
        let area = Rect::new(origin.x + m.left as f64, origin.y + m.top as f64, m.width as f64, m.height as f64);
        let Some((x, y, w, h)) = s.device_box(area.expand(reach)) else { return };
        let t = s.transform.pre_translate(origin.x as f32, origin.y as f32).post_translate(-x as f32, -y as f32);
        let pixels = with_engine(|e| unsafe { self.rasterize(e, w, h, t, stroke) });
        // Text is decoration on top of an intact image, so a failed device only leaves it out.
        if let Ok(pixels) = pixels
            && let Some(layer) = PixmapRef::from_bytes(&pixels, w, h)
        {
            s.pixmap.draw_pixmap(x, y, layer, &PixmapPaint::default(), Transform::identity(), None);
        }
    }

    unsafe fn rasterize(
        &self,
        e: &Engine,
        w: u32,
        h: u32,
        t: Transform,
        stroke: Option<(Color, f64)>,
    ) -> Result<Vec<u8>> {
        unsafe {
            let bitmap = e.imaging.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let target = e.draw.CreateWicBitmapRenderTarget(&bitmap, &properties)?;
            let brush = |c: Color| {
                let [r, g, b, a] = c.components().map(|v| v as f32);
                target.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)
            };
            for (range, color) in &self.inks {
                self.layout.SetDrawingEffect(&brush(*color)?, *range)?;
            }
            target.BeginDraw();
            target.Clear(None);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.SetTransform(&Matrix3x2 { M11: t.sx, M12: t.ky, M21: t.kx, M22: t.sy, M31: t.tx, M32: t.ty });
            if let Some((color, width)) = stroke {
                let round = D2D1_STROKE_STYLE_PROPERTIES { lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
                let renderer: IDWriteTextRenderer = OutlineRenderer {
                    factory: e.draw.clone(),
                    target: target.clone(),
                    brush: brush(color)?,
                    style: e.draw.CreateStrokeStyle(&round, None)?,
                    width: width as f32,
                }
                .into();
                self.layout.Draw(None, &renderer, 0.0, 0.0)?;
            }
            target.DrawTextLayout(
                Vector2 { X: 0.0, Y: 0.0 },
                &self.layout,
                &brush(self.ink)?,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_NO_SNAP,
            );
            target.EndDraw(None, None)?;
            let mut pixels = vec![0u8; w as usize * h as usize * 4];
            bitmap.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            Ok(pixels)
        }
    }

    /// The caret before UTF-16 position `at`: its top, and its height.
    pub fn caret(&self, at: usize) -> (Pt, f64) {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        let _ = unsafe { self.layout.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut m) };
        (pt(x as f64, y as f64), m.height as f64)
    }

    /// The UTF-16 position nearest to a point.
    pub fn position_at(&self, p: Pt) -> usize {
        let (mut trailing, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        let _ = unsafe { self.layout.HitTestPoint(p.x as f32, p.y as f32, &mut trailing, &mut inside, &mut m) };
        (m.textPosition + if trailing.as_bool() { m.length } else { 0 }) as usize
    }

    /// The boxes covering a range of text.
    pub fn range_boxes(&self, range: Range<usize>) -> Vec<Rect> {
        if range.is_empty() {
            return Vec::new();
        }
        let (start, length) = (range.start as u32, range.len() as u32);
        let mut count = 0;
        unsafe {
            let _ = self.layout.HitTestTextRange(start, length, 0.0, 0.0, None, &mut count);
            let mut boxes = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
            let _ = self.layout.HitTestTextRange(start, length, 0.0, 0.0, Some(&mut boxes), &mut count);
            boxes.iter().map(|m| Rect::new(m.left as f64, m.top as f64, m.width as f64, m.height as f64)).collect()
        }
    }

    /// The lengths of the characters as a reader sees them, in UTF-16 units.
    pub fn clusters(&self) -> Vec<usize> {
        let mut count = 0;
        unsafe {
            let _ = self.layout.GetClusterMetrics(None, &mut count);
            let mut clusters = vec![DWRITE_CLUSTER_METRICS::default(); count as usize];
            let _ = self.layout.GetClusterMetrics(Some(&mut clusters), &mut count);
            clusters.iter().map(|c| c.length as usize).collect()
        }
    }

    pub fn lines(&self) -> Vec<Line> {
        let mut count = 0;
        let mut lines;
        unsafe {
            let _ = self.layout.GetLineMetrics(None, &mut count);
            lines = vec![DWRITE_LINE_METRICS::default(); count as usize];
            let _ = self.layout.GetLineMetrics(Some(&mut lines), &mut count);
        }
        let mut start = 0;
        lines
            .iter()
            .map(|l| {
                let line = Line { start, text: (l.length - l.newlineLength) as usize, total: l.length as usize };
                start += line.total;
                line
            })
            .collect()
    }
}

/// Strokes glyph outlines.
#[implement(IDWriteTextRenderer)]
struct OutlineRenderer {
    factory: ID2D1Factory,
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    style: ID2D1StrokeStyle,
    width: f32,
}

impl OutlineRenderer_Impl {
    fn bar(&self, x: f32, y: f32, width: f32, offset: f32, thickness: f32) -> Result<()> {
        let rect = D2D_RECT_F { left: x, top: y + offset, right: x + width, bottom: y + offset + thickness };
        unsafe { self.target.DrawRectangle(&rect, &self.brush, self.width, &self.style) };
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IDWritePixelSnapping_Impl for OutlineRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> {
        Ok(true.into())
    }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe { *transform = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> {
        Ok(1.0)
    }
}

#[allow(non_snake_case)]
impl IDWriteTextRenderer_Impl for OutlineRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const core::ffi::c_void,
        x: f32,
        y: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        unsafe {
            let run = &*run;
            let Some(face) = &*run.fontFace else { return Ok(()) };
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            face.GetGlyphRunOutline(
                run.fontEmSize,
                run.glyphIndices,
                (!run.glyphAdvances.is_null()).then_some(run.glyphAdvances),
                (!run.glyphOffsets.is_null()).then_some(run.glyphOffsets),
                run.glyphCount,
                run.isSideways.as_bool(),
                run.bidiLevel % 2 == 1,
                &sink.cast::<ID2D1SimplifiedGeometrySink>()?,
            )?;
            sink.Close()?;
            let place = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y };
            let placed = self.factory.CreateTransformedGeometry(&path, &place)?;
            self.target.DrawGeometry(&placed, &self.brush, self.width, &self.style);
        }
        Ok(())
    }
    fn DrawUnderline(
        &self,
        _: *const core::ffi::c_void,
        x: f32,
        y: f32,
        u: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        let u = unsafe { &*u };
        self.bar(x, y, u.width, u.offset, u.thickness)
    }
    fn DrawStrikethrough(
        &self,
        _: *const core::ffi::c_void,
        x: f32,
        y: f32,
        s: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        let s = unsafe { &*s };
        self.bar(x, y, s.width, s.offset, s.thickness)
    }
    fn DrawInlineObject(
        &self,
        _: *const core::ffi::c_void,
        _: f32,
        _: f32,
        _: Ref<IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

/// A square picture of an emoji (or any short text), `pixels` wide.
pub(crate) fn emoji_picture(emoji: &str, pixels: u32) -> Picture {
    let size = pixels.max(1);
    let style = TextStyle { font_family: Some(EMOJI_FONT.into()), ..TextStyle::default() };
    let rich = RichText::plain(emoji, style, TextAlign::Left);
    let layout = Layout::build(&rich, None, size as f64 * 0.85 * 0.88, Color::BLACK, 400);
    let mut s = Surface::new(size, size, Transform::identity()).expect("the size is not zero");
    let (w, h) = layout.size();
    layout.draw(&mut s, pt((size as f64 - w) / 2.0, (size as f64 - h) / 2.0), None);
    demultiply(s.pixmap).into()
}

/// A line of text in the given font as an image, for font lists.
pub(crate) fn font_sample(name: &str, family: Option<&str>, size: f64, color: Color, scale: f64) -> Picture {
    let style = TextStyle { font_family: family.map(Into::into), ..TextStyle::default() };
    let layout = Layout::build(&RichText::plain(name, style, TextAlign::Left), None, size, color, 400);
    let (w, h) = layout.size();
    let to_px = |v: f64| (v * scale).ceil().max(1.0) as u32;
    let mut s = Surface::new(to_px(w + 4.0), to_px(h), Transform::from_scale(scale as f32, scale as f32))
        .expect("the size is not zero");
    layout.draw(&mut s, pt(1.0, 0.0), None);
    demultiply(s.pixmap).into()
}
