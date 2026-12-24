//! Record cursor changes only on the editable pointer track. No desktop
//! pixels enter the icon conversion. DrawIconEx paints two solid backgrounds
//! to recover opacity, including for classic monochrome Windows cursors.

use crate::{
    clock::SECOND,
    config::Region,
    sidecar::{CursorChange, CursorImage, CursorShapes, SidecarWriter},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageEncoder, codecs::png::PngEncoder};
use std::{collections::HashMap, mem::size_of, ptr::null_mut};
use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const MAX_SIDE: i32 = 256;
const MAX_KNOWN: usize = 128;
const MAX_EVENTS: usize = 100_000;
const MAX_IMAGES_BYTES: usize = 8 * 1024 * 1024;
const MAX_PIXELS: usize = 2 * 1024 * 1024;

pub(super) struct Sampler {
    area: Region,
    next: i64,
    handles: HashMap<usize, u32>,
    used: usize,
    pixels: usize,
}

impl Sampler {
    pub fn new(area: Region) -> Self {
        Self {
            area,
            next: 0,
            handles: HashMap::new(),
            used: 0,
            pixels: 0,
        }
    }

    pub fn poll(&mut self, now: i64, writer: &mut SidecarWriter) {
        if now < self.next || writer.shapes.events.len() >= MAX_EVENTS {
            return;
        }
        self.next = now.saturating_add(SECOND / 15);
        let Some(ms) = writer.media_ms(now) else {
            return;
        };
        let mut info = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut info) }.is_err()
            || info.flags.0 & CURSOR_SHOWING.0 == 0
            || info.hCursor.is_invalid()
            || !self.contains(info.ptScreenPos.x, info.ptScreenPos.y)
        {
            return;
        }
        let handle = info.hCursor.0 as usize;
        self.record(ms, handle, &mut writer.shapes, || {
            capture(HICON(info.hCursor.0))
        });
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        let area = self.area;
        x >= area.x
            && y >= area.y
            && x.abs_diff(area.x) < area.width
            && y.abs_diff(area.y) < area.height
    }

    fn record(
        &mut self,
        ms: u64,
        handle: usize,
        shapes: &mut CursorShapes,
        read: impl FnOnce() -> Option<(CursorImage, usize)>,
    ) {
        let id = if let Some(&id) = self.handles.get(&handle) {
            id
        } else if self.handles.len() >= MAX_KNOWN {
            0
        } else {
            let id = match read() {
                Some((image, n))
                    if self.used + image.png.len() <= MAX_IMAGES_BYTES
                        && self.pixels + n <= MAX_PIXELS =>
                {
                    self.used += image.png.len();
                    self.pixels += n;
                    shapes.images.push(image);
                    shapes.images.len() as u32
                }
                _ => 0,
            };
            self.handles.insert(handle, id);
            id
        };
        if let Some(last) = shapes.events.last_mut() {
            if last.id == id {
                return;
            }
            if last.ms >= ms {
                last.id = id;
                return;
            }
        } else if id == 0 {
            return;
        }
        shapes.events.push(CursorChange { ms, id });
    }
}

struct IconBitmaps(ICONINFO);
impl Drop for IconBitmaps {
    fn drop(&mut self) {
        for handle in [self.0.hbmColor, self.0.hbmMask] {
            if !handle.is_invalid() {
                unsafe {
                    let _ = DeleteObject(handle.into());
                }
            }
        }
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

fn capture(icon: HICON) -> Option<(CursorImage, usize)> {
    // GetIconInfo gives us two private bitmaps. The HCURSOR itself is shared
    // with the application showing it and must never be destroyed here.
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let saved = IconBitmaps(info);
    let mono = saved.0.hbmColor.is_invalid();
    let bitmap = if mono {
        saved.0.hbmMask
    } else {
        saved.0.hbmColor
    };
    let mut dims = BITMAP::default();
    let bytes = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(bitmap.into(), bytes, Some((&raw mut dims).cast())) } != bytes {
        return None;
    }
    // A monochrome icon's mask holds AND and XOR images one above the other.
    let w = dims.bmWidth;
    let h = if mono {
        dims.bmHeight / 2
    } else {
        dims.bmHeight
    };
    if !(1..=MAX_SIDE).contains(&w)
        || !(1..=MAX_SIDE).contains(&h)
        || info.xHotspot >= w as u32
        || info.yHotspot >= h as u32
    {
        return None;
    }
    let mut surface = Surface {
        dc: unsafe { CreateCompatibleDC(None) },
        bitmap: HBITMAP::default(),
        previous: HGDIOBJ::default(),
    };
    if surface.dc.is_invalid() {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h * 2,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let pixels = (w * h) as usize;
    let mut bits = null_mut();
    // This DIB is exactly two tightly packed BGRA images. Flush GDI before
    // reading either one. Surface keeps the backing storage alive throughout.
    let rgba = unsafe {
        surface.bitmap =
            CreateDIBSection(Some(surface.dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            return None;
        }
        surface.previous = SelectObject(surface.dc, surface.bitmap.into());
        if surface.previous.is_invalid() {
            return None;
        }
        let data = bits.cast::<u8>();
        data.write_bytes(0, pixels * 4);
        data.add(pixels * 4).write_bytes(255, pixels * 4);
        DrawIconEx(surface.dc, 0, 0, icon, w, h, 0, None, DI_NORMAL).ok()?;
        DrawIconEx(surface.dc, 0, h, icon, w, h, 0, None, DI_NORMAL).ok()?;
        if !GdiFlush().as_bool() {
            return None;
        }
        let (black, white) = std::slice::from_raw_parts(data, pixels * 8).split_at(pixels * 4);
        extract(black, white)
    };
    if rgba.chunks_exact(4).all(|p| p[3] == 0) {
        return None;
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some((
        CursorImage {
            hotspot: [info.xHotspot, info.yHotspot],
            png: STANDARD.encode(png),
        },
        pixels,
    ))
}

fn extract(black: &[u8], white: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(black.len());
    for (b, w) in black.chunks_exact(4).zip(white.chunks_exact(4)) {
        let a = 255 - w[1].saturating_sub(b[1]);
        let straight =
            |v: u8| ((u32::from(v) * 255 + u32::from(a) / 2) / u32::from(a.max(1))).min(255) as u8;
        out.extend([straight(b[2]), straight(b[1]), straight(b[0]), a]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_results_recover_transparency_and_opaque_monochrome() {
        let black = [0, 0, 0, 255, 0, 0, 0, 0, 128, 32, 0, 0];
        let white = [255, 255, 255, 0, 0, 0, 0, 255, 255, 159, 127, 0];
        assert_eq!(
            extract(&black, &white),
            [0, 0, 0, 0, 0, 0, 0, 255, 0, 64, 255, 128]
        );
    }

    #[test]
    fn shape_changes_are_bounded_and_duplicate_handles_cost_no_read() {
        let mut sampler = Sampler::new(Region {
            x: -100,
            y: 20,
            width: 200,
            height: 80,
        });
        assert!(sampler.contains(-100, 20) && sampler.contains(99, 99));
        assert!(!sampler.contains(100, 99) && !sampler.contains(-100, 100));
        let mut shapes = CursorShapes::default();
        let icon = || {
            Some((
                CursorImage {
                    hotspot: [1, 1],
                    png: "color".into(),
                },
                1024,
            ))
        };
        sampler.record(200, 8, &mut shapes, icon);
        sampler.record(220, 8, &mut shapes, || panic!());
        sampler.record(250, 10, &mut shapes, || None);
        sampler.record(370, 8, &mut shapes, || panic!());
        sampler.record(370, 11, &mut shapes, icon);
        assert_eq!(shapes.images.len(), 2);
        assert_eq!(
            shapes.events,
            [
                CursorChange { ms: 200, id: 1 },
                CursorChange { ms: 250, id: 0 },
                CursorChange { ms: 370, id: 2 }
            ]
        );
        sampler.pixels = MAX_PIXELS;
        sampler.record(450, 12, &mut shapes, icon);
        assert_eq!(shapes.images.len(), 2);
        assert_eq!(shapes.events.last().unwrap().id, 0);
    }

    #[test]
    fn stock_pointer_uses_an_independent_dib_and_preserves_its_hotspot() {
        // Load a system resource directly. No active desktop or input is sampled.
        let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap();
        let (image, n) = capture(HICON(arrow.0)).unwrap();
        let png = STANDARD.decode(image.png).unwrap();
        let rgba = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!((rgba.width() * rgba.height()) as usize, n);
        assert!(image.hotspot[0] < rgba.width() && image.hotspot[1] < rgba.height());
        assert!(rgba.pixels().any(|p| p[3] == 0));
        assert!(rgba.pixels().any(|p| p[3] > 200));
    }
}
