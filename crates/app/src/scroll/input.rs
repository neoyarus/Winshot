//! These three shortcuts belong to the capture thread and live exactly as long
//! as its session. The previous app keeps keyboard focus while the HUD is open.

use super::worker::{Command, Source};
use crate::platform::{
    self,
    desktop::{self, Region},
};
use anyhow::Result;
use crossbeam_channel::{Receiver, RecvTimeoutError};
use image::RgbaImage;
use std::{
    mem::size_of,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winshot_imaging::Axis;

pub(super) fn avoid_activation(hwnd: HWND) {
    if !hwnd.is_null() {
        // SWP_NOACTIVATE covers initial layout. Also keep a click on Auto
        // Scroll from transferring focus away from the selected document.
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if style & WS_EX_NOACTIVATE == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (style | WS_EX_NOACTIVATE) as i32);
            }
        }
    }
}

const KEYS: [(u16, u32, Command); 3] = [
    (VK_ESCAPE, 0, Command::Cancel),
    (VK_RETURN, 0, Command::Stop { copy: false }),
    (VK_C, MOD_CONTROL, Command::Stop { copy: true }),
];

fn down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

fn modifiers() -> u32 {
    let mut result = 0;
    for (key, mask) in [
        (VK_CONTROL, MOD_CONTROL),
        (VK_MENU, MOD_ALT),
        (VK_SHIFT, MOD_SHIFT),
        (VK_LWIN, MOD_WIN),
        (VK_RWIN, MOD_WIN),
    ] {
        if down(key) {
            result |= mask;
        }
    }
    result
}

pub(super) struct Desktop {
    region: Region,
    commands: Receiver<Command>,
    registered: [bool; 3],
    held: [bool; 3],
    target: HWND,
    helper: Option<winshot_elevated::ScrollGuard>,
    via_helper: bool,
    initial_axis: Axis,
}

impl Desktop {
    pub(super) fn new(region: Region, commands: Receiver<Command>) -> Self {
        let held = KEYS.map(|(key, _, _)| down(key));
        let registered = std::array::from_fn(|index| {
            let (key, mods, _) = KEYS[index];
            // A null HWND routes WM_HOTKEY to *this thread's* queue.
            unsafe {
                RegisterHotKey(
                    null_mut(),
                    index as i32 + 1,
                    mods | MOD_NOREPEAT,
                    key as u32,
                ) != 0
            }
        });
        platform::desktop_sync();
        Self {
            region,
            commands,
            registered,
            held,
            target: null_mut(),
            helper: winshot_elevated::ScrollGuard::begin([
                region.x,
                region.y,
                region.right(),
                region.bottom(),
            ]),
            via_helper: false,
            initial_axis: Axis::Vertical,
        }
    }

    fn shortcut(&mut self) -> Option<Command> {
        if self
            .helper
            .as_ref()
            .is_some_and(|session| session.cancelled())
        {
            return Some(Command::Cancel);
        }
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) != 0 } {
            if msg.message == WM_HOTKEY
                && let Some((_, _, command)) = KEYS.get(msg.wParam.wrapping_sub(1))
            {
                return Some(*command);
            }
        }
        // Registrations can be unavailable, for example when another tool
        // owns a shortcut. Fall back to edges of just these keys.
        for (index, &(key, mods, command)) in KEYS.iter().enumerate() {
            if self.registered[index] && key != VK_ESCAPE {
                continue;
            }
            let was_down = std::mem::replace(&mut self.held[index], down(key));
            if self.held[index] && !was_down && (key == VK_ESCAPE || modifiers() == mods) {
                return Some(command);
            }
        }
        None
    }

    fn right(&self) -> bool {
        let (x, y) = desktop::cursor();
        if !self.region.contains(x, y) {
            return false;
        }
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    mouseData: 120,
                    dwFlags: MOUSEEVENTF_HWHEEL,
                    ..Default::default()
                },
            },
        };
        unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
    }
}

fn window_at((x, y): (i32, i32)) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

impl Source for Desktop {
    fn wait(&mut self, duration: Duration, manual: bool) -> Option<Command> {
        let start = Instant::now();
        let until = start + duration;
        loop {
            if let Some(command) = self.shortcut() {
                return Some(command);
            }
            // Give the document a display refresh to move, then interrupt
            // the longer idle poll. The stitcher takes precedence once
            // it has measured the direction from real frames.
            if manual
                && start.elapsed() >= Duration::from_millis(16)
                && let Some(horizontal) = self.helper.as_ref().and_then(|s| s.take_manual_wheel())
            {
                self.initial_axis = if horizontal {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                return None;
            }
            let remaining = until.saturating_duration_since(Instant::now());
            match self
                .commands
                .recv_timeout(remaining.min(Duration::from_millis(16)))
            {
                Ok(command) => return Some(command),
                Err(RecvTimeoutError::Disconnected) => return Some(Command::Cancel),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= until => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn initial_axis(&self) -> Axis {
        self.initial_axis
    }

    fn capture(&mut self) -> Result<RgbaImage> {
        desktop::capture(self.region, false)
    }

    fn cursor(&self) -> (i32, i32) {
        desktop::cursor()
    }

    fn center_cursor(&mut self) -> bool {
        let (x, y) = self.region.center();
        self.target = window_at((x, y));
        self.via_helper = self
            .helper
            .as_ref()
            .is_some_and(|session| session.center(self.target as isize));
        self.via_helper || (!self.target.is_null() && unsafe { SetCursorPos(x, y) != 0 })
    }

    fn scroll(&self, axis: Axis, ticks: u8) -> bool {
        if self.via_helper {
            // A lost reply may mean the wheel burst already ran. Never
            // issue another one locally when the helper disconnects.
            return self.helper.as_ref().is_some_and(|session| {
                session.wheel(
                    self.target as isize,
                    matches!(axis, Axis::Horizontal),
                    1,
                    ticks,
                )
            });
        }
        // Never send a wheel to another location or turn a modifier-wheel
        // combination into zoom. A failed burst returns to manual mode.
        (0..ticks).all(|_| {
            modifiers() == 0
                && self.target == window_at(self.cursor())
                && match axis {
                    Axis::Vertical => desktop::scroll_down_if_inside(self.region),
                    Axis::Horizontal => self.right(),
                }
        })
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        for (index, &registered) in self.registered.iter().enumerate() {
            if registered {
                unsafe {
                    UnregisterHotKey(null_mut(), index as i32 + 1);
                }
            }
        }
    }
}
