//! Pixel coordinates in this module are physical, relative to the virtual
//! Windows desktop. The primary monitor can lie anywhere inside that desktop.
mod apps;
mod duplicate;
use crate::host::device::{self, Gpu, Shared, Texture};
use anyhow::{Context, Result, anyhow, ensure};
pub(crate) use apps::app_name;
use apps::process_name;
use image::RgbaImage;
use rayon::prelude::*;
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
        (title, app_name(pid))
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

pub fn screens() -> Vec<Region> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, rect: *mut RECT, list: LPARAM) -> i32 {
        unsafe { (*(list as *mut Vec<Region>)).push(Region::from_rect(*rect)) };
        1
    }
    let mut list: Vec<Region> = vec![];
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(add),
            (&raw mut list) as LPARAM,
        );
    }
    list
}

/// The parts of an area that are on different monitors.
pub fn parts(area: Region) -> Vec<Region> {
    let parts: Vec<_> = screens().iter().filter_map(|m| m.clip(area)).collect();
    let overlap = parts
        .iter()
        .enumerate()
        .any(|(i, a)| parts[..i].iter().any(|b| a.clip(*b).is_some()));
    if parts.is_empty() || overlap {
        return vec![area];
    }
    parts
}

/// Copy part of the desktop. Monitors are read at the same time, which takes a
/// third of the time of one large copy.
pub fn capture(area: Region, with_cursor: bool) -> Result<RgbaImage> {
    Ok(capture_parts(area, with_cursor, None)?.0)
}
/// A part of the desktop in the memory of the graphics card that its screen is plugged into.
pub struct Sent {
    pub part: Region,
    pub texture: Texture,
    pub gpu: Gpu,
}
/// Also sends the picture to the graphics cards, unless there are none.
pub fn capture_parts(
    area: Region,
    with_cursor: bool,
    gpus: Option<&Shared>,
) -> Result<(RgbaImage, Vec<Sent>)> {
    let count = area.w as u64 * area.h as u64;
    ensure!(
        area.w > 0 && area.h > 0 && count <= 128 * 1024 * 1024,
        "Invalid screen size {} × {}",
        area.w,
        area.h
    );
    let parts = parts(area);
    let mut image = RgbaImage::new(area.w, area.h);
    let (covered, stride) = (
        parts.iter().map(|p| p.w as u64 * p.h as u64).sum::<u64>(),
        area.w,
    );
    if covered < count {
        // Space beside a smaller monitor belongs to none of them.
        image
            .as_mut()
            .par_chunks_exact_mut(stride as usize * 4)
            .for_each(|row| row.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]));
    }
    let target = Target(image.as_mut_ptr());
    let screens: Vec<_> = parts.iter().map(|&part| device::screen(part)).collect();
    let main = gpus.and_then(Shared::gpu);
    let gpus = gpus.and_then(|gpus| gpus.of_screens(&screens));
    let copy = |i: usize| {
        let (part, gpu) = (parts[i], gpus.as_ref().map(|gpus| &gpus[i]));
        let texture = copy_part(part, area, target, with_cursor, gpu)?;
        let mut sent = vec![];
        if let Some((texture, gpu)) = texture.zip(gpu.cloned()) {
            // The first card draws all screens until the window is split.
            if let Some(main) = main.as_ref().filter(|main| !main.is(&gpu)) {
                // SAFETY: This part has been copied, and no other thread writes to it.
                let pixels = unsafe { target.part(part, area) };
                let texture = main.upload(part.w, part.h, &pixels)?;
                let gpu = main.clone();
                sent.push(Sent { part, texture, gpu });
            }
            sent.push(Sent { part, texture, gpu });
        }
        anyhow::Ok(sent)
    };
    let copy = &copy;
    let sent: Vec<_> = if parts.len() == 1 {
        vec![copy(0)?]
    } else {
        std::thread::scope(|scope| {
            let work = 0..parts.len();
            let work: Vec<_> = work.map(|i| scope.spawn(move || copy(i))).collect();
            let failed = |_| Err(anyhow!("Could not copy the screen"));
            work.into_iter()
                .map(|work| work.join().unwrap_or_else(failed))
                .collect::<Result<_>>()
        })?
    };
    if sent.iter().any(Vec::is_empty) {
        // Without one of them, the picture would have a hole.
        return Ok((image, vec![]));
    }
    Ok((image, sent.into_iter().flatten().collect()))
}

/// The start of an image that `area` describes. Parts never overlap, so each
/// pixel has one writer.
#[derive(Clone, Copy)]
struct Target(*mut u8);
unsafe impl Send for Target {}
unsafe impl Sync for Target {}
impl Target {
    /// # Safety
    /// The span must lie within the image, and nothing else may use it.
    unsafe fn row<'a>(self, offset: usize, pixels: usize) -> &'a mut [[u8; 4]] {
        unsafe { std::slice::from_raw_parts_mut(self.0.add(offset * 4).cast(), pixels) }
    }
    /// The pixels of a part of the image in the order that graphics cards use.
    /// # Safety
    /// The part must lie within the image, and nothing else may write to it.
    unsafe fn part(self, part: Region, area: Region) -> Vec<u8> {
        let (width, stride) = (part.w as usize, area.w as usize);
        let first = (part.y - area.y) as usize * stride + (part.x - area.x) as usize;
        let mut pixels = vec![[0; 4]; width * part.h as usize];
        let rows = pixels.par_chunks_mut(width).enumerate().with_min_len(64);
        rows.for_each(|(y, to)| {
            let from = unsafe { self.row(first + y * stride, width) };
            for (to, from) in to.iter_mut().zip(from) {
                *to = swap_red_and_blue(*from);
            }
        });
        pixels.into_flattened()
    }
}

fn copy_part(
    part: Region,
    area: Region,
    target: Target,
    with_cursor: bool,
    gpu: Option<&Gpu>,
) -> Result<Option<Texture>> {
    let width = part.w as usize;
    let first = (part.y - area.y) as usize * area.w as usize + (part.x - area.x) as usize;
    let keep = |pixels: &[u8], pitch: usize| {
        pixels
            .par_chunks(pitch)
            .enumerate()
            .with_min_len(64)
            .for_each(|(y, src)| {
                // SAFETY: Each row of the part is a different span of the image.
                let dst = unsafe { target.row(first + y * area.w as usize, width) };
                for (d, s) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                    *d = swap_red_and_blue(*s);
                }
            });
    };
    // Only GDI can add the pointer.
    if let Some(gpu) = gpu.filter(|_| !with_cursor) {
        match duplicate::screen(gpu, part, keep) {
            Ok(texture) => return Ok(Some(texture)),
            Err(error) => {
                log::info!(target: "winshot_diagnostics", "Copying a screen with GDI: {error:#}");
                crate::platform::desktop_sync();
            }
        }
    }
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
                biWidth: part.w as i32,
                biHeight: -(part.h as i32),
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
                part.w as i32,
                part.h as i32,
                surface.screen,
                part.x,
                part.y,
                SRCCOPY,
            ) != 0,
            "Could not copy the screen",
        )?;
        if with_cursor {
            draw_cursor(surface.dc, part);
        }
        GdiFlush();
        let pixels =
            std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), width * part.h as usize);
        pixels.par_chunks_mut(width * 64).for_each(make_opaque);
        let pixels = pixels.as_flattened();
        let (texture, ()) = rayon::join(
            || gpu.and_then(|gpu| gpu.upload(part.w, part.h, pixels).ok()),
            || keep(pixels, width * 4),
        );
        Ok(texture)
    }
}

/// GDI leaves the fourth byte undefined.
fn make_opaque(pixels: &mut [[u8; 4]]) {
    for pixel in pixels {
        pixel[3] = 255;
    }
}
fn swap_red_and_blue([b, g, r, a]: [u8; 4]) -> [u8; 4] {
    [r, g, b, a]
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
        let mut pixels = [[1, 2, 3, 0], [64, 65, 66, 90]];
        make_opaque(&mut pixels);
        assert_eq!(
            pixels.map(swap_red_and_blue),
            [[3, 2, 1, 255], [66, 65, 64, 255]]
        );
    }
}
