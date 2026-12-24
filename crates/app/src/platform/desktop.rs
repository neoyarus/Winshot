//! Pixel coordinates in this module are physical, relative to the virtual
//! Windows desktop. The primary monitor can lie anywhere inside that desktop.
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{ffi::c_void, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Region {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
    pub fn from_rect(r: RECT) -> Self {
        Self::new(
            r.left,
            r.top,
            r.right.saturating_sub(r.left).max(0) as u32,
            r.bottom.saturating_sub(r.top).max(0) as u32,
        )
    }
    pub fn right(self) -> i32 {
        self.x.saturating_add_unsigned(self.w)
    }
    pub fn bottom(self) -> i32 {
        self.y.saturating_add_unsigned(self.h)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn local(self, origin: Self) -> Self {
        Self {
            x: self.x.saturating_sub(origin.x),
            y: self.y.saturating_sub(origin.y),
            ..self
        }
    }
    pub fn global(self, origin: Self) -> Self {
        Self {
            x: self.x.saturating_add(origin.x),
            y: self.y.saturating_add(origin.y),
            ..self
        }
    }
    pub fn clip(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if x >= right || y >= bottom {
            return None;
        }
        Some(Self::new(x, y, right.abs_diff(x), bottom.abs_diff(y)))
    }
    pub fn center(self) -> (i32, i32) {
        (
            self.x.saturating_add_unsigned(self.w / 2),
            self.y.saturating_add_unsigned(self.h / 2),
        )
    }
    pub fn inside(self, outer: Self) -> Self {
        let (w, h) = (self.w.min(outer.w), self.h.min(outer.h));
        Self::new(
            self.x.clamp(
                outer.x,
                outer.right().saturating_sub_unsigned(w).max(outer.x),
            ),
            self.y.clamp(
                outer.y,
                outer.bottom().saturating_sub_unsigned(h).max(outer.y),
            ),
            w,
            h,
        )
    }
    pub fn centered(self, w: u32, h: u32) -> Self {
        let (x, y) = self.center();
        Self::new(
            x.saturating_sub_unsigned(w / 2),
            y.saturating_sub_unsigned(h / 2),
            w,
            h,
        )
        .inside(self)
    }
    pub fn crop(self, image: &RgbaImage) -> Result<RgbaImage> {
        ensure!(
            self.w > 0
                && self.h > 0
                && self.x >= 0
                && self.y >= 0
                && self.x as u64 + self.w as u64 <= image.width() as u64
                && self.y as u64 + self.h as u64 <= image.height() as u64,
            "Selection is outside the capture"
        );
        Ok(
            image::imageops::crop_imm(image, self.x as u32, self.y as u32, self.w, self.h)
                .to_image(),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Monitor {
    pub bounds: Region,
    pub work: Region,
    pub scale: f32,
}

pub fn desktop() -> Region {
    unsafe {
        Region::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(0) as u32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(0) as u32,
        )
    }
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

pub fn monitor((x, y): (i32, i32)) -> Monitor {
    unsafe {
        let handle = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dx, mut dy) = (96, 96);
        if !handle.is_null() && GetMonitorInfoW(handle, &mut info) != 0 {
            GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            Monitor {
                bounds: Region::from_rect(info.rcMonitor),
                work: Region::from_rect(info.rcWork),
                scale: (dx as f32 / 96.).clamp(0.5, 8.),
            }
        } else {
            Monitor {
                bounds: desktop(),
                work: desktop(),
                scale: 1.,
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SnapWindow {
    pub bounds: Region,
    pub id: usize,
    pub process_id: u32,
    pub allow_elements: bool,
}

fn browser_window(class: &str, process: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class.starts_with("chrome_widgetwin_")
        || class.starts_with("mozilla")
        || process.to_ascii_lowercase().contains("firefox")
}

fn ignored_snap_window(class: &str, own_process: bool) -> bool {
    own_process
        || matches!(
            class,
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "NotifyIconOverflowWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "XamlExplorerHostIslandWindow"
                | "tooltips_class32"
                | "SysShadow"
        )
}

pub fn windows(snap_browsers: bool) -> Vec<SnapWindow> {
    struct Snapshot {
        regions: Vec<SnapWindow>,
        snap_browsers: bool,
        own_pid: u32,
        processes: std::collections::HashMap<u32, String>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || hwnd == GetShellWindow() {
                return 1;
            }
            let mut cloaked = 0i32;
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut i32).cast(),
                4,
            );
            if cloaked != 0 || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 {
                return 1;
            }
            let snapshot = &mut *(param as *mut Snapshot);
            let mut process_id = 0;
            GetWindowThreadProcessId(hwnd, &mut process_id);
            let mut name = [0u16; 64];
            let n = GetClassNameW(hwnd, name.as_mut_ptr(), 64);
            let class = String::from_utf16_lossy(&name[..n.max(0) as usize]);
            if ignored_snap_window(&class, process_id == snapshot.own_pid) {
                return 1;
            }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut r as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) < 0
                && GetWindowRect(hwnd, &mut r) == 0
            {
                return 1;
            }
            let region = Region::from_rect(r);
            if region.w >= 4 && region.h >= 4 {
                // Avoid querying other processes at all on the default capture path.
                let allow_elements = snapshot.snap_browsers
                    || !browser_window(
                        &class,
                        snapshot
                            .processes
                            .entry(process_id)
                            .or_insert_with(|| process_name(process_id)),
                    );
                snapshot.regions.push(SnapWindow {
                    bounds: region,
                    id: hwnd as usize,
                    process_id,
                    allow_elements,
                });
            }
            1
        }
    }
    let mut snapshot = Snapshot {
        regions: vec![],
        snap_browsers,
        own_pid: std::process::id(),
        processes: Default::default(),
    };
    unsafe {
        EnumWindows(Some(visit), (&mut snapshot as *mut Snapshot) as LPARAM);
    }
    snapshot.regions
}

pub fn foreground_info(hwnd: HWND) -> (String, String) {
    unsafe {
        let mut text = [0u16; 2048];
        let n = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
        let title = String::from_utf16_lossy(&text[..n.max(0) as usize]);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (title, process_name(pid))
    }
}

pub(crate) fn process_name(pid: u32) -> String {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        let mut app = String::new();
        if !h.is_null() {
            let mut path = vec![0u16; 32768];
            let mut count = path.len() as u32;
            if QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut count) != 0 {
                let s = String::from_utf16_lossy(&path[..count as usize]);
                app = std::path::Path::new(&s)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
            }
            CloseHandle(h);
        }
        app
    }
}

#[test]
fn browser_exclusion_uses_the_same_classes_and_processes_as_window_snap() {
    assert!(browser_window("Chrome_WidgetWin_1", "msedge"));
    assert!(browser_window("mozillaWindowClass", ""));
    assert!(browser_window("Custom", "FirefoxPortable"));
    assert!(!browser_window("ChromeDialog", "notepad"));
}

#[test]
fn window_snap_excludes_shell_chrome_and_winshot_windows() {
    for class in [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "XamlExplorerHostIslandWindow",
        "Progman",
        "WorkerW",
    ] {
        assert!(ignored_snap_window(class, false), "{class}");
    }
    assert!(ignored_snap_window("Winshot", true));
    assert!(!ignored_snap_window("CabinetWClass", false));
    assert!(!ignored_snap_window("Chrome_WidgetWin_1", false));
}

struct Surface {
    screen: HDC,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.screen.is_null() {
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }
}
fn win_ok(ok: bool, context: &'static str) -> Result<()> {
    if !ok {
        return Err(std::io::Error::last_os_error()).context(context);
    }
    Ok(())
}

pub fn capture(area: Region, with_cursor: bool) -> Result<RgbaImage> {
    let count = area.w as u64 * area.h as u64;
    ensure!(
        area.w > 0 && area.h > 0 && count <= 128 * 1024 * 1024,
        "Invalid screen size {} × {}",
        area.w,
        area.h
    );
    // Use a top-down, contiguous DIB owned by this thread. The GDI object
    // stays selected until after the pixels have been copied into Rust memory.
    unsafe {
        let mut surface = Surface {
            screen: GetDC(null_mut()),
            dc: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
        };
        win_ok(!surface.screen.is_null(), "Cannot access this desktop")?;
        surface.dc = CreateCompatibleDC(surface.screen);
        win_ok(!surface.dc.is_null(), "Cannot create the capture context")?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: area.w as i32,
                biHeight: -(area.h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = null_mut();
        surface.bitmap = CreateDIBSection(
            surface.screen,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            null_mut(),
            0,
        );
        win_ok(
            !surface.bitmap.is_null() && !bits.is_null(),
            "Cannot allocate the screen bitmap",
        )?;
        surface.previous = SelectObject(surface.dc, surface.bitmap);
        win_ok(
            !surface.previous.is_null(),
            "Cannot select the screen bitmap",
        )?;
        win_ok(
            BitBlt(
                surface.dc,
                0,
                0,
                area.w as i32,
                area.h as i32,
                surface.screen,
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            ) != 0,
            "Could not copy the screen",
        )?;
        if with_cursor {
            draw_cursor(surface.dc, area);
        }
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), count as usize * 4);
        let rgba = bgra_to_rgba(pixels);
        RgbaImage::from_raw(area.w, area.h, rgba).context("Incomplete screen bitmap")
    }
}

fn bgra_to_rgba(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    for p in src.as_chunks::<4>().0 {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    out
}

fn draw_cursor(dc: HDC, area: Region) {
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut cursor) == 0
            || cursor.flags & CURSOR_SHOWING == 0
            || cursor.hCursor.is_null()
        {
            return;
        }
        let mut icon = ICONINFO::default();
        if GetIconInfo(cursor.hCursor, &mut icon) != 0 {
            if !icon.hbmColor.is_null() {
                DeleteObject(icon.hbmColor);
            }
            if !icon.hbmMask.is_null() {
                DeleteObject(icon.hbmMask);
            }
        }
        DrawIconEx(
            dc,
            cursor.ptScreenPos.x - area.x - icon.xHotspot as i32,
            cursor.ptScreenPos.y - area.y - icon.yHotspot as i32,
            cursor.hCursor,
            0,
            0,
            0,
            null_mut(),
            DI_NORMAL,
        );
    }
}

pub fn scroll_down_if_inside(area: Region) -> bool {
    let (x, y) = cursor();
    if !area.contains(x, y) {
        return false;
    }
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: (-120i32) as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_monitors_and_crossing_the_origin() {
        let desk = Region::new(-1920, -240, 4480, 1680);
        let selection = Region::new(-80, -25, 300, 170);
        let local = selection.local(desk);
        assert_eq!(local, Region::new(1840, 215, 300, 170));
        assert_eq!(local.global(desk), selection);
        assert_eq!(selection.clip(desk), Some(selection));
        assert_eq!(
            selection.clip(Region::new(0, 0, 2560, 1440)),
            Some(Region::new(0, 0, 220, 145))
        );
        assert_eq!(desk.clip(Region::new(i32::MAX - 2, 0, u32::MAX, 1)), None);
    }
    #[test]
    fn crop_requires_complete_containment() {
        let img = RgbaImage::new(10, 10);
        for r in [
            Region::new(-1, 0, 4, 2),
            Region::new(1, 1, 10, 5),
            Region::new(4, 4, 0, 1),
        ] {
            assert!(r.crop(&img).is_err());
        }
        assert_eq!(
            Region::new(4, 4, 6, 6).crop(&img).unwrap().dimensions(),
            (6, 6)
        );
    }
    #[test]
    fn ignores_undefined_gdi_alpha() {
        assert_eq!(
            bgra_to_rgba(&[1, 2, 3, 0, 64, 65, 66, 90]),
            [3, 2, 1, 255, 66, 65, 64, 255]
        );
    }
}
