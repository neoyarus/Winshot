//! Glyphs as GDI icons and bitmaps, and the theme and scale they are drawn for.

use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Registry::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
use windows_sys::core::{PCWSTR, w};

pub struct Icon(pub HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0) };
    }
}

pub struct Bitmap(pub HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

/// A notification area icon. `None` for an unknown name or if GDI is out of resources.
pub fn tray(name: &str, size: u32, color: [u8; 4]) -> Option<Icon> {
    let color = bitmap(name, size, color, false)?;
    // One bit per pixel in rows of 16. Zero is opaque, and leaves transparency to the alpha.
    let blank = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    unsafe {
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, blank.as_ptr().cast());
        if mask.is_null() {
            return None;
        }
        let mask = Bitmap(mask);
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask.0,
            hbmColor: color.0,
        };
        let icon = CreateIconIndirect(&info);
        (!icon.is_null()).then_some(Icon(icon))
    }
}

/// A menu item's image: 32 bits per pixel with premultiplied alpha.
pub fn menu(name: &str, size: u32, color: [u8; 4]) -> Option<Bitmap> {
    bitmap(name, size, color, true)
}

fn bitmap(name: &str, size: u32, color: [u8; 4], premultiply: bool) -> Option<Bitmap> {
    let image = winshot_resources::icon(name, size, color)?;
    dib(&image, premultiply)
}

/// WPF's history slot is 18 points high and 1.6 times as wide.
pub(super) fn preview(pixels: &image::RgbaImage, icon_size: u32) -> Option<Bitmap> {
    let h = f64::from(icon_size) * 18. / 16.;
    let k = (1.6 * h / f64::from(pixels.width())).min(h / f64::from(pixels.height()));
    let dimension = |n| (k * f64::from(n)).round().max(1.) as u32;
    let image = image::imageops::resize(
        pixels,
        dimension(pixels.width()),
        dimension(pixels.height()),
        image::imageops::FilterType::Triangle,
    );
    dib(&image, true)
}

fn dib(image: &image::RgbaImage, premultiply: bool) -> Option<Bitmap> {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: image.width() as i32,
        biHeight: -(image.height() as i32), // Top row first.
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..info.bmiHeader
    };
    unsafe {
        let mut bits = null_mut();
        let handle = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if handle.is_null() || bits.is_null() {
            return None;
        }
        let bitmap = Bitmap(handle);
        let out = std::slice::from_raw_parts_mut(bits.cast::<u8>(), image.as_raw().len());
        for (out, pixel) in out.as_chunks_mut::<4>().0.iter_mut().zip(image.pixels()) {
            let [r, g, b, a] = pixel.0;
            let scale = |v: u8| {
                if premultiply {
                    ((u32::from(v) * u32::from(a) + 127) / 255) as u8
                } else {
                    v
                }
            };
            *out = [scale(b), scale(g), scale(r), a];
        }
        Some(bitmap)
    }
}

/// Whether the taskbar is dark, which is also the default.
pub fn taskbar_dark() -> bool {
    theme(w!("SystemUsesLightTheme")).is_none_or(|light| light == 0)
}

/// Whether apps, and so menus, are dark.
pub fn apps_dark() -> bool {
    theme(w!("AppsUseLightTheme")) == Some(0)
}

fn theme(value: PCWSTR) -> Option<u32> {
    let (mut data, mut size) = (0u32, 4u32);
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            value,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut data).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// Pixels of a 16 point icon on the monitor at `point`, or on the primary one.
pub fn small_size(point: Option<POINT>) -> u32 {
    let (point, fallback) = match point {
        Some(point) => (point, MONITOR_DEFAULTTONEAREST),
        None => (POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
    };
    let (mut x, mut y) = (0, 0);
    let dpi = unsafe {
        let monitor = MonitorFromPoint(point, fallback);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 && x > 0 {
            x
        } else {
            96
        }
    };
    ((16 * dpi + 48) / 96).clamp(16, 256)
}

/// Lets popup menus owned by `hwnd` follow the app theme. Windows has no documented way, but these
/// exports have kept their ordinals since the oldest build Winshot supports.
pub fn allow_dark_menus(hwnd: HWND) {
    use windows_sys::Win32::System::LibraryLoader::*;
    unsafe {
        let library = LoadLibraryExW(w!("uxtheme.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return;
        }
        let find = |ordinal: usize| GetProcAddress(library, ordinal as *const u8);
        if let Some(set_mode) = find(135) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(1); // Follow the app theme.
        }
        if let Some(refresh) = find(104) {
            let refresh: unsafe extern "system" fn() = std::mem::transmute(refresh);
            refresh();
        }
        if let Some(allow) = find(133) {
            let allow: unsafe extern "system" fn(HWND, bool) -> bool = std::mem::transmute(allow);
            allow(hwnd, true);
        }
        if let Some(flush) = find(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
        // The library stays loaded, as it holds the setting.
    }
}

/// The user's icon for the tray, or Winshot's own if it is unset or unknown.
pub fn preferred(prefs: &crate::preferences::Prefs) -> &str {
    let name = prefs.text("statusBarIconSymbolName", "");
    if prefs.text("statusBarIconMode", "default") == "symbol" && winshot_resources::has_icon(name) {
        name
    } else {
        "_app.statusbar"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::Prefs;

    #[test]
    fn bitmaps_have_the_glyph() {
        for premultiply in [false, true] {
            let bitmap = bitmap("stop.circle.fill", 20, [200, 100, 50, 255], premultiply).unwrap();
            unsafe {
                let mut section: DIBSECTION = std::mem::zeroed();
                let size = size_of::<DIBSECTION>() as i32;
                assert_eq!(GetObjectW(bitmap.0, size, (&raw mut section).cast()), size);
                assert_eq!((section.dsBm.bmWidth, section.dsBm.bmHeight), (20, 20));
                let pixels =
                    std::slice::from_raw_parts(section.dsBm.bmBits.cast::<[u8; 4]>(), 20 * 20);
                let empty = if premultiply {
                    [0; 4]
                } else {
                    [50, 100, 200, 0]
                };
                assert_eq!(pixels[0], empty);
                assert!(pixels.contains(&[50, 100, 200, 255]));
            }
        }
    }

    #[test]
    fn icons_are_created_or_refused() {
        for size in [16, 20, 33] {
            assert!(tray("_app.statusbar", size, [255; 4]).is_some());
        }
        assert!(tray("no.such.symbol", 16, [255; 4]).is_none());
        assert!(menu("gear", 0, [255; 4]).is_none());
    }

    #[test]
    fn custom_symbol_falls_back() {
        let mut prefs = Prefs::default();
        prefs.set("statusBarIconSymbolName", "camera.fill");
        assert_eq!(preferred(&prefs), "_app.statusbar");
        prefs.set("statusBarIconMode", "symbol");
        assert_eq!(preferred(&prefs), "camera.fill");
        prefs.set("statusBarIconSymbolName", "nope");
        assert_eq!(preferred(&prefs), "_app.statusbar");
    }
}
