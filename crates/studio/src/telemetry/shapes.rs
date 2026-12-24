//! Optional pointer artwork. MSTL carries logical sizes, while Windows saves
//! the new PNGs and hot spots in screen pixels. Normalize both here.

use crate::raster::{Image, Pixel};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{collections::HashMap, io::Cursor, sync::Arc};

const MAX_SIDE: u32 = 256;
const MAX_IMAGES: usize = 128;
const MAX_EVENTS: usize = 100_000;
const MAX_JSON: usize = 16 * 1024 * 1024;
const MAX_PNG: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct Sprite {
    pub(crate) image: Arc<Image>,
    pub(crate) hot: [f32; 2],
    pub(crate) size: [f32; 2],
}

impl Sprite {
    /// Furthest corner from the hotspot. The pointer can rotate as it moves.
    pub fn radius(&self) -> f64 {
        let [x, y] = self.hot;
        let [w, h] = self.size;
        f64::from(x.max(w - x).hypot(y.max(h - y)))
    }

    /// Premultiplied RGBA at a logical offset from the pointer position.
    pub fn sample(&self, x: f32, y: f32) -> Pixel {
        let (x, y) = (self.hot[0] + x, self.hot[1] + y);
        let [w, h] = self.size;
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return [0.; 4];
        }
        self.image
            .sample(x * self.image.w as f32 / w, y * self.image.h as f32 / h)
    }

    fn decode(
        png: &[u8],
        hot: [f32; 2],
        size: Option<[f32; 2]>,
        display_scale: f32,
    ) -> Option<Self> {
        if png.len() > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_PNG as u64);
        reader.limits(limits);
        let picture = reader.decode().ok()?.into_rgba8();
        let (w, h) = picture.dimensions();
        let size = size.unwrap_or([w as f32 / display_scale, h as f32 / display_scale]);
        // A damaged file must never turn the cursor into a full-screen overlay.
        for k in 0..2 {
            if !(0.5..=MAX_SIDE as f32).contains(&size[k]) || !(0.0..size[k]).contains(&hot[k]) {
                return None;
            }
        }
        let mut px = picture.into_raw();
        if px.chunks_exact(4).all(|p| p[3] == 0) {
            return None;
        }
        for p in px.chunks_exact_mut(4) {
            let a = u16::from(p[3]);
            for v in &mut p[..3] {
                *v = ((u16::from(*v) * a + 127) / 255) as u8;
            }
        }
        Some(Self {
            image: Arc::new(Image {
                w: w as usize,
                h: h as usize,
                px,
            }),
            size,
            hot,
        })
    }
}

#[derive(Debug, Default, PartialEq)]
struct Track {
    images: HashMap<u32, Sprite>,
    events: Vec<(f64, u32)>,
}

/// Immutable and shared between the editor, preview and export.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CursorImages(Arc<Track>);

impl CursorImages {
    pub fn at(&self, time: f64) -> Option<&Sprite> {
        let i = self
            .0
            .events
            .partition_point(|&(start, _)| start <= time)
            .checked_sub(1)?;
        self.0.images.get(&self.0.events[i].1)
    }

    pub fn from_recorder(bytes: &str, scale: f64) -> Option<Self> {
        if bytes.len() > MAX_JSON {
            return None;
        }
        #[derive(Deserialize)]
        struct Saved<'a> {
            #[serde(borrow)]
            images: Vec<Picture<'a>>,
            events: Vec<Change>,
        }
        #[derive(Deserialize)]
        struct Picture<'a> {
            hotspot: [u32; 2],
            png: &'a str,
        }
        #[derive(Deserialize)]
        struct Change {
            ms: u64,
            id: u32,
        }
        let saved: Saved<'_> = serde_json::from_str(bytes).ok()?;
        let mut builder = Builder::default();
        for (i, image) in saved.images.into_iter().take(MAX_IMAGES).enumerate() {
            if image.png.len() > MAX_PNG * 4 / 3 + 4 {
                continue;
            }
            if let Ok(bytes) = STANDARD.decode(image.png) {
                let hot = image.hotspot.map(|v| v as f32 / scale as f32);
                builder.image(i as u32 + 1, hot, None, scale as f32, &bytes);
            }
        }
        for event in saved.events.into_iter().take(MAX_EVENTS) {
            builder.change(event.ms as f64 / 1000., event.id);
        }
        Some(builder.finish())
    }
}

#[derive(Default)]
pub(super) struct Builder {
    track: Track,
    attempted: usize,
    pixels: usize,
}

impl Builder {
    pub fn image(
        &mut self,
        id: u32,
        hot: [f32; 2],
        size: Option<[f32; 2]>,
        scale: f32,
        png: &[u8],
    ) {
        if self.attempted >= MAX_IMAGES || id == 0 || self.track.images.contains_key(&id) {
            return;
        }
        self.attempted += 1;
        if let Some(image) = Sprite::decode(png, hot, size, scale) {
            let count = image.image.w * image.image.h;
            if self.pixels + count <= 2 * 1024 * 1024 {
                self.pixels += count;
                self.track.images.insert(id, image);
            }
        }
    }
    pub fn change(&mut self, time: f64, id: u32) {
        if !time.is_finite() || self.track.events.len() >= MAX_EVENTS {
            return;
        }
        let time = time.max(0.);
        if let Some((previous, last)) = self.track.events.last_mut() {
            if *previous >= time {
                *last = id;
                return;
            }
            if *last == id {
                return;
            }
        }
        self.track.events.push((time, id));
    }
    pub fn finish(self) -> CursorImages {
        if self.track.images.is_empty() || self.track.events.is_empty() {
            return Default::default();
        }
        CursorImages(Arc::new(self.track))
    }
}
