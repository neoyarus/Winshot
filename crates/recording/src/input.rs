//! Mouse clicks, shortcuts and pointer movement.
//!
//! The keyboard hook exists only when shortcut labels are requested. Without
//! Ctrl, Alt or Win, only named non-text commands can produce a label.

mod shapes;
mod streams;
use crate::{clock, config::Region, sidecar::SidecarWriter};
use anyhow::{Context, Result, anyhow};
use std::{
    cell::RefCell,
    sync::mpsc::{self, RecvTimeoutError},
    thread::{self, JoinHandle},
    time::Duration,
};
pub use streams::{Input, RecentInputs, RecordingScope};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, POINT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::PCWSTR;
use winshot_elevated::{RecordingEvent, command_keycap};

/// Screen coordinates on this thread become physical pixels on every monitor.
pub fn use_physical_pixels() {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn pointer() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

struct Handler {
    send: Box<dyn Fn(Input)>,
    keys: Keys,
}

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Low-level hooks on their own thread, removed when dropped.
pub struct Hooks {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hooks {
    pub fn start(
        mouse: bool,
        keyboard: bool,
        send: impl Fn(Input) + Send + 'static,
    ) -> Result<Self> {
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("winshot input".into())
            .spawn(move || {
                use_physical_pixels();
                HANDLER.set(Some(Handler {
                    send: Box::new(send),
                    keys: Keys::default(),
                }));
                let mut message = MSG::default();
                // Creates the message queue before anyone posts to it.
                let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
                match install(mouse, keyboard) {
                    Ok(hooks) => {
                        let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
                        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {}
                        drop(hooks);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
                HANDLER.set(None);
            })?;
        let thread_id = started
            .recv()
            .map_err(|_| anyhow!("the input thread stopped"))??;
        Ok(Self {
            thread_id,
            thread: Some(thread),
        })
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Installed(HHOOK);

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

fn install(mouse: bool, keyboard: bool) -> Result<Vec<Installed>> {
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }?;
    let mut hooks = Vec::new();
    for (wanted, kind, callback) in [
        (mouse, WH_MOUSE_LL, mouse_hook as HookFn),
        (keyboard, WH_KEYBOARD_LL, keyboard_hook as HookFn),
    ] {
        if wanted {
            let hook = unsafe { SetWindowsHookExW(kind, Some(callback), Some(module.into()), 0) }
                .context("clicks and shortcuts cannot be followed")?;
            hooks.push(Installed(hook));
        }
    }
    Ok(hooks)
}

type HookFn = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

fn with_handler(action: impl FnOnce(&mut Handler)) {
    HANDLER.with(|handler| {
        if let Ok(mut handler) = handler.try_borrow_mut()
            && let Some(handler) = handler.as_mut()
        {
            action(handler);
        }
    });
}

unsafe extern "system" fn mouse_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let button = match message.0 as u32 {
        WM_LBUTTONDOWN => Some(1),
        WM_RBUTTONDOWN => Some(2),
        WM_MBUTTONDOWN => Some(3),
        WM_XBUTTONDOWN => Some(4),
        _ => None,
    };
    if code >= 0
        && let Some(button) = button
    {
        let point = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) }.pt;
        with_handler(|handler| {
            (handler.send)(Input::local(RecordingEvent::Click {
                x: point.x,
                y: point.y,
                button,
            }))
        });
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn keyboard_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(message.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        with_handler(|handler| {
            if down {
                // Across an integrity change the local hook can miss a
                // modifier release. Reconcile before interpreting any key.
                handler
                    .keys
                    .refresh_modifiers(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 });
            }
            if let Some(keys) = handler.keys.press(key.vkCode, key.scanCode, down, key_name) {
                (handler.send)(Input::local(RecordingEvent::Shortcut { keys }));
            }
        });
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

/// Which modifiers are held. No other key is remembered, except the last one to ignore its repeats.
#[derive(Default)]
struct Keys {
    ctrl: [bool; 2],
    alt: [bool; 2],
    shift: [bool; 2],
    win: [bool; 2],
    repeating: Option<u32>,
}

impl Keys {
    fn refresh_modifiers(&mut self, held: impl Fn(VIRTUAL_KEY) -> bool) {
        let ctrl = [held(VK_LCONTROL), held(VK_RCONTROL)];
        let alt = [held(VK_LMENU), held(VK_RMENU)];
        let shift = [held(VK_LSHIFT), held(VK_RSHIFT)];
        let win = [held(VK_LWIN), held(VK_RWIN)];
        if (self.ctrl, self.alt, self.shift, self.win) != (ctrl, alt, shift, win) {
            self.repeating = None;
        }
        (self.ctrl, self.alt, self.shift, self.win) = (ctrl, alt, shift, win);
    }

    /// Returns the keys of a shortcut when this key completes one.
    fn press(
        &mut self,
        key: u32,
        scan: u32,
        down: bool,
        name: impl Fn(u32, u32) -> Option<String>,
    ) -> Option<Vec<String>> {
        let modifier = match VIRTUAL_KEY(key as u16) {
            VK_LSHIFT => Some(&mut self.shift[0]),
            VK_RSHIFT => Some(&mut self.shift[1]),
            VK_LCONTROL => Some(&mut self.ctrl[0]),
            VK_RCONTROL => Some(&mut self.ctrl[1]),
            VK_LMENU => Some(&mut self.alt[0]),
            VK_RMENU => Some(&mut self.alt[1]),
            VK_LWIN => Some(&mut self.win[0]),
            VK_RWIN => Some(&mut self.win[1]),
            _ => None,
        };
        if let Some(modifier) = modifier {
            *modifier = down;
            return None;
        }
        if !down {
            self.repeating = None;
            return None;
        }
        let held = |sides: [bool; 2]| sides[0] || sides[1];
        let (ctrl, alt, win) = (held(self.ctrl), held(self.alt), held(self.win));
        // AltGr arrives as Ctrl with the right Alt key, and types characters.
        if (self.alt[1] && self.ctrl[0] && !win) || self.repeating == Some(key) {
            return None;
        }
        let name = if ctrl || alt || win {
            name(key, scan)?
        } else {
            command_keycap(u8::try_from(key).ok()?)?.to_owned()
        };
        self.repeating = Some(key);
        let mut keys: Vec<String> = [
            (ctrl, "Ctrl"),
            (alt, "Alt"),
            (held(self.shift), "Shift"),
            (win, "Win"),
        ]
        .iter()
        .filter(|(held, _)| *held)
        .map(|(_, name)| (*name).to_owned())
        .collect();
        keys.push(name);
        Some(keys)
    }
}

const SPECIAL_KEYS: &[(VIRTUAL_KEY, &str)] = &[
    (VK_SPACE, "Space"),
    (VK_INSERT, "Insert"),
    (VK_SNAPSHOT, "Print Screen"),
    (VK_PAUSE, "Pause"),
];

fn key_name(key: u32, scan: u32) -> Option<String> {
    if let Some(name) = command_keycap(u8::try_from(key).ok()?) {
        return Some(name.into());
    }
    let vk = VIRTUAL_KEY(key as u16);
    if let Some((_, name)) = SPECIAL_KEYS.iter().find(|(code, _)| *code == vk) {
        return Some((*name).into());
    }
    let mut text = [0; 8];
    let count = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        // Flag 4 leaves the keyboard's own state alone, so accents typed next still work.
        ToUnicodeEx(
            key,
            scan,
            &[0; 256],
            &mut text,
            4,
            Some(GetKeyboardLayout(thread)),
        )
    };
    let text = String::from_utf16_lossy(&text[..count.unsigned_abs().min(8) as usize]);
    let text = text.trim_matches(|c: char| c.is_control() || c == '\0');
    (!text.trim().is_empty()).then(|| text.to_uppercase())
}

/// Samples the pointer every 8 ms and writes the sidecar on its own thread.
pub struct Tracker {
    send: Option<mpsc::Sender<Input>>,
    thread: Option<JoinHandle<Result<SidecarWriter>>>,
}

impl Tracker {
    /// `poll_buttons` finds clicks without a hook, when Windows refused one.
    pub fn start(
        mut sidecar: SidecarWriter,
        poll_buttons: bool,
        editable: Option<Region>,
    ) -> Result<Self> {
        let (send, inputs) = mpsc::channel::<Input>();
        let thread = thread::Builder::new()
            .name("winshot pointer".into())
            .spawn(move || {
                use_physical_pixels();
                let mut held = true;
                let mut images = editable.map(shapes::Sampler::new);
                loop {
                    match inputs.recv_timeout(Duration::from_millis(8)) {
                        Ok(input) => match input.event {
                            RecordingEvent::Click { x, y, .. } => {
                                sidecar.pointer(input.time, x, y, true)?;
                            }
                            RecordingEvent::Shortcut { keys } => {
                                sidecar.key(input.time, keys.join("+"))
                            }
                        },
                        Err(RecvTimeoutError::Timeout) => {
                            let Some((x, y)) = pointer() else { continue };
                            let down = poll_buttons
                                && [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                                    .iter()
                                    .any(|key| unsafe { GetAsyncKeyState(key.0.into()) } < 0);
                            let now = clock::now();
                            sidecar.pointer(now, x, y, down && !held)?;
                            if let Some(images) = images.as_mut() {
                                images.poll(now, &mut sidecar);
                            }
                            held = down;
                        }
                        Err(RecvTimeoutError::Disconnected) => return Ok(sidecar),
                    }
                }
            })?;
        Ok(Self {
            send: Some(send),
            thread: Some(thread),
        })
    }

    pub fn sender(&self) -> Option<mpsc::Sender<Input>> {
        self.send.clone()
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Ends once every sender is gone, so drop the hooks first.
    pub fn stop(mut self) -> Result<SidecarWriter> {
        self.send = None;
        let thread = self.thread.take().context("the pointer thread is gone")?;
        thread
            .join()
            .map_err(|_| anyhow!("the pointer thread stopped unexpectedly"))?
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        // Waits, so an abandoned sidecar is deleted before the caller goes on.
        self.send = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: u32 = 0x43;

    fn press(keys: &mut Keys, key: u32, down: bool) -> Option<Vec<String>> {
        keys.press(key, 0, down, |key, _| {
            Some(char::from_u32(key).unwrap().to_string())
        })
    }

    #[test]
    fn only_shortcuts_are_reported() {
        let never = |_, _| -> Option<String> { panic!("typed keys must not be looked up") };
        let mut keys = Keys::default();
        assert_eq!(keys.press(LETTER, 0, true, never), None);
        press(&mut keys, LETTER, false);
        press(&mut keys, VK_LSHIFT.0.into(), true);
        assert_eq!(keys.press(LETTER, 0, true, never), None);
        press(&mut keys, LETTER, false);

        press(&mut keys, VK_LCONTROL.0.into(), true);
        assert_eq!(
            press(&mut keys, LETTER, true).unwrap(),
            ["Ctrl", "Shift", "C"]
        );
        assert_eq!(press(&mut keys, LETTER, true), None, "repeat");
        press(&mut keys, LETTER, false);
        assert!(press(&mut keys, LETTER, true).is_some());
        press(&mut keys, LETTER, false);

        // AltGr + key types a character on many layouts.
        press(&mut keys, VK_RMENU.0.into(), true);
        assert_eq!(keys.press(LETTER, 0, true, never), None);
        press(&mut keys, VK_LCONTROL.0.into(), false);
        press(&mut keys, VK_LSHIFT.0.into(), false);
        assert_eq!(press(&mut keys, LETTER, true).unwrap(), ["Alt", "C"]);
    }

    #[test]
    fn a_release_over_an_administrator_window_cannot_turn_typing_into_shortcuts() {
        let mut keys = Keys::default();
        press(&mut keys, VK_LCONTROL.0.into(), true);
        assert_eq!(press(&mut keys, LETTER, true).unwrap(), ["Ctrl", "C"]);
        keys.refresh_modifiers(|_| false);
        assert!(
            keys.press(LETTER, 0, true, |_, _| panic!("plain typing"))
                .is_none()
        );
        keys.refresh_modifiers(|vk| vk == VK_LWIN);
        assert_eq!(press(&mut keys, LETTER, true).unwrap(), ["Win", "C"]);
        keys.refresh_modifiers(|vk| vk == VK_LCONTROL || vk == VK_RMENU);
        assert!(
            keys.press(LETTER, 0, true, |_, _| panic!("AltGr typing"))
                .is_none()
        );
    }

    #[test]
    fn navigation_and_function_keys_never_look_up_typed_characters() {
        let never = |_, _| -> Option<String> { panic!("unexpected text lookup") };
        let mut keys = Keys::default();
        for (key, label) in [
            (VK_TAB, "Tab"),
            (VK_F5, "F5"),
            (VK_LEFT, "←"),
            (VK_RETURN, "Enter"),
        ] {
            assert_eq!(keys.press(key.0.into(), 0, true, never).unwrap(), [label]);
            assert_eq!(keys.press(key.0.into(), 0, true, never), None, "repeat");
            assert_eq!(keys.press(key.0.into(), 0, false, never), None);
        }
        press(&mut keys, VK_LSHIFT.0.into(), true);
        assert_eq!(
            keys.press(VK_RIGHT.0.into(), 0, true, never).unwrap(),
            ["Shift", "→"]
        );
        assert_eq!(keys.press(VK_SPACE.0.into(), 0, true, never), None);
        assert_eq!(keys.press(LETTER, 0, true, never), None);
    }

    #[test]
    fn names_special_keys() {
        assert_eq!(key_name(VK_F12.0.into(), 0).unwrap(), "F12");
        assert_eq!(key_name(VK_RETURN.0.into(), 0).unwrap(), "Enter");
    }
}
