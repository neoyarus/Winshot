//! Click rings, shortcut labels and the webcam bubble, drawn into the video.

use crate::{
    clock::SECOND,
    config::{Region, WebcamShape},
    input::Event,
    pixels::{Bitmap, Patch},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};
use windows::Win32::{Foundation::RECT, Graphics::Gdi::*};
use windows::core::w;
use winshot_resources::tr;

const RING: i64 = 3 * SECOND / 10;
const LABEL_HOLD: i64 = 3 * SECOND / 2;
/// The label fades over two thirds of a second.
const LABEL_FADE: i64 = 2 * SECOND / 3;

/// What is drawn over the recording at any moment. Positions are pixels in the video.
pub struct Effects {
    width: usize,
    height: usize,
    /// Physical pixels per 1/96 inch.
    scale: f32,
    rings: Vec<(i64, i32, i32)>,
    label: Option<(i64, Patch, bool)>,
    label_revision: u64,
    camera: Option<Patch>,
    camera_frames: u64,
}

impl Effects {
    pub fn new(width: usize, height: usize, scale: f32) -> Self {
        Self {
            width,
            height,
            scale,
            rings: Vec::new(),
            label: None,
            label_revision: 0,
            camera: None,
            camera_frames: 0,
        }
    }

    pub fn click(&mut self, time: i64, x: i32, y: i32) {
        self.rings.retain(|ring| time - ring.0 < RING);
        if self.rings.len() < 16 {
            self.rings.push((time, x, y));
        }
    }

    pub fn keystroke(&mut self, time: i64, event: &Event, show_all: bool) -> bool {
        match event {
            Event::Key { modifiers, text } if show_all || modifiers.shortcut() => {
                let text = if text == "Space" {
                    tr("Space")
                } else if text.encode_utf16().count() == 1 {
                    let upper = text.to_uppercase();
                    if upper.encode_utf16().count() == 1 {
                        upper
                    } else {
                        text.clone()
                    }
                } else {
                    text.clone()
                };
                self.set_label(time, &modifiers.label(&text, " "), false);
                true
            }
            Event::Modifiers(modifiers) if show_all => {
                if self.label.as_ref().is_some_and(|(_, _, held)| !held)
                    && self.label_opacity(time) >= 0.1
                {
                    return false;
                }
                self.set_label(time, &modifiers.label("", " "), true);
                true
            }
            _ => false,
        }
    }

    fn set_label(&mut self, time: i64, label: &str, held: bool) {
        self.label_revision += 1;
        if label.is_empty() {
            self.label = None;
            return;
        }
        let limit = self.width.saturating_sub(16).max(16);
        let mut image = pill(label, self.scale);
        if image.width > limit {
            image = pill(label, self.scale * limit as f32 / image.width as f32);
        }
        let bottom = (40.0 * self.scale) as i32;
        let patch = Patch {
            x: (self.width as i32 - image.width as i32) / 2,
            y: (self.height as i32 - bottom - image.height as i32).max(0),
            image: Arc::new(image),
            opacity: 1.0,
        };
        self.label = Some((time, patch, held));
    }

    /// Shows a camera picture that [`bubble`] already shaped. `None` removes it.
    pub fn camera(&mut self, picture: Option<(Region, Bitmap)>) {
        self.camera_frames += 1;
        self.camera = picture.map(|(frame, image)| Patch {
            x: frame.x,
            y: frame.y,
            image: Arc::new(image),
            opacity: 1.0,
        });
    }

    fn label_opacity(&self, time: i64) -> f32 {
        match self.label {
            None => 0.0,
            Some((_, _, true)) => 1.0,
            Some((start, _, false)) => {
                let fading = time - start - LABEL_HOLD;
                (1.0 - fading as f32 / LABEL_FADE as f32).clamp(0.0, 1.0)
            }
        }
    }

    /// Changes whenever the drawing changes, and is 0 when there is nothing to draw.
    pub fn signature(&self, time: i64) -> u64 {
        let rings: Vec<_> = self
            .rings
            .iter()
            .filter(|ring| time - ring.0 < RING)
            // Rings move all the time, so the moment itself is part of the picture.
            .map(|ring| (ring, time))
            .collect();
        let opacity = (self.label_opacity(time) * 255.0) as u8;
        if rings.is_empty() && opacity == 0 && self.camera.is_none() {
            return 0;
        }
        let mut hash = DefaultHasher::new();
        rings.hash(&mut hash);
        opacity.hash(&mut hash);
        if opacity > 0 {
            self.label_revision.hash(&mut hash);
        }
        self.camera_frames.hash(&mut hash);
        hash.finish() | 1
    }

    /// True while the drawing changes by itself.
    pub fn is_moving(&self, time: i64) -> bool {
        self.rings.iter().any(|ring| time - ring.0 < RING)
            || self
                .label
                .as_ref()
                .is_some_and(|(start, _, held)| !held && time - start < LABEL_HOLD + LABEL_FADE)
    }

    pub fn patches(&self, time: i64) -> Vec<Patch> {
        let mut patches: Vec<Patch> = self.camera.iter().cloned().collect();
        for &(start, x, y) in &self.rings {
            if (0..RING).contains(&(time - start)) {
                let age = (time - start) as f32 / SECOND as f32;
                patches.push(ring(x, y, age, self.scale));
            }
        }
        let opacity = self.label_opacity(time);
        if let Some((_, patch, _)) = &self.label
            && opacity > 0.0
        {
            patches.push(Patch {
                opacity,
                ..patch.clone()
            });
        }
        patches
    }
}

/// A growing, fading yellow disc with a stronger edge. `age` is in seconds.
fn ring(x: i32, y: i32, age: f32, scale: f32) -> Patch {
    let fade = (1.0 - age / 0.3).clamp(0.0, 1.0);
    let radius = (18.0 + age * 60.0) * scale;
    let half = radius.ceil() as i32 + 1;
    let side = half as usize * 2;
    let mut data = Vec::with_capacity(side * side * 4);
    for py in 0..side {
        for px in 0..side {
            let dx = px as f32 + 0.5 - half as f32;
            let dy = py as f32 + 0.5 - half as f32;
            let distance = dx.hypot(dy);
            let inside = |r: f32| (r - distance + 0.5).clamp(0.0, 1.0);
            let edge = inside(radius - scale) - inside(radius - 3.0 * scale);
            let fill = inside(radius) * 0.35 * fade;
            let alpha = fill + edge * 0.6 * fade * (1.0 - fill);
            let shade = |value: f32| (value * alpha + 0.5) as u8;
            data.extend([shade(10.0), shade(214.0), shade(255.0), shade(255.0)]);
        }
    }
    Patch {
        x: x - half,
        y: y - half,
        image: Arc::new(Bitmap {
            width: side,
            height: side,
            data,
        }),
        opacity: 1.0,
    }
}

/// How much of a pixel lies inside a rounded rectangle, 0 to 1. `inset` moves the edge inwards.
fn coverage(x: usize, y: usize, width: f32, height: f32, radius: f32, inset: f32) -> f32 {
    let half = (width / 2.0 - inset, height / 2.0 - inset);
    let radius = (radius - inset).clamp(0.0, half.0.min(half.1).max(0.0));
    let dx = (x as f32 + 0.5 - width / 2.0).abs() - half.0 + radius;
    let dy = (y as f32 + 0.5 - height / 2.0).abs() - half.1 + radius;
    let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - outside).clamp(0.0, 1.0)
}

/// Cuts a square camera picture to shape and adds the white rim.
pub fn bubble(picture: &mut Bitmap, shape: WebcamShape) {
    let side = picture.width as f32;
    let radius = match shape {
        WebcamShape::Circle => side / 2.0,
        WebcamShape::RoundedRect => side / 5.0,
    };
    let row = picture.width * 4;
    for (y, line) in picture.data.chunks_exact_mut(row).enumerate() {
        for (x, p) in line.chunks_exact_mut(4).enumerate() {
            let mask = coverage(x, y, side, side, radius, 0.0);
            let rim = (mask - coverage(x, y, side, side, radius, 1.0)).max(0.0) * 0.5;
            for value in &mut p[..3] {
                let lit = f32::from(*value) * (1.0 - rim) + 255.0 * rim;
                *value = (lit * mask + 0.5) as u8;
            }
            p[3] = (255.0 * mask + 0.5) as u8;
        }
    }
}

/// White text on a dark rounded rectangle.
fn pill(label: &str, scale: f32) -> Bitmap {
    let (text_width, text_height, text) = text_mask(label, (28.0 * scale).max(6.0) as i32);
    let (pad_x, pad_y) = ((24.0 * scale) as usize, (14.0 * scale) as usize);
    let (width, height) = (text_width + pad_x * 2, text_height + pad_y * 2);
    let radius = 14.0 * scale;
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (w, h) = (width as f32, height as f32);
            let mask = coverage(x, y, w, h, radius, 0.0);
            let rim = (mask - coverage(x, y, w, h, radius, scale.max(1.0))).max(0.0) * 0.15;
            let ink = match (x.checked_sub(pad_x), y.checked_sub(pad_y)) {
                (Some(x), Some(y)) if x < text_width && y < text_height => {
                    f32::from(text[y * text_width + x]) / 255.0
                }
                _ => 0.0,
            };
            let white = rim.max(ink);
            let fill = coverage(x, y, w, h, radius, scale * 0.5);
            let alpha = white + 0.65 * fill * (1.0 - white);
            let white = (white * 255.0 + 0.5) as u8;
            data.extend([white, white, white, (alpha * 255.0 + 0.5) as u8]);
        }
    }
    Bitmap {
        width,
        height,
        data,
    }
}

/// Renders one line of text. Returns its size and how much ink each pixel has.
fn text_mask(text: &str, size: i32) -> (usize, usize, Vec<u8>) {
    let mut text: Vec<u16> = text.encode_utf16().collect();
    let format = DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        let mut area = RECT::default();
        DrawTextW(dc, &mut text, &mut area, format | DT_CALCRECT);
        let (width, height) = (area.right.clamp(1, 8192), area.bottom.clamp(1, 1024));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let count = (width * height) as usize;
        let mut ink = vec![0; count];
        if let Ok(bitmap) = bitmap {
            let old_bitmap = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, windows::Win32::Foundation::COLORREF(0xff_ffff));
            DrawTextW(dc, &mut text, &mut area, format);
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits as *const u8, count * 4);
            for (ink, p) in ink.iter_mut().zip(pixels.chunks_exact(4)) {
                *ink = p[1];
            }
            SelectObject(dc, old_bitmap);
            let _ = DeleteObject(bitmap.into());
        }
        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        (width as usize, height as usize, ink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(effects: &Effects, time: i64) -> Vec<u8> {
        let (w, h) = (effects.width, effects.height);
        let mut frame = [100, 100, 100, 255].repeat(w * h);
        for patch in effects.patches(time) {
            if let Some(area) = patch.area(w, h) {
                let start = (area.y * w + area.x) * 4;
                patch.blend(&mut frame[start..], w * 4, area);
            }
        }
        frame
    }

    #[test]
    fn rings_appear_and_fade() {
        let mut effects = Effects::new(200, 100, 1.0);
        assert_eq!(effects.signature(0), 0);
        effects.click(0, 50, 50);
        assert!(effects.is_moving(SECOND / 10));
        assert_ne!(effects.signature(1), effects.signature(SECOND / 10));
        let frame = draw(&effects, SECOND / 100);
        let p = &frame[(50 * 200 + 50) * 4..][..4];
        assert!(p[2] > p[1] && p[1] > 120 && p[0] < 80, "{p:?}");
        assert_eq!(&frame[..4], [100, 100, 100, 255]);
        assert_eq!(effects.signature(RING), 0);
        assert!(!effects.is_moving(RING) && effects.patches(RING).is_empty());
        // A click at the edge is cut off, not moved.
        effects.click(SECOND, 0, 0);
        assert_ne!(draw(&effects, SECOND)[0], 100);
    }

    #[test]
    fn labels_hold_then_fade() {
        let mut effects = Effects::new(640, 360, 1.5);
        effects.set_label(0, "Ctrl Shift S", false);
        let patch = &effects.patches(1)[0];
        assert!(patch.x > 0 && patch.x as usize + patch.image.width < 640);
        assert_eq!(patch.y as usize + patch.image.height, 300);
        // The text has solid white pixels.
        assert!(patch.image.data.chunks_exact(4).any(|p| p == [255; 4]));
        assert_eq!(effects.signature(1), effects.signature(SECOND));
        let fading = effects.patches(LABEL_HOLD + LABEL_FADE / 2)[0].opacity;
        assert!((fading - 0.5).abs() < 0.01);
        assert_eq!(effects.signature(LABEL_HOLD + LABEL_FADE), 0);

        let mut narrow = Effects::new(200, 100, 2.0);
        narrow.set_label(0, "Ctrl Alt Shift Page Down", false);
        assert!(narrow.patches(1)[0].image.width <= 200);
    }

    #[test]
    fn bubbles_are_cut_to_shape() {
        let picture = || Bitmap {
            width: 60,
            height: 60,
            data: [10, 20, 30, 255].repeat(3600),
        };
        let mut circle = picture();
        bubble(&mut circle, WebcamShape::Circle);
        assert_eq!(&circle.data[..4], [0; 4]);
        assert_eq!(&circle.data[(30 * 60 + 30) * 4..][..4], [10, 20, 30, 255]);
        let mut square = picture();
        bubble(&mut square, WebcamShape::RoundedRect);
        assert_eq!(&square.data[..4], [0; 4]);
        assert_eq!(square.data[(30 * 60) * 4 + 3], 255);
    }
}
