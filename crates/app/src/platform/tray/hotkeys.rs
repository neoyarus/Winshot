//! Global shortcuts. The optional administrator helper takes supported combinations while connected.
//! Locally, RegisterHotKey takes the ones it can. A combination Windows or another app
//! already owns (Win+Shift+S, a GPU driver's Ctrl+Shift+S) and PrtScn are claimed with a low-level
//! keyboard hook, which sees the key before the system acts on it.
//!
//! The hook only compares a key with the user's own shortcuts. Other keys pass straight through
//! and are never stored, logged or sent anywhere. It is installed only while a shortcut needs it,
//! on a thread of its own so that nothing else can delay typing.

mod helper;

use std::{cell::RefCell, collections::HashMap, io::Error, ptr::null_mut, thread::JoinHandle};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::action::{Action, Chord};

/// Posted to the tray window with a shortcut's id, as WM_HOTKEY is.
pub const HOOK_HOTKEY: u32 = WM_APP + 0x52;
/// Wakes the tray. The helper's shortcut ids arrive on a private channel.
pub const HELPER_HOTKEY: u32 = WM_APP + 0x55;

const ALT: u8 = 1;
const CTRL: u8 = 2;
const SHIFT: u8 = 4;
const WIN: u8 = 8;
const MAX_ID: i32 = 0xBFFF;

/// The shortcuts in force. Belongs to the tray thread, which owns the window.
pub struct Hotkeys {
    hwnd: HWND,
    armed: Vec<(Action, Chord)>,
    actions: HashMap<i32, Action>,
    helper: Option<helper::Bindings>,
    registered: Vec<i32>,
    hook: Option<Hook>,
    last_id: i32,
}

impl Hotkeys {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            armed: vec![],
            actions: HashMap::new(),
            helper: None,
            registered: vec![],
            hook: None,
            last_id: 0,
        }
    }

    pub fn action(&self, id: usize) -> Option<Action> {
        self.actions.get(&i32::try_from(id).ok()?).copied()
    }

    pub fn helper_actions(&self) -> Vec<Action> {
        self.helper.as_ref().map_or_else(Vec::new, |bindings| {
            bindings.pending(winshot_elevated::session_id())
        })
    }

    /// Replaces every shortcut when the settings or the helper connection change.
    pub fn arm(&mut self, wanted: Vec<(Action, Chord)>) {
        let session = winshot_elevated::session_id();
        if self.armed == wanted && self.helper.as_ref().map_or(0, |h| h.session) == session {
            return;
        }
        self.clear_local();
        let mut local = wanted
            .iter()
            .filter(|(_, chord)| chord.valid())
            .map(|&(action, chord)| (self.next_id(), action, chord))
            .collect();
        self.helper = helper::Bindings::install(self.hwnd, session, &mut local);
        let mut hooked = vec![];
        for (id, action, chord) in local {
            if chord.key_code == VK_SNAPSHOT as u8 {
                hooked.push((id, chord));
            } else {
                let modifiers = u32::from(chord.modifiers) | MOD_NOREPEAT;
                let done =
                    unsafe { RegisterHotKey(self.hwnd, id, modifiers, chord.key_code.into()) };
                if done != 0 {
                    self.registered.push(id);
                } else {
                    let error = Error::last_os_error();
                    if error.raw_os_error() != Some(ERROR_HOTKEY_ALREADY_REGISTERED as i32) {
                        eprintln!("Could not register {}: {error}", chord.label());
                        continue;
                    }
                    hooked.push((id, chord));
                }
            }
            self.actions.insert(id, action);
        }
        if !hooked.is_empty() {
            match Hook::start(self.hwnd, hooked) {
                Ok(hook) => self.hook = Some(hook),
                Err(error) => eprintln!("Could not install the shortcut hook: {error}"),
            }
        }
        self.armed = wanted;
    }

    pub fn clear(&mut self) {
        self.clear_local();
        if let Some(helper) = self.helper.take() {
            helper.clear();
        }
    }

    fn clear_local(&mut self) {
        self.hook = None;
        for id in self.registered.drain(..) {
            unsafe { UnregisterHotKey(self.hwnd, id) };
        }
        self.actions.clear();
        self.armed.clear();
    }

    /// Ids aren't reused soon, so a press still queued for an old shortcut can't run a new one.
    fn next_id(&mut self) -> i32 {
        loop {
            self.last_id = self.last_id % MAX_ID + 1;
            if !self.actions.contains_key(&self.last_id) {
                return self.last_id;
            }
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.clear();
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Swallow,
    Fire(i32),
}

/// Decides about one key event. `held` has only the user's own shortcut keys, while they are down.
struct Matcher {
    chords: Vec<(i32, Chord)>,
    held: Vec<(u32, u32)>,
}

impl Matcher {
    /// Windows' longest repeat delay is about 1 s. A later press means the release never got here,
    /// as when the lock screen came up in between.
    const REPEAT_MS: u32 = 1500;

    fn new(chords: Vec<(i32, Chord)>) -> Self {
        Self {
            chords,
            held: vec![],
        }
    }

    fn press(&mut self, key: u32, time: u32, modifiers: impl FnOnce() -> u8) -> Verdict {
        if !self
            .chords
            .iter()
            .any(|(_, c)| u32::from(c.key_code) == key)
        {
            return Verdict::Pass;
        }
        if let Some(index) = self.held.iter().position(|(held, _)| *held == key) {
            if time.wrapping_sub(self.held[index].1) < Self::REPEAT_MS {
                self.held[index].1 = time;
                return Verdict::Swallow;
            }
            self.held.swap_remove(index);
        }
        let modifiers = modifiers();
        let hit = self
            .chords
            .iter()
            .find(|(_, c)| u32::from(c.key_code) == key && c.modifiers == modifiers);
        match hit {
            Some(&(id, _)) => {
                self.held.push((key, time));
                Verdict::Fire(id)
            }
            None => Verdict::Pass,
        }
    }

    fn release(&mut self, key: u32) -> Verdict {
        match self.held.iter().position(|(held, _)| *held == key) {
            Some(index) => {
                self.held.swap_remove(index);
                Verdict::Swallow
            }
            None => Verdict::Pass,
        }
    }
}

struct Hook {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hook {
    fn start(target: HWND, chords: Vec<(i32, Chord)>) -> Result<Self, Error> {
        let target = target as isize;
        let (ready, started) = crossbeam_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("winshot-shortcuts".into())
            .spawn(move || hook_thread(target, chords, &ready))?;
        match started.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(Error::other("the thread stopped")),
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        while !thread.is_finished() {
            if unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = thread.join();
    }
}

thread_local! {
    static HOOK: RefCell<Option<(isize, Matcher)>> = const { RefCell::new(None) };
}

fn hook_thread(
    target: isize,
    chords: Vec<(i32, Chord)>,
    ready: &crossbeam_channel::Sender<Result<u32, Error>>,
) {
    HOOK.set(Some((target, Matcher::new(chords))));
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        // Creates the queue that WM_QUIT is posted to.
        PeekMessageW(&mut message, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard),
            GetModuleHandleW(std::ptr::null()),
            0,
        );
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

/// Marks the key press made below, so the hook ignores it.
const OWN_KEY: usize = 0x5753_4831; // "WSH1"
/// An unassigned key, the one PowerToys uses too.
const DUMMY_KEY: u8 = 0xFF;

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let event = &*(lparam as *const KBDLLHOOKSTRUCT);
            if event.dwExtraInfo != OWN_KEY && handle(wparam as u32, event) {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

/// Whether to keep the key from Windows and other apps.
fn handle(message: u32, event: &KBDLLHOOKSTRUCT) -> bool {
    let mut modifiers = 0;
    let decision = HOOK.with(|hook| {
        // Injecting a key below can call this again, so the borrow ends here.
        let mut hook = hook.try_borrow_mut().ok()?;
        let (target, matcher) = hook.as_mut()?;
        let verdict = match message {
            WM_KEYDOWN | WM_SYSKEYDOWN => matcher.press(event.vkCode, event.time, || {
                modifiers = held_modifiers();
                modifiers
            }),
            WM_KEYUP | WM_SYSKEYUP => matcher.release(event.vkCode),
            _ => Verdict::Pass,
        };
        Some((*target, verdict))
    });
    match decision {
        None | Some((_, Verdict::Pass)) => false,
        Some((_, Verdict::Swallow)) => true,
        Some((target, Verdict::Fire(id))) => {
            unsafe {
                if modifiers & (WIN | ALT) != 0 {
                    // Without a key in between, letting go of Win opens Start and Alt the app's menu.
                    keybd_event(DUMMY_KEY, 0, 0, OWN_KEY);
                    keybd_event(DUMMY_KEY, 0, KEYEVENTF_KEYUP, OWN_KEY);
                }
                PostMessageW(target as HWND, HOOK_HOTKEY, id as WPARAM, 0);
            }
            true
        }
    }
}

fn held_modifiers() -> u8 {
    [
        (VK_CONTROL, CTRL),
        (VK_MENU, ALT),
        (VK_SHIFT, SHIFT),
        (VK_LWIN, WIN),
        (VK_RWIN, WIN),
    ]
    .into_iter()
    .filter(|(key, _)| unsafe { GetAsyncKeyState((*key).into()) } < 0)
    .fold(0, |all, (_, flag)| all | flag)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u32 = b'S' as u32;
    const PRINT: u32 = 0x2C;

    fn matcher() -> Matcher {
        Matcher::new(vec![(7, Chord::new(0x2C, 0)), (8, Chord::new(b'S', 12))])
    }

    #[test]
    fn modifier_values_match_windows() {
        assert_eq!(
            [ALT, CTRL, SHIFT, WIN].map(u32::from),
            [MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN]
        );
    }

    #[test]
    fn only_exact_chords_are_claimed() {
        let mut m = matcher();
        assert_eq!(m.press(S, 0, || SHIFT | WIN), Verdict::Fire(8));
        assert_eq!(m.release(S), Verdict::Swallow);
        assert_eq!(m.release(S), Verdict::Pass);
        for modifiers in [0, SHIFT, WIN, CTRL | SHIFT | WIN, ALT | SHIFT | WIN] {
            assert_eq!(m.press(S, 0, || modifiers), Verdict::Pass);
            assert_eq!(m.release(S), Verdict::Pass);
        }
        assert_eq!(m.press(PRINT, 0, || ALT), Verdict::Pass);
        assert_eq!(m.press(PRINT, 0, || 0), Verdict::Fire(7));
    }

    #[test]
    fn other_keys_are_not_looked_at_or_kept() {
        let mut m = matcher();
        for key in (1..255).filter(|key| ![S, PRINT].contains(key)) {
            assert_eq!(m.press(key, 0, || unreachable!()), Verdict::Pass);
            assert_eq!(m.release(key), Verdict::Pass);
        }
        assert_eq!(m.press(S, 0, || 0), Verdict::Pass);
        assert!(m.held.is_empty());
    }

    #[test]
    fn repeats_fire_once() {
        let mut m = matcher();
        let start = u32::MAX - 100;
        assert_eq!(m.press(S, start, || SHIFT | WIN), Verdict::Fire(8));
        // Also across the wrap of the tick count, and once the modifiers are up.
        for step in [500, 1000, 2400] {
            let time = start.wrapping_add(step);
            assert_eq!(m.press(S, time, || unreachable!()), Verdict::Swallow);
        }
        assert_eq!(m.release(S), Verdict::Swallow);
        assert_eq!(m.press(S, start, || SHIFT | WIN), Verdict::Fire(8));
    }

    #[test]
    fn a_missed_release_does_not_block_the_key() {
        let mut m = matcher();
        assert_eq!(m.press(PRINT, 0, || 0), Verdict::Fire(7));
        assert_eq!(m.press(PRINT, 60_000, || 0), Verdict::Fire(7));
        assert_eq!(m.press(PRINT, 120_000, || CTRL), Verdict::Pass);
        assert!(m.held.is_empty());
    }

    #[test]
    fn ids_are_not_reused_at_once() {
        let mut keys = Hotkeys::new(null_mut());
        assert_eq!([keys.next_id(), keys.next_id()], [1, 2]);
        keys.last_id = MAX_ID - 1;
        keys.actions.insert(1, Action::Area);
        assert_eq!([keys.next_id(), keys.next_id()], [MAX_ID, 2]);
        assert_eq!(keys.action(1), Some(Action::Area));
        assert_eq!(keys.action(usize::MAX), None);
    }
}
