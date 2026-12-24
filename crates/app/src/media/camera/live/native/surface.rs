//! A reusable, top-down, premultiplied BGRA surface for UpdateLayeredWindow.
use super::{Grip, Region, WebcamPreviewFrame, check};
use anyhow::{Result, ensure};
use std::{mem::size_of, ptr::null_mut, slice};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

pub(super) struct Dib {
    pub(super) side: usize,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl Dib {
    pub(super) fn new(side: usize) -> Result<Self> {
        ensure!((2..=4096).contains(&side), "Invalid webcam window size");
        unsafe {
            let mut surface = Self {
                side,
                dc: CreateCompatibleDC(null_mut()),
                bitmap: null_mut(),
                old: null_mut(),
                bits: null_mut(),
            };
            check(
                !surface.dc.is_null(),
                "Could not create a webcam drawing context",
            )?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: side as i32,
                    biHeight: -(side as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            surface.bitmap =
                CreateDIBSection(surface.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            check(
                !surface.bitmap.is_null() && !bits.is_null(),
                "Could not allocate a webcam image",
            )?;
            surface.bits = bits.cast();
            surface.old = SelectObject(surface.dc, surface.bitmap);
            check(!surface.old.is_null(), "Could not select the webcam image")?;
            Ok(surface)
        }
    }

    pub(super) fn present(
        &mut self,
        hwnd: HWND,
        screen: Region,
        image: &WebcamPreviewFrame,
        grip: Option<Grip>,
    ) -> Result<()> {
        let destination = POINT {
            x: screen.x,
            y: screen.y,
        };
        let size = SIZE {
            cx: self.side as i32,
            cy: self.side as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            // A 32-bit DIB always has exactly four bytes per pixel and no
            // row padding. Finish any batched GDI use before direct writes.
            GdiFlush();
            let pixels = slice::from_raw_parts_mut(self.bits, self.side * self.side * 4);
            paint(image, self.side, pixels, grip)?;
            check(
                UpdateLayeredWindow(
                    hwnd,
                    null_mut(),
                    &destination,
                    &size,
                    self.dc,
                    &POINT::default(),
                    0,
                    &blend,
                    ULW_ALPHA,
                ) != 0,
                "Could not present the webcam image",
            )
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

fn paint(
    image: &WebcamPreviewFrame,
    side: usize,
    pixels: &mut [u8],
    grip: Option<Grip>,
) -> Result<()> {
    ensure!(
        (2..=4096).contains(&image.side)
            && image.rgba.len() == image.side * image.side * 4
            && (2..=4096).contains(&side)
            && pixels.len() == side * side * 4,
        "Invalid webcam preview dimensions"
    );
    // Scale the latest frame immediately during a resize, or when the
    // camera delivers a smaller preview for a large high-DPI bubble.
    if image.side == side {
        pixels.copy_from_slice(&image.rgba);
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    } else {
        let source = image.rgba.as_chunks::<4>().0;
        let sample = |p: usize| ((2 * p + 1) * image.side) / (2 * side);
        let columns: Vec<_> = (0..side).map(sample).collect();
        for (y, row) in pixels
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut(side)
            .enumerate()
        {
            let base = sample(y) * image.side;
            for (dst, &x) in row.iter_mut().zip(&columns) {
                let [r, g, b, a] = source[base + x];
                *dst = [b, g, r, a];
            }
        }
    }
    if let Some(grip) = grip {
        draw_grip(pixels, side, grip);
    }
    Ok(())
}

// Draw only into the existing alpha mask. The recording never sees the
// interaction handle, even while the same frame is being used by the encoder.
fn draw_grip(pixels: &mut [u8], side: usize, grip: Grip) {
    let radius = 6. * grip.scale;
    let extent = radius + grip.scale + 1.;
    let range = |c: f32| (c - extent).floor() as usize..side.min((c + extent).ceil() as usize);
    for y in range(grip.center.y) {
        for x in range(grip.center.x) {
            let distance = (x as f32 + 0.5 - grip.center.x).hypot(y as f32 + 0.5 - grip.center.y);
            let fill = (radius + 0.5 - distance).clamp(0., 1.);
            let edge = (radius + grip.scale + 0.5 - distance).clamp(0., 1.) * 0.35;
            let offset = (y * side + x) * 4;
            let alpha = pixels[offset + 3] as f32;
            for c in &mut pixels[offset..offset + 3] {
                *c = (alpha * fill + *c as f32 * (1. - edge) * (1. - fill)).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_preserves_premultiplication_and_never_writes_to_the_encoder_frame() {
        let original = vec![0, 0, 0, 0, 30, 20, 10, 64, 170, 55, 90, 240, 7, 9, 11, 255];
        let image = WebcamPreviewFrame {
            side: 2,
            rgba: original.clone(),
        };
        let mut pixels = [0_u8; 16];
        paint(&image, 2, &mut pixels, None).unwrap();
        assert_eq!(
            pixels,
            [0, 0, 0, 0, 10, 20, 30, 64, 90, 55, 170, 240, 11, 9, 7, 255]
        );
        let mut enlarged = vec![0; 64 * 64 * 4];
        let grip = Grip {
            center: egui::pos2(52., 52.),
            direction: egui::Vec2::splat(1.),
            scale: 1.,
        };
        paint(&image, 64, &mut enlarged, Some(grip)).unwrap();
        let sample = |x: usize, y: usize| enlarged.as_chunks::<4>().0[y * 64 + x];
        assert_eq!(sample(0, 0), [0; 4]);
        assert_eq!(sample(62, 8), [10, 20, 30, 64]);
        assert_eq!(sample(52, 52), [255; 4]);
        assert_eq!(sample(60, 60), [11, 9, 7, 255]);
        assert_eq!(image.rgba, original);
    }

    #[test]
    fn invalid_buffers_cannot_reach_a_surface() {
        let mut pixels = [7; 16];
        for side in [0, 1, 2, usize::MAX] {
            let invalid = WebcamPreviewFrame {
                side,
                rgba: vec![0; 15],
            };
            assert!(paint(&invalid, 2, &mut pixels, None).is_err());
            assert_eq!(pixels, [7; 16]);
        }
    }
}
