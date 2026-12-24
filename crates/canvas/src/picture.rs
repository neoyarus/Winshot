use std::sync::{Arc, OnceLock};

use image::RgbaImage;
use tiny_skia::{IntSize, Pixmap, PixmapRef};

/// A shared image with the forms the rasterizer needs, made once on demand.
///
/// Equality is identity, so comparing annotations stays cheap.
#[derive(Clone)]
pub struct Picture(Arc<Data>);

struct Data {
    image: RgbaImage,
    /// The original validated PNG, including its WPF pixel density, remains
    /// valid for as long as these immutable pixels are shared.
    original_png: Option<Box<[u8]>>,
    opaque: bool,
    /// Only made for images with transparency: opaque pixels are the same premultiplied.
    premultiplied: OnceLock<Option<Pixmap>>,
    /// Halved copies for drawing the image much smaller than it is.
    mips: OnceLock<Vec<Pixmap>>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}×{})", self.width(), self.height())
    }
}

impl From<RgbaImage> for Picture {
    fn from(image: RgbaImage) -> Self {
        Self::new(image, None)
    }
}

impl Picture {
    pub(crate) fn new(image: RgbaImage, original_png: Option<Box<[u8]>>) -> Self {
        let opaque = image.as_raw().chunks_exact(4).all(|p| p[3] == 255);
        Picture(Arc::new(Data { image, original_png, opaque, premultiplied: OnceLock::new(), mips: OnceLock::new() }))
    }
    pub(crate) fn original_png(&self) -> Option<&[u8]> {
        self.0.original_png.as_deref()
    }
    pub fn image(&self) -> &RgbaImage {
        &self.0.image
    }

    pub(crate) fn inverted(&self) -> Picture {
        let mut image = self.image().clone();
        for pixel in image.pixels_mut() {
            for c in &mut pixel.0[..3] {
                *c = 255 - *c;
            }
        }
        image.into()
    }
    pub fn width(&self) -> u32 {
        self.0.image.width()
    }
    pub fn height(&self) -> u32 {
        self.0.image.height()
    }
    pub fn is_opaque(&self) -> bool {
        self.0.opaque
    }

    /// Premultiplied pixels. `None` for an image without any pixels.
    pub(crate) fn pixels(&self) -> Option<PixmapRef<'_>> {
        if self.0.opaque {
            return PixmapRef::from_bytes(self.0.image.as_raw(), self.width(), self.height());
        }
        let made = self.0.premultiplied.get_or_init(|| premultiply(self.0.image.clone()));
        made.as_ref().map(Pixmap::as_ref)
    }

    /// Pixels at least as large as `scale` times the image, but not much larger.
    pub(crate) fn pixels_for(&self, scale: f32) -> Option<PixmapRef<'_>> {
        let full = self.pixels()?;
        let level = (1.0 / scale.max(1e-3)).log2().floor();
        if level < 1.0 {
            return Some(full);
        }
        let mips = self.0.mips.get_or_init(|| {
            let mut mips: Vec<Pixmap> = Vec::new();
            loop {
                let last = mips.last().map_or(full, Pixmap::as_ref);
                if last.width().max(last.height()) <= 32 {
                    return mips;
                }
                let Some(next) = halved(last) else { return mips };
                mips.push(next);
            }
        });
        Some(mips.get((level as usize).min(mips.len()).wrapping_sub(1)).map_or(full, Pixmap::as_ref))
    }
}

pub(crate) fn premultiply(image: RgbaImage) -> Option<Pixmap> {
    let size = IntSize::from_wh(image.width(), image.height())?;
    let mut raw = image.into_raw();
    for p in raw.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(raw, size)
}

pub(crate) fn demultiply(pixmap: Pixmap) -> RgbaImage {
    let (w, h) = (pixmap.width(), pixmap.height());
    let mut raw = pixmap.take();
    for p in raw.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(w, h, raw).expect("a pixmap has four bytes per pixel")
}

fn halved(src: PixmapRef<'_>) -> Option<Pixmap> {
    let (w, h) = ((src.width() / 2).max(1), (src.height() / 2).max(1));
    let mut out = Pixmap::new(w, h)?;
    let (data, stride) = (src.data(), src.width() as usize * 4);
    let (dx, dy) = (4 * usize::from(src.width() > 1), stride * usize::from(src.height() > 1));
    for (y, row) in out.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let i = y * 2 * stride * usize::from(dy > 0) + x * 2 * 4 * usize::from(dx > 0);
            for c in 0..4 {
                let sum = data[i + c] as u32
                    + data[i + dx + c] as u32
                    + data[i + dy + c] as u32
                    + data[i + dx + dy + c] as u32;
                p[c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    Some(out)
}
