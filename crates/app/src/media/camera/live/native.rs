//! A per-pixel-alpha popup owned by the recording UI thread. Only this
//! window receives pointer input. No polling of other windows or input hooks.

mod surface;

use super::{Event, Grip, Region, WebcamPreviewFrame};
use anyhow::{Context, Result, ensure};
use egui::{Pos2, pos2};
use std::{
    cell::{Cell, RefCell},
    io,
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::{KeyboardAndMouse::*, Touch::*},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub(super) struct Window {
    hwnd: HWND,
    input: Rc<Input>,
    surface: Option<surface::Dib>,
    shown: bool,
}

struct Input {
    bounds: Region,
    expected: Cell<Region>,
    grip: Cell<Option<Grip>>,
    queue: RefCell<Vec<Event>>,
    tracking: Cell<bool>,
    closed: Cell<bool>,
    destroyed: Cell<bool>,
}

impl Window {
    pub(super) fn new(bounds: Region, screen: Region) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            check(!instance.is_null(), "Could not find the application module")?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: w!("Winshot.LiveWebcam"),
                ..Default::default()
            };
            check(
                RegisterClassW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
                "Could not register the webcam window",
            )?;
            // Keep it hidden until the first frame and its capture exclusion
            // have both been verified. Transparent pixels pass clicks through.
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class.lpszClassName,
                null(),
                WS_POPUP,
                screen.x,
                screen.y,
                screen.width as i32,
                screen.height as i32,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            check(!hwnd.is_null(), "Could not create the webcam window")?;
            let window = Self {
                hwnd,
                input: Rc::new(Input {
                    bounds,
                    expected: Cell::new(screen),
                    grip: Cell::new(None),
                    queue: RefCell::default(),
                    tracking: Cell::new(false),
                    closed: Cell::new(false),
                    destroyed: Cell::new(false),
                }),
                surface: None,
                shown: false,
            };
            // The Rc allocation stays put across moves of Window. The window
            // procedure has shared access only, including during reentrant calls.
            let ptr = Rc::as_ptr(&window.input) as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
            check(
                GetWindowLongPtrW(hwnd, GWLP_USERDATA) == ptr,
                "Could not install webcam controls",
            )?;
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
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0,
                "Could not exclude the webcam window from capture",
            )?;
            Ok(window)
        }
    }

    pub(super) fn events(&self) -> Vec<Event> {
        self.input.queue.take()
    }

    pub(super) fn closed(&self) -> bool {
        self.input.closed.get()
    }

    fn affinity(&self) -> Result<u32> {
        let mut affinity = WDA_NONE;
        check(
            unsafe { GetWindowDisplayAffinity(self.hwnd, &mut affinity) } != 0,
            "Could not verify webcam capture exclusion",
        )?;
        Ok(affinity)
    }

    pub(super) fn draw(
        &mut self,
        screen: Region,
        image: &WebcamPreviewFrame,
        grip: Option<Grip>,
    ) -> Result<()> {
        // Fail closed if the compositor dropped our exclusion between frames.
        if self.shown {
            ensure!(
                self.affinity()? == WDA_EXCLUDEFROMCAPTURE,
                "Windows stopped excluding the webcam window from capture"
            );
        }
        self.input.expected.set(screen);
        self.input.grip.set(grip);
        let side = screen.width as usize;
        if self.surface.as_ref().is_none_or(|dib| dib.side != side) {
            self.surface = Some(surface::Dib::new(side)?);
        }
        let surface = self.surface.as_mut().context("Missing webcam surface")?;
        // On the first draw this still targets an invisible popup.
        surface.present(self.hwnd, screen, image, grip)?;
        unsafe {
            let mut position = RECT::default();
            check(
                GetWindowRect(self.hwnd, &mut position) != 0,
                "Could not verify webcam position",
            )?;
            ensure!(
                safe_to_show(screen, position, self.affinity()?) && !self.closed(),
                "Windows could not isolate the webcam window from capture"
            );
            if !self.shown {
                check(
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_SHOWWINDOW
                            | SWP_NOACTIVATE
                            | SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOOWNERZORDER,
                    ) != 0,
                    "Could not show the webcam window",
                )?;
                self.shown = true;
            }
        }
        Ok(())
    }
}

fn safe_to_show(screen: Region, position: RECT, affinity: u32) -> bool {
    affinity == WDA_EXCLUDEFROMCAPTURE
        && position.left == screen.x
        && position.top == screen.y
        && Some(position.right) == screen.x.checked_add_unsigned(screen.width)
        && Some(position.bottom) == screen.y.checked_add_unsigned(screen.height)
}

#[cfg(test)]
#[test]
fn only_the_exact_physical_bounds_and_exclusion_flag_allow_display() {
    let screen = Region {
        x: -1540,
        y: -180,
        width: 160,
        height: 160,
    };
    let actual = RECT {
        left: -1540,
        top: -180,
        right: -1380,
        bottom: -20,
    };
    assert!(safe_to_show(screen, actual, WDA_EXCLUDEFROMCAPTURE));
    assert!(!safe_to_show(screen, actual, WDA_NONE));
    assert!(!safe_to_show(screen, actual, WDA_MONITOR));
    assert!(!safe_to_show(
        screen,
        RECT {
            right: -1379,
            ..actual
        },
        WDA_EXCLUDEFROMCAPTURE
    ));
}

impl Drop for Window {
    fn drop(&mut self) {
        if !self.input.destroyed.get() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
                ShowWindow(self.hwnd, SW_HIDE);
                DestroyWindow(self.hwnd);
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

impl Input {
    fn push(&self, event: Event) {
        let mut events = self.queue.borrow_mut();
        // Coalesce high-rate movement until the next frame. Never discard a
        // button transition or use the client origin of a later window frame.
        if matches!(event, Event::Move(_)) && matches!(events.last(), Some(Event::Move(_))) {
            events.pop();
        }
        events.push(event);
    }

    fn pointer(&self, hwnd: HWND, lparam: LPARAM) -> Option<Pos2> {
        let mut point = POINT {
            x: lparam as i16 as i32,
            y: (lparam >> 16) as i16 as i32,
        };
        if unsafe { ClientToScreen(hwnd, &mut point) } == 0 {
            return None;
        }
        Some(pos2(
            point.x.saturating_sub(self.bounds.x) as f32,
            point.y.saturating_sub(self.bounds.y) as f32,
        ))
    }

    fn cursor(&self, hwnd: HWND) {
        unsafe {
            let mut point = POINT::default();
            let shape = if let Some(grip) = self.grip.get()
                && GetCursorPos(&mut point) != 0
                && ScreenToClient(hwnd, &mut point) != 0
                && grip.contains(pos2(point.x as f32, point.y as f32))
            {
                if grip.direction.x == grip.direction.y {
                    IDC_SIZENWSE
                } else {
                    IDC_SIZENESW
                }
            } else {
                IDC_HAND
            };
            SetCursor(LoadCursorW(null_mut(), shape));
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let Some(input) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Input).as_ref() else {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        };
        match message {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_SETCURSOR => {
                input.cursor(hwnd);
                return 1;
            }
            WM_MOUSEMOVE => {
                if !input.tracking.get() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    input.tracking.set(TrackMouseEvent(&mut track) != 0);
                    input.push(Event::Enter);
                }
                if GetCapture() == hwnd
                    && let Some(pos) = input.pointer(hwnd, lparam)
                {
                    input.push(Event::Move(pos));
                }
            }
            WM_MOUSELEAVE => {
                input.tracking.set(false);
                input.push(Event::Leave);
            }
            WM_LBUTTONDOWN => {
                if let Some(pos) = input.pointer(hwnd, lparam) {
                    SetCapture(hwnd);
                    if GetCapture() == hwnd {
                        input.push(Event::Press(pos));
                    }
                }
            }
            WM_LBUTTONUP => {
                if let Some(pos) = input.pointer(hwnd, lparam) {
                    input.push(Event::Release(pos));
                }
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED => input.push(Event::LostCapture),
            WM_CANCELMODE => {
                input.push(Event::LostCapture);
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            WM_MOUSEWHEEL if GetKeyState(VK_MENU as i32) < 0 => {
                let steps = (wparam >> 16) as i16 as f32 / 120.;
                input.push(Event::Wheel(steps));
            }
            WM_GESTURE => {
                let handle = lparam as HGESTUREINFO;
                let mut info = GESTUREINFO {
                    cbSize: size_of::<GESTUREINFO>() as u32,
                    ..Default::default()
                };
                if GetGestureInfo(handle, &mut info) == 0 || info.dwID != GID_ZOOM {
                    return DefWindowProcW(hwnd, message, wparam, lparam);
                }
                CloseGestureInfoHandle(handle);
                input.push(Event::Zoom {
                    distance: info.ullArguments as u32,
                    begin: info.dwFlags & GF_BEGIN != 0,
                    end: info.dwFlags & GF_END != 0,
                });
            }
            WM_WINDOWPOSCHANGING => {
                if let Some(pos) = (lparam as *mut WINDOWPOS).as_mut() {
                    let frame = input.expected.get();
                    pos.x = frame.x;
                    pos.y = frame.y;
                    pos.cx = frame.width as i32;
                    pos.cy = frame.height as i32;
                }
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED | WM_CLOSE => {
                input.closed.set(true);
                ShowWindow(hwnd, SW_HIDE);
            }
            WM_NCDESTROY => {
                input.closed.set(true);
                input.destroyed.set(true);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            _ => return DefWindowProcW(hwnd, message, wparam, lparam),
        }
        0
    }
}
