//! Selection border for the recording countdown and live session. Each side
//! is its own narrow popup. No overlay surface covers a recorded pixel, even
//! if the recorder cannot honor window display affinity.

use super::desktop::{self, Region};
use anyhow::{Context, Result, ensure};
use std::{
    io,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

/// Own on the UI thread. Its existing winit loop pumps the popup messages.
/// The raw HWNDs keep this owner from being transferred to another thread.
#[must_use = "dropping the owner closes the recording border"]
pub struct Border {
    windows: Vec<HWND>,
}

impl Border {
    pub fn new(region: Region, accent: egui::Color32) -> Result<Self> {
        let monitor = desktop::monitor(region.center());
        let sides = strips(region, monitor.bounds, monitor.scale)?;
        let [r, g, b, _] = accent.to_srgba_unmultiplied();
        let color = u32::from_le_bytes([r, g, b, 0]);
        let mut border = Self {
            windows: Vec::with_capacity(sides.len()),
        };
        if sides.is_empty() {
            return Ok(border);
        }
        unsafe {
            let instance = GetModuleHandleW(null());
            ensure!(!instance.is_null(), "{}", io::Error::last_os_error());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: w!("Winshot.RecordingBorder"),
                ..Default::default()
            };
            check(
                RegisterClassW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
                "Could not register the recording border",
            )?;
            // Configure while hidden. Any error destroys all partially
            // initialized windows before they have a chance to flash.
            for side in sides {
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                    class.lpszClassName,
                    null(),
                    WS_POPUP,
                    side.x,
                    side.y,
                    side.w as i32,
                    side.h as i32,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                check(!hwnd.is_null(), "Could not create the recording border")?;
                border.windows.push(hwnd);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, color as isize);
                for (attribute, value) in [
                    (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED),
                    (DWMWA_TRANSITIONS_FORCEDISABLED, 1),
                ] {
                    DwmSetWindowAttribute(
                        hwnd,
                        attribute as u32,
                        (&raw const value).cast(),
                        size_of::<i32>() as u32,
                    );
                }
                check(
                    SetLayeredWindowAttributes(hwnd, 0, 204, LWA_ALPHA) != 0,
                    "Could not apply recording border opacity",
                )?;
                check(
                    SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0,
                    "Could not exclude the recording border from capture",
                )?;
                let mut actual = RECT::default();
                check(
                    GetWindowRect(hwnd, &mut actual) != 0,
                    "Could not verify recording border position",
                )?;
                ensure!(
                    Region::from_rect(actual) == side,
                    "Windows adjusted the recording border"
                );
            }
            for &hwnd in &border.windows {
                check(
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_SHOWWINDOW
                            | SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOACTIVATE
                            | SWP_NOOWNERZORDER,
                    ) != 0,
                    "Could not show the recording border",
                )?;
                UpdateWindow(hwnd);
            }
        }
        Ok(border)
    }
}

impl Drop for Border {
    fn drop(&mut self) {
        for hwnd in self.windows.drain(..) {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }
}

fn check(ok: bool, context: &'static str) -> Result<()> {
    if !ok {
        return Err(io::Error::last_os_error()).context(context);
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if !dc.is_null() {
                    SetDCBrushColor(dc, GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32);
                    FillRect(dc, &paint.rcPaint, GetStockObject(DC_BRUSH));
                }
                EndPaint(hwnd, &paint);
                0
            }
            WM_ERASEBKGND => 1,
            WM_WINDOWPOSCHANGING if IsWindowVisible(hwnd) != 0 => {
                // Once visible, shell rearrangements must never shift these
                // strips into the interior of the physical selection.
                if let Some(position) = (lparam as *mut WINDOWPOS).as_mut() {
                    position.flags |= SWP_NOMOVE | SWP_NOSIZE;
                }
                0
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                // The original physical geometry can no longer be trusted.
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_CLOSE => 0, // The recording owns the lifetime of all four sides.
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// Match the 1.5-point WPF pen centered 1.5 points outside the selection.
/// Round the gap and stroke in physical pixels, then clip each edge. Moving
/// the whole border inside the screen would move it into a full-width capture.
fn strips(area: Region, screen: Region, scale: f32) -> Result<Vec<Region>> {
    ensure!(
        screen.w <= i32::MAX as u32
            && screen.h <= i32::MAX as u32
            && screen.x.checked_add_unsigned(screen.w).is_some()
            && screen.y.checked_add_unsigned(screen.h).is_some()
            && area.clip(screen) == Some(area),
        "Recording area must be on one display"
    );
    ensure!(
        scale.is_finite() && (0.5..=8.).contains(&scale),
        "Invalid display scale"
    );
    let gap = (0.75 * scale).round() as i64;
    let extent = gap + (1.5 * scale).round().max(1.) as i64;
    let (l, t, r, b) = (
        area.x as i64,
        area.y as i64,
        area.right() as i64,
        area.bottom() as i64,
    );
    let mut sides = Vec::with_capacity(4);
    for (x0, y0, x1, y1) in [
        (l - extent, t - extent, r + extent, t - gap),
        (l - extent, b + gap, r + extent, b + extent),
        (l - extent, t - gap, l - gap, b + gap),
        (r + gap, t - gap, r + extent, b + gap),
    ] {
        let x = x0.max(screen.x as i64);
        let y = y0.max(screen.y as i64);
        let right = x1.min(screen.right() as i64);
        let bottom = y1.min(screen.bottom() as i64);
        if right > x && bottom > y {
            sides.push(Region::new(
                x as i32,
                y as i32,
                (right - x) as u32,
                (bottom - y) as u32,
            ));
        }
    }
    Ok(sides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_keep_the_gap_and_meet_without_double_opacity() {
        let screen = Region::new(-1920, -240, 1920, 1080);
        let area = Region::new(-1800, -180, 800, 400);
        let sides = strips(area, screen, 2.).unwrap();
        assert_eq!(
            sides,
            [
                Region::new(-1805, -185, 810, 3),
                Region::new(-1805, 222, 810, 3),
                Region::new(-1805, -182, 3, 404),
                Region::new(-998, -182, 3, 404),
            ]
        );
    }

    #[test]
    fn touching_a_display_edge_omits_that_side_instead_of_moving_it_inward() {
        let screen = Region::new(0, 0, 1080, 1920);
        assert!(strips(screen, screen, 1.25).unwrap().is_empty());
        let corner = Region::new(0, 0, 640, 480);
        assert_eq!(
            strips(corner, screen, 1.).unwrap(),
            [Region::new(0, 481, 643, 2), Region::new(641, 0, 2, 481),]
        );
        assert_eq!(
            strips(Region::new(0, 100, 1080, 240), screen, 1.5)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn clipped_sides_never_cover_recorded_pixels_at_any_monitor_origin() {
        for (x, y) in [
            (0, 0),
            (-800, 600),
            (-1920, -720),
            (i32::MIN, i32::MAX - 90),
        ] {
            let screen = Region::new(x, y, 120, 90);
            for scale in [0.5, 1., 1.25, 1.5, 1.75, 2., 3., 4., 8.] {
                for left in 0..=8 {
                    for top in 0..=8 {
                        for right in [0, 1, 2, 4, 7, 19] {
                            let area = Region::new(
                                x + left,
                                y + top,
                                120 - left as u32 - right,
                                90 - top as u32 - right,
                            );
                            let edges = strips(area, screen, scale).unwrap();
                            for (i, &side) in edges.iter().enumerate() {
                                assert_eq!(side.clip(screen), Some(side));
                                assert_eq!(side.clip(area), None);
                                assert!(edges[..i].iter().all(|&other| side.clip(other).is_none()));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rejects_invalid_or_cross_display_geometry() {
        let screen = Region::new(-200, 100, 800, 600);
        for area in [
            Region::new(0, 0, 0, 0),
            Region::new(-201, 100, 500, 200),
            Region::new(0, 120, 640, 200),
            Region::new(i32::MAX - 1, 120, 200, 300),
        ] {
            assert!(strips(area, screen, 1.).is_err());
        }
        for scale in [0., -1., f32::NAN, f32::INFINITY] {
            assert!(strips(screen, screen, scale).is_err());
        }
    }
}
