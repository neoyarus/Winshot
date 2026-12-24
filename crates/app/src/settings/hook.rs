//! Reads the next global shortcut. Windows keeps combinations such as Win+Shift+S and PrtScn from ordinary windows,
//! so a low-level keyboard hook takes them first.
//!
//! The hook exists only while a shortcut is being recorded, and looks only at keys pressed in the settings window.
//! It stays until every key it took is up again. Otherwise the repeats of a held key would run the new shortcut.
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use std::{
    cell::RefCell,
    io::{Error, Result},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The modifiers now held, as `MOD_*` flags.
    Modifiers(u8),
    Key {
        code: u8,
        modifiers: u8,
    },
}

/// The keys that are down, by virtual key code.
#[derive(Default)]
struct Keys {
    /// Down since before the hook. Windows knows about these, so it must also see them released.
    outside: Vec<u32>,
    taken: Vec<u32>,
}

impl Keys {
    fn modifiers(&self) -> u8 {
        self.outside
            .iter()
            .chain(&self.taken)
            .fold(0, |all, key| all | modifier(*key))
    }

    /// Whether to keep the event from Windows, and what to report.
    fn event(&mut self, key: u32, down: bool) -> (bool, Option<Press>) {
        // Unassigned codes, which other tools send as a dummy, and characters sent by programs.
        if key == 0 || key >= 0xFF || key == u32::from(VK_PACKET) {
            return (false, None);
        }
        if !down {
            if let Some(index) = self.taken.iter().position(|k| *k == key) {
                self.taken.swap_remove(index);
            } else if let Some(index) = self.outside.iter().position(|k| *k == key) {
                self.outside.swap_remove(index);
                return (
                    false,
                    (modifier(key) != 0).then(|| Press::Modifiers(self.modifiers())),
                );
            } else {
                return (false, None);
            }
            return (
                true,
                (modifier(key) != 0).then(|| Press::Modifiers(self.modifiers())),
            );
        }
        if self.outside.contains(&key) {
            return (false, None);
        }
        if self.taken.contains(&key) {
            return (true, None);
        }
        self.taken.push(key);
        let modifiers = self.modifiers();
        let press = if modifier(key) != 0 {
            Press::Modifiers(modifiers)
        } else {
            Press::Key {
                code: key as u8,
                modifiers,
            }
        };
        (true, Some(press))
    }
}

fn modifier(key: u32) -> u8 {
    match key as VIRTUAL_KEY {
        VK_LMENU | VK_RMENU | VK_MENU => 1,
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => 2,
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => 4,
        VK_LWIN | VK_RWIN => 8,
        _ => 0,
    }
}

struct State {
    window: isize,
    keys: Keys,
    presses: Sender<Press>,
    idle: Arc<AtomicBool>,
    wake: Box<dyn Fn()>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct KeyHook {
    presses: Receiver<Press>,
    idle: Arc<AtomicBool>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl KeyHook {
    /// `wake` runs on the hook's thread after each press.
    pub fn start(window: HWND, wake: impl Fn() + Send + 'static) -> Result<Self> {
        let window = window as isize;
        let idle = Arc::new(AtomicBool::new(true));
        let (sender, presses) = unbounded();
        let (ready, started) = bounded(1);
        let shared = idle.clone();
        let thread = std::thread::Builder::new()
            .name("winshot-shortcut-recorder".into())
            .spawn(move || {
                let outside = [
                    VK_LMENU,
                    VK_RMENU,
                    VK_LCONTROL,
                    VK_RCONTROL,
                    VK_LSHIFT,
                    VK_RSHIFT,
                    VK_LWIN,
                    VK_RWIN,
                ]
                .into_iter()
                .filter(|key| unsafe { GetAsyncKeyState((*key).into()) } < 0)
                .map(u32::from)
                .collect();
                let keys = Keys {
                    outside,
                    taken: vec![],
                };
                STATE.set(Some(State {
                    window,
                    keys,
                    presses: sender,
                    idle: shared,
                    wake: Box::new(wake),
                }));
                run(&ready);
            })?;
        let thread_id = started
            .recv()
            .map_err(|_| Error::other("the shortcut recorder stopped"))??;
        Ok(Self {
            presses,
            idle,
            thread_id,
            thread: Some(thread),
        })
    }

    pub fn next(&self) -> Option<Press> {
        self.presses.try_recv().ok()
    }

    /// Whether every key that was taken is up again.
    pub fn is_idle(&self) -> bool {
        self.idle.load(Ordering::Acquire)
    }
}

impl Drop for KeyHook {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // Its message queue exists since before `start` returned.
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
            let _ = thread.join();
        }
    }
}

fn run(ready: &Sender<Result<u32>>) {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        PeekMessageW(&mut message, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), GetModuleHandleW(null()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(Error::last_os_error()));
            return;
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
        UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn keyboard(code: i32, message: WPARAM, event: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let key = (*(event as *const KBDLLHOOKSTRUCT)).vkCode;
            if take(key, matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, message, event)
    }
}

fn take(key: u32, down: bool) -> bool {
    STATE.with_borrow_mut(|state| {
        let Some(state) = state else { return false };
        // Releases still count elsewhere, so no key is left looking pressed.
        if down && unsafe { GetForegroundWindow() } as isize != state.window {
            return false;
        }
        let (swallow, press) = state.keys.event(key, down);
        state
            .idle
            .store(state.keys.taken.is_empty(), Ordering::Release);
        if let Some(press) = press {
            let _ = state.presses.send(press);
        }
        if swallow {
            (state.wake)();
        }
        swallow
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u32 = b'S' as u32;
    const SHIFT: u32 = VK_LSHIFT as u32;
    const WIN: u32 = VK_LWIN as u32;

    #[test]
    fn a_windows_chord_is_read_and_kept_from_windows() {
        let mut keys = Keys::default();
        assert_eq!(keys.event(WIN, true), (true, Some(Press::Modifiers(8))));
        assert_eq!(keys.event(SHIFT, true), (true, Some(Press::Modifiers(12))));
        assert_eq!(
            keys.event(S, true),
            (
                true,
                Some(Press::Key {
                    code: b'S',
                    modifiers: 12
                })
            )
        );
        assert_eq!(
            keys.event(S, true),
            (true, None),
            "a repeat is taken but not reported"
        );
        assert_eq!(keys.event(WIN, false), (true, Some(Press::Modifiers(4))));
        assert_eq!(keys.event(S, false), (true, None));
        assert!(!keys.taken.is_empty());
        keys.event(SHIFT, false);
        assert!(keys.taken.is_empty());
    }

    #[test]
    fn a_modifier_held_before_is_released_for_windows() {
        let mut keys = Keys {
            outside: vec![SHIFT],
            taken: vec![],
        };
        assert_eq!(
            keys.event(0x70, true),
            (
                true,
                Some(Press::Key {
                    code: 0x70,
                    modifiers: 4
                })
            )
        );
        assert_eq!(keys.event(SHIFT, false), (false, Some(Press::Modifiers(0))));
        assert_eq!(
            keys.event(b'A'.into(), false),
            (false, None),
            "a press from before the hook"
        );
    }

    #[test]
    fn both_sides_count_until_the_last_is_up() {
        let mut keys = Keys::default();
        keys.event(SHIFT, true);
        keys.event(VK_RSHIFT.into(), true);
        assert_eq!(keys.event(SHIFT, false).1, Some(Press::Modifiers(4)));
        assert_eq!(
            keys.event(VK_RSHIFT.into(), false).1,
            Some(Press::Modifiers(0))
        );
    }

    #[test]
    fn dummy_keys_pass() {
        let mut keys = Keys::default();
        for key in [0, 0xFF, u32::from(VK_PACKET)] {
            assert_eq!(keys.event(key, true), (false, None));
        }
        assert!(keys.taken.is_empty());
    }
}
