//! Wheel actions are valid only for the elevated root window the user
//! selected. Check the cursor, target process, region and modifiers again
//! for every notch. No arbitrary pointer coordinates are accepted.
use super::{modifiers, pid, root_at};
use crate::{
    identity::is_elevated,
    wire::{Area, center, inside, valid_wheel},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
pub(super) const MARKER: usize = 0x57534832;

pub(super) struct Scroll {
    pub token: u64,
    area: Area,
    selected: Option<(isize, u32)>,
}
impl Scroll {
    pub fn new(token: u64, area: Area) -> Self {
        Self {
            token,
            area,
            selected: None,
        }
    }
    pub fn center(&mut self, token: u64, target: isize) -> bool {
        if self.token != token {
            return false;
        }
        self.selected = None;
        let (x, y) = center(self.area);
        let window = root_at(x, y);
        if window.is_null() || window as isize != target {
            return false;
        }
        let process = pid(window);
        if process == 0 || !is_elevated(process) {
            return false;
        }
        if unsafe { SetCursorPos(x, y) } == 0 {
            return false;
        }
        self.selected = Some((target, process));
        true
    }
    fn aimed_at(
        &self,
        token: u64,
        target: isize,
        x: i32,
        y: i32,
        hit: (isize, u32),
        mods: u8,
    ) -> bool {
        self.token == token
            && target != 0
            && self.selected == Some(hit)
            && target == hit.0
            && inside(self.area, x, y)
            && mods == 0
    }
    pub fn wheel(
        &self,
        token: u64,
        target: isize,
        horizontal: bool,
        notches: i8,
        count: u8,
    ) -> bool {
        if !valid_wheel(notches, count) || self.selected.is_none() {
            return false;
        }
        let input = wheel_input(horizontal, notches);
        for _ in 0..count {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) } == 0 {
                return false;
            }
            let window = root_at(pt.x, pt.y);
            let process = pid(window);
            if !self.aimed_at(
                token,
                target,
                pt.x,
                pt.y,
                (window as isize, process),
                modifiers(),
            ) || !is_elevated(process)
                || unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } != 1
            {
                return false;
            }
        }
        true
    }
}
fn wheel_input(horizontal: bool, notches: i8) -> INPUT {
    let delta = i32::from(notches) * if horizontal { 120 } else { -120 };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: delta as u32,
                dwFlags: if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                },
                dwExtraInfo: MARKER,
                ..Default::default()
            },
        },
    }
}

pub(super) fn activate(window: isize, app: u32) {
    let window = window as HWND;
    if window.is_null() || pid(window) != app {
        return;
    }
    unsafe {
        if IsWindowVisible(window) == 0 || GetAncestor(window, GA_ROOT) != window {
            return;
        }
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        }
        if pid(window) == app {
            SetForegroundWindow(window);
            BringWindowToTop(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_specific_to_a_window_process_and_capture() {
        let mut s = Scroll::new(3, [-100, -100, 500, 500]);
        assert!(!s.aimed_at(3, 12, 0, 0, (12, 42), 0));
        s.selected = Some((12, 42));
        assert!(s.aimed_at(3, 12, -100, 499, (12, 42), 0));
        for (token, target, x, hit, mods) in [
            (2, 12, 0, (12, 42), 0),
            (3, 13, 0, (12, 42), 0),
            (3, 12, 500, (12, 42), 0),
            (3, 12, 0, (12, 41), 0),
            (3, 12, 0, (11, 42), 0),
            (3, 12, 0, (12, 42), 2),
        ] {
            assert!(!s.aimed_at(token, target, x, 0, hit, mods));
        }
    }
    #[test]
    fn wheel_sign_and_marker_match_vertical_and_horizontal_capture() {
        for (horizontal, notches, delta) in [(true, 2, 240), (false, 1, -120), (false, -1, 120)] {
            let input = wheel_input(horizontal, notches);
            assert_eq!(input.r#type, INPUT_MOUSE);
            let mouse = unsafe { input.Anonymous.mi };
            assert_eq!(mouse.mouseData as i32, delta);
            assert_eq!(mouse.dwExtraInfo, MARKER);
            assert_eq!(
                mouse.dwFlags,
                if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                }
            );
        }
    }
}
