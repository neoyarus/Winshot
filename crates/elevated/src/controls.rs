//! One message thread per authenticated session. Hooks never wait on IPC.
//! The mouse hook exists only for requested clicks or an active scroll capture.
mod bindings;
mod scroll;
use crate::{
    identity::{check, is_elevated},
    pipe::Stop,
    wire::{Capture, Event, RecordingEvent, Request, inside},
};
use anyhow::{Result, ensure};
use bindings::Bindings;
use crossbeam_channel::{Receiver, Sender, bounded};
use scroll::{MARKER, Scroll};
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const APPLY: u32 = WM_APP + 1;
pub(crate) struct Controls {
    id: u32,
    worker: Option<JoinHandle<()>>,
    commands: Sender<Request>,
}
impl Controls {
    pub fn start(app: u32, events: Sender<Event>, stop: Stop) -> Result<Self> {
        let (ready, started) = bounded(1);
        let (commands, input) = bounded(128);
        let worker = thread::Builder::new()
            .name("winshot administrator actions".into())
            .spawn(move || {
                run(app, input, ready, events, stop.clone());
                stop.cancel();
            })?;
        let id = started.recv()??;
        Ok(Self {
            id,
            worker: Some(worker),
            commands,
        })
    }
    pub fn submit(&self, request: Request) -> Result<()> {
        request.check()?;
        ensure!(
            self.commands.try_send(request).is_ok(),
            "Administrator request backlog"
        );
        unsafe {
            check(PostThreadMessageW(self.id, APPLY, 0, 0))?;
        }
        Ok(())
    }
}
impl Drop for Controls {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            while !worker.is_finished() {
                if unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) } != 0 {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = worker.join();
        }
    }
}

struct Hook {
    bindings: Bindings,
    events: Sender<Event>,
    stop: Stop,
}
thread_local! {static ACTIVE:RefCell<Option<Hook>>=const{RefCell::new(None)};}
fn emit(out: &Sender<Event>, stop: &Stop, event: Event) -> bool {
    if out.try_send(event).is_ok() {
        true
    } else {
        stop.cancel();
        false
    }
}

struct State {
    app: u32,
    scroll: Option<Scroll>,
    mouse: HHOOK,
}
impl State {
    fn apply(&mut self, request: Request) -> bool {
        let response = match request {
            Request::Hotkeys { token, keys } => {
                with_bindings(|b| {
                    b.token = token;
                    b.keys = keys;
                });
                None
            }
            Request::Recording { capture } => {
                with_bindings(|b| b.recording = capture);
                return self.sync_mouse();
            }
            Request::BeginScroll { token, area } => {
                self.scroll = Some(Scroll::new(token, area));
                with_bindings(|b| b.scroll = Some((token, area)));
                return self.sync_mouse();
            }
            Request::EndScroll { token } => {
                if self.scroll.as_ref().is_some_and(|s| s.token == token) {
                    self.scroll = None;
                    with_bindings(|b| b.scroll = None);
                    return self.sync_mouse();
                }
                None
            }
            Request::Center {
                token,
                target,
                request,
            } => {
                let ok = self
                    .scroll
                    .as_mut()
                    .is_some_and(|s| s.center(token, target));
                Some(Event::Applied { request, ok })
            }
            Request::Wheel {
                token,
                target,
                horizontal,
                notches,
                count,
                request,
            } => {
                let ok = self
                    .scroll
                    .as_ref()
                    .is_some_and(|s| s.wheel(token, target, horizontal, notches, count));
                Some(Event::Applied { request, ok })
            }
            Request::Activate { window } => {
                scroll::activate(window, self.app);
                None
            }
        };
        if let Some(event) = response {
            return ACTIVE
                .with_borrow(|h| h.as_ref().is_some_and(|h| emit(&h.events, &h.stop, event)));
        }
        true
    }
    fn sync_mouse(&mut self) -> bool {
        let clicks = ACTIVE.with_borrow(|h| {
            h.as_ref()
                .is_some_and(|h| h.bindings.recording.is_some_and(|c| c.clicks))
        });
        if !clicks && self.scroll.is_none() {
            self.remove_mouse();
            return true;
        }
        if self.mouse.is_null() {
            self.mouse =
                unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(null()), 0) };
        }
        !self.mouse.is_null()
    }
    fn remove_mouse(&mut self) {
        if !self.mouse.is_null() {
            unsafe {
                UnhookWindowsHookEx(self.mouse);
            }
            self.mouse = null_mut();
        }
    }
}

fn with_bindings(apply: impl FnOnce(&mut Bindings)) {
    ACTIVE.with_borrow_mut(|state| {
        if let Some(h) = state {
            apply(&mut h.bindings)
        }
    })
}
fn run(
    app: u32,
    commands: Receiver<Request>,
    ready: Sender<io::Result<u32>>,
    events: Sender<Event>,
    stop: Stop,
) {
    let mut msg = MSG::default();
    let mut state = State {
        app,
        mouse: null_mut(),
        scroll: None,
    };
    ACTIVE.set(Some(Hook {
        bindings: Bindings::default(),
        events,
        stop: stop.clone(),
    }));
    unsafe {
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), GetModuleHandleW(null()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(io::Error::last_os_error()));
            return;
        }
        if ready.send(Ok(GetCurrentThreadId())).is_ok() {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if stop.cancelled() {
                    break;
                }
                if msg.message == APPLY {
                    // An OS message can only wake the thread. The action
                    // itself must have come from the authenticated channel.
                    if let Ok(command) = commands.try_recv()
                        && !state.apply(command)
                    {
                        break;
                    }
                } else {
                    DispatchMessageW(&msg);
                }
            }
        }
        state.remove_mouse();
        UnhookWindowsHookEx(hook);
    }
    ACTIVE.set(None);
}
fn pid(window: HWND) -> u32 {
    let mut id = 0;
    if !window.is_null() {
        unsafe {
            GetWindowThreadProcessId(window, &mut id);
        }
    }
    id
}
fn root_at(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}
fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}
fn modifiers() -> u8 {
    u8::from(held(VK_MENU))
        | u8::from(held(VK_CONTROL)) << 1
        | u8::from(held(VK_SHIFT)) << 2
        | u8::from(held(VK_LWIN) || held(VK_RWIN)) << 3
}
fn elevated_foreground(capture: Option<Capture>) -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    let process = pid(hwnd);
    if process == 0 || !is_elevated(process) {
        return false;
    }
    if let Some(Capture {
        area: [l, t, r, b], ..
    }) = capture
    {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return false;
        }
        return l < rect.right && r > rect.left && t < rect.bottom && b > rect.top;
    }
    true
}
unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        if info.flags & LLKHF_INJECTED == 0
            && let Ok(key) = u8::try_from(info.vkCode)
        {
            let mut suppress_menu = false;
            let claimed = ACTIVE.with(|cell| {
                let Ok(mut state) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some(Hook {
                    bindings,
                    events,
                    stop,
                }) = state.as_mut()
                else {
                    return false;
                };
                match message as u32 {
                    WM_KEYUP | WM_SYSKEYUP => bindings.release(key),
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        if matches!(key,0x10..=0x12|0x5b|0x5c|0xa0..=0xa5) {
                            return false;
                        }
                        let mods = modifiers();
                        let altgr = mods & 3 == 3 && held(VK_RMENU);
                        bindings.press(
                            key,
                            info.time,
                            mods,
                            altgr,
                            elevated_foreground,
                            |mut event| {
                                if let Event::Recording {
                                    event: RecordingEvent::Shortcut { keys },
                                    ..
                                } = &mut event
                                {
                                    localize_keycap(key, keys);
                                }
                                suppress_menu =
                                    matches!(event, Event::Hotkey { .. }) && mods & 9 != 0;
                                emit(events, stop, event)
                            },
                        )
                    }
                    _ => false,
                }
            });
            if claimed {
                // Match the tray hook. Without an intervening key, releasing
                // Win or Alt after a claimed action opens Start or a menu.
                if suppress_menu {
                    unsafe {
                        keybd_event(0xff, 0, 0, MARKER);
                        keybd_event(0xff, 0, KEYEVENTF_KEYUP, MARKER);
                    }
                }
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}
// Map just the keycap of an already approved display chord in the current
// window's layout. This does not consume or alter keyboard composition.
fn localize_keycap(key: u8, keys: &mut [String]) {
    if !matches!(key,b'A'..=b'Z'|b'0'..=b'9'|0xba..=0xc0|0xdb..=0xde) {
        return;
    }
    let Some(label) = keys.last_mut() else { return };
    let mapped = unsafe {
        let tid = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
        MapVirtualKeyExW(key.into(), MAPVK_VK_TO_CHAR, GetKeyboardLayout(tid))
    };
    if let Some(ch) = char::from_u32(mapped & 0xffff)
        && !ch.is_control()
        && !ch.is_whitespace()
    {
        *label = ch.to_string()
    }
}
unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let message = message as u32;
    if code == HC_ACTION as i32
        && matches!(
            message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
        )
    {
        let info = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        if info.dwExtraInfo != MARKER && info.flags & LLMHF_INJECTED == 0 {
            ACTIVE.with(|cell| {
                let Ok(state) = cell.try_borrow() else { return };
                let Some(hook) = state.as_ref() else { return };
                let POINT { x, y } = info.pt;
                if let Some(event) = mouse_event(&hook.bindings, message, x, y)
                    && is_elevated(pid(root_at(x, y)))
                {
                    emit(&hook.events, &hook.stop, event);
                }
            });
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, message as WPARAM, data) }
}

fn mouse_event(bindings: &Bindings, message: u32, x: i32, y: i32) -> Option<Event> {
    let button = match message {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let (token, area) = bindings.scroll?;
            return inside(area, x, y).then_some(Event::ManualWheel {
                token,
                horizontal: message == WM_MOUSEHWHEEL,
            });
        }
        WM_LBUTTONDOWN => 1,
        WM_RBUTTONDOWN => 2,
        WM_MBUTTONDOWN => 3,
        _ => return None,
    };
    let c = bindings
        .recording
        .filter(|c| c.clicks && inside(c.area, x, y))?;
    Some(Event::Recording {
        token: c.token,
        event: RecordingEvent::Click { x, y, button },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_wheel_notices_are_region_scoped_and_independent_of_click_effects() {
        let mut b = Bindings::default();
        assert!(mouse_event(&b, WM_MOUSEWHEEL, 10, 10).is_none());
        b.scroll = Some((7, [0, 0, 120, 100]));
        assert!(matches!(
            mouse_event(&b, WM_MOUSEHWHEEL, 10, 10),
            Some(Event::ManualWheel {
                token: 7,
                horizontal: true
            })
        ));
        assert!(matches!(
            mouse_event(&b, WM_MOUSEWHEEL, 10, 10),
            Some(Event::ManualWheel {
                token: 7,
                horizontal: false
            })
        ));
        assert!(mouse_event(&b, WM_MOUSEWHEEL, 120, 10).is_none());
        assert!(mouse_event(&b, WM_LBUTTONDOWN, 10, 10).is_none());
        b.recording = Some(Capture {
            token: 9,
            area: [10, 10, 120, 100],
            clicks: true,
            shortcuts: false,
        });
        assert!(matches!(
            mouse_event(&b, WM_RBUTTONDOWN, 10, 10),
            Some(Event::Recording { token: 9, .. })
        ));
        assert!(mouse_event(&b, WM_MOUSEMOVE, 10, 10).is_none());
        b.scroll = None;
        assert!(mouse_event(&b, WM_MOUSEWHEEL, 10, 10).is_none());
    }
}
