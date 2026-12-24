//! A reusable, top-down, premultiplied BGRA surface for UpdateLayeredWindow.
use anyhow::{Context, Result, ensure};
use std::{mem::size_of, ptr::null_mut, slice};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

pub(crate) struct Dib {
    pub(crate) width: usize,
    pub(crate) height: usize,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl Dib {
    pub(crate) fn new(width: usize, height: usize) -> Result<Self> {
        ensure!(
            (1..=16384).contains(&width)
                && (1..=16384).contains(&height)
                && width * height <= 32 * 1024 * 1024,
            "Invalid layered window size"
        );
        unsafe {
            let mut surface = Self {
                width,
                height,
                dc: CreateCompatibleDC(null_mut()),
                bitmap: null_mut(),
                old: null_mut(),
                bits: null_mut(),
            };
            check(
                !surface.dc.is_null(),
                "Could not create a layered window drawing context",
            )?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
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
                "Could not allocate a layered window image",
            )?;
            surface.bits = bits.cast();
            surface.old = SelectObject(surface.dc, surface.bitmap);
            check(
                !surface.old.is_null(),
                "Could not select the layered window image",
            )?;
            Ok(surface)
        }
    }

    pub(crate) fn present(
        &mut self,
        hwnd: HWND,
        x: i32,
        y: i32,
        paint: impl FnOnce(&mut [u8]) -> Result<()>,
    ) -> Result<()> {
        let destination = POINT { x, y };
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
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
            let pixels = slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);
            paint(pixels)?;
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
                "Could not present the layered window image",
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

fn check(ok: bool, context: &'static str) -> Result<()> {
    if !ok {
        return Err(std::io::Error::last_os_error()).context(context);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_buffer_size_before_allocating() {
        for (w, h) in [(0, 20), (20, 0), (usize::MAX, 10), (8192, 8192)] {
            assert!(Dib::new(w, h).is_err());
        }
        let surface = Dib::new(280, 140).unwrap();
        assert_eq!((surface.width, surface.height), (280, 140));
    }
}
