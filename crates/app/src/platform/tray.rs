//! The notification area icon and its menu, global shortcuts, and the single running instance.
//!
//! All of it lives on one background thread with a hidden window, so a busy UI can't delay a
//! shortcut or leave a dead icon behind. The app only hears [`Request`]s, and reports what the menu
//! and icon should show with [`Tray::refresh`].

mod dialog;
mod hotkeys;
mod icon;
mod instance;
mod menu;
mod promotion;

use anyhow::{Result, anyhow, ensure};
use std::{
    cell::{Cell, RefCell},
    io::Error,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::null_mut,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
};
use windows_sys::core::w;
use winshot_resources::{APP_NAME, tr};

use super::wide;
use crate::{
    action::{Action, Request},
    preferences::Prefs,
};

/// What the menu, icon and shortcuts depend on.
#[derive(Clone, Debug)]
pub struct MenuState {
    pub prefs: Prefs,
    /// Shows a stop icon, even if the icon is hidden, and a click on it sends [`Action::Stop`].
    pub recording: bool,
    /// Available only after the single-instance check. Open the index on
    /// demand so hotkey changes never read screenshot files.
    pub history: Option<winshot_storage::History>,
    /// Releases every global shortcut, so that Settings can be given one.
    pub suspended: bool,
}

/// The running tray icon. Dropping it removes the icon and shortcuts and lets another instance start.
pub struct Tray {
    hwnd: isize,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    pub(crate) fn forward_existing(args: &[String]) -> Result<bool> {
        instance::forward_existing(instance::MUTEX, instance::TITLE, args)
    }

    /// Starts the tray, or returns `None` if Winshot already runs and was given `args`.
    ///
    /// `on_event` is called on the tray's thread and should only pass the request on. It gets
    /// `args` first, if there are any.
    pub fn start(
        args: Vec<String>,
        state: MenuState,
        on_event: impl Fn(Request) + Send + Sync + 'static,
    ) -> Result<Option<Self>> {
        let names = Names {
            mutex: instance::MUTEX.into(),
            title: instance::TITLE.into(),
            desktop: true,
        };
        Self::launch(names, args, state, on_event)
    }

    fn launch(
        names: Names,
        args: Vec<String>,
        state: MenuState,
        on_event: impl Fn(Request) + Send + Sync + 'static,
    ) -> Result<Option<Self>> {
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            on_event: Box::new(on_event),
            sync_posted: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            confirming: AtomicBool::new(false),
            document_focused: AtomicBool::new(false),
            shutdown_pending: AtomicBool::new(false),
            previous: AtomicIsize::new(0),
        });
        let (ready, started) = crossbeam_channel::bounded(1);
        let ui_thread = unsafe { GetCurrentThreadId() };
        let thread = std::thread::Builder::new().name("winshot-tray".into());
        let thread = thread.spawn({
            let shared = shared.clone();
            move || run(&names, args, shared, ui_thread, &ready)
        })?;
        match started.recv() {
            Ok(Ok(Some(hwnd))) => Ok(Some(Self {
                hwnd,
                shared,
                thread: Some(thread),
            })),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(anyhow!("The tray icon could not be started")),
        }
    }

    /// Applies new settings or a new recording state. Returns at once.
    pub fn refresh(&self, state: MenuState) {
        *self.shared.state() = state;
        self.shared.post_sync(self.hwnd as HWND);
    }

    pub(crate) fn promote_on_first_launch(&self, prefs: &mut Prefs) {
        if promotion::first_launch(prefs) {
            unsafe { PostMessageW(self.hwnd as HWND, FIRST_LAUNCH, 0, 0) };
        }
    }

    /// Keep the tray thread responsive while the UI is in a save dialog.
    pub(crate) fn protect_pending_work(&self, pending: bool) {
        self.shared
            .shutdown_pending
            .store(pending, Ordering::Release);
    }

    /// Ctrl+Shift+S belongs to the active overlay or editor. Keep all the
    /// unrelated capture bindings available while the user is editing.
    pub fn document_focused(&self, focused: bool) {
        if self.shared.document_focused.swap(focused, Ordering::AcqRel) != focused {
            self.shared.post_sync(self.hwnd as HWND);
        }
    }

    /// The other app's window that was in front when the menu was opened for the latest request, or
    /// null. While that request is handled, the foreground window is the tray's hidden one.
    pub fn take_previous_window(&self) -> HWND {
        self.shared.previous.swap(0, Ordering::Relaxed) as HWND
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return;
        };
        while !thread.is_finished() {
            if unsafe { PostMessageW(self.hwnd as HWND, STOP, 0, 0) } != 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // A callback that drops the tray is on its thread already.
        if thread.thread().id() != std::thread::current().id() {
            let _ = thread.join();
        }
    }
}

const TRAY: u32 = WM_APP + 0x51;
const SYNC: u32 = WM_APP + 0x53;
const STOP: u32 = WM_APP + 0x54;
const FIRST_LAUNCH: u32 = WM_APP + 0x56;
const PROMOTED: u32 = WM_APP + 0x57;
const ICON_ID: u32 = 1;
const RETRY_TIMER: usize = 1;
const RETRIES: u32 = 30;
const KEY_SELECT: u32 = NIN_SELECT | 1; // NIN_KEYSELECT

struct Names {
    mutex: String,
    title: String,
    /// Off in tests: no icon, menu or shortcuts, which would be the user's real ones.
    desktop: bool,
}

struct Shared {
    state: Mutex<MenuState>,
    on_event: Box<dyn Fn(Request) + Send + Sync>,
    sync_posted: AtomicBool,
    stopping: AtomicBool,
    confirming: AtomicBool,
    document_focused: AtomicBool,
    shutdown_pending: AtomicBool,
    previous: AtomicIsize,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, MenuState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, request: Request) {
        if self.stopping.load(Ordering::Acquire) {
            return;
        }
        // A panic can't unwind through a window procedure.
        if catch_unwind(AssertUnwindSafe(|| (self.on_event)(request))).is_err() {
            eprintln!("A tray request failed");
        }
    }

    fn post_sync(&self, hwnd: HWND) {
        if !self.sync_posted.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(hwnd, SYNC, 0, 0) } == 0
        {
            self.sync_posted.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone, PartialEq)]
struct Look {
    symbol: String,
    size: u32,
    dark: bool,
}

/// State of the hidden window. Windows can call the window procedure again from within most API
/// calls, so nothing here stays borrowed across one that sends messages.
struct Window {
    hwnd: HWND,
    ui_thread: u32,
    desktop: bool,
    shared: Arc<Shared>,
    taskbar_created: u32,
    hotkeys: RefCell<hotkeys::Hotkeys>,
    icon: RefCell<Option<(Look, icon::Icon)>>,
    added: Cell<bool>,
    retries: Cell<u32>,
    menu_open: Cell<bool>,
    /// Requests that wait for the menu to close.
    pending: RefCell<Vec<Request>>,
}

fn run(
    names: &Names,
    mut args: Vec<String>,
    shared: Arc<Shared>,
    ui_thread: u32,
    ready: &crossbeam_channel::Sender<Result<Option<isize>>>,
) {
    // Menu positions and icon sizes are in pixels, whatever the app has set up so far.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Released last, when a replacement can have the shortcuts and icon.
    let _instance = match instance::claim(&names.mutex, &names.title, &args) {
        Ok(Some(instance)) => instance,
        Ok(None) => return drop(ready.send(Ok(None))),
        Err(error) => return drop(ready.send(Err(error))),
    };
    let hwnd = match create_window(&names.title) {
        Ok(hwnd) => hwnd,
        Err(error) => return drop(ready.send(Err(error))),
    };
    let window = Box::new(Window {
        hwnd,
        ui_thread,
        desktop: names.desktop,
        shared,
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        hotkeys: RefCell::new(hotkeys::Hotkeys::new(hwnd)),
        icon: RefCell::new(None),
        added: Cell::new(false),
        retries: Cell::new(0),
        menu_open: Cell::new(false),
        pending: RefCell::new(vec![]),
    });
    unsafe {
        // Explorer isn't elevated, so an elevated Winshot has to let its message in.
        ChangeWindowMessageFilterEx(hwnd, window.taskbar_created, MSGFLT_ALLOW, null_mut());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&raw const *window) as isize);
    }
    window.shared.post_sync(hwnd);
    let _ = ready.send(Ok(Some(hwnd as isize)));
    args.retain(|arg| arg != instance::RELAUNCH);
    if !args.is_empty() {
        window.shared.send(Request::Args(args));
    }

    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while !window.shared.stopping.load(Ordering::Acquire)
            && GetMessageW(&mut message, null_mut(), 0, 0) > 0
        {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        window.hotkeys.borrow_mut().clear();
        window.remove_icon();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        DestroyWindow(hwnd);
    }
}

/// A top-level window that is never shown. A message-only one would miss TaskbarCreated.
fn create_window(title: &str) -> Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let class_name = w!("Winshot.Tray");
        let mut class: WNDCLASSEXW = std::mem::zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(window_proc);
        class.hInstance = module;
        class.lpszClassName = class_name;
        let registered =
            RegisterClassExW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
        ensure!(registered, "{}", Error::last_os_error());
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            wide(title).as_ptr(),
            WS_POPUP,
            -32000,
            -32000,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            std::ptr::null(),
        );
        ensure!(!hwnd.is_null(), "{}", Error::last_os_error());
        Ok(hwnd)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let window = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window).as_ref();
        window
            .and_then(|window| window.handle(message, wparam, lparam))
            .unwrap_or_else(|| DefWindowProcW(hwnd, message, wparam, lparam))
    }
}

impl Window {
    /// `None` leaves the message to Windows.
    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match message {
            WM_INITMENUPOPUP => menu::initialize(wparam as HMENU),
            WM_HOTKEY | hotkeys::HOOK_HOTKEY => {
                let action = self.hotkeys.borrow().action(wparam);
                if let Some(action) = action {
                    self.shortcut(action);
                }
            }
            hotkeys::HELPER_HOTKEY => {
                let actions = self.hotkeys.borrow().helper_actions();
                for action in actions {
                    self.shortcut(action);
                }
            }
            TRAY => match lparam as u32 & 0xFFFF {
                NIN_SELECT | KEY_SELECT | WM_CONTEXTMENU => self.clicked(POINT {
                    x: i32::from(wparam as i16),
                    y: i32::from((wparam >> 16) as i16),
                }),
                _ => {}
            },
            SYNC => self.sync(),
            FIRST_LAUNCH => self.promote(),
            PROMOTED if self.added.get() => {
                self.remove_icon();
                self.sync();
            }
            WM_TIMER if wparam == RETRY_TIMER => {
                unsafe { KillTimer(self.hwnd, RETRY_TIMER) };
                self.sync();
            }
            STOP => {
                // The loop in `run` sees the flag once the menu, if any, has returned.
                if self.shared.stopping.load(Ordering::Acquire) && self.menu_open.get() {
                    unsafe { EndMenu() };
                }
            }
            WM_COPYDATA => {
                let args = unsafe { instance::receive(lparam) };
                // The sender waits for the answer, but not for the app.
                unsafe { ReplyMessage(args.is_some().into()) };
                if let Some(args) = args {
                    self.emit(Request::Args(args));
                }
                return Some(1);
            }
            // The installer and taskkill close top-level windows to quit an app.
            WM_CLOSE => self.emit(Request::Action(Action::Quit)),
            WM_QUERYENDSESSION => {
                // Ask the UI to finish recordings, drain history and media writes
                // and resolve any unsaved documents before Windows tears us down.
                let busy = self.shared.state().recording
                    || self.shared.shutdown_pending.load(Ordering::Acquire);
                if busy {
                    self.shared.send(Request::Action(Action::Quit));
                }
                return Some((!busy).into());
            }
            WM_ENDSESSION if wparam != 0 => {
                // Windows may end the process when this returns.
                self.shared.send(Request::Action(Action::Quit));
                let start = Instant::now();
                while !self.shared.stopping.load(Ordering::Acquire)
                    && start.elapsed() < Duration::from_secs(4)
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.shared.post_sync(self.hwnd);
                return None;
            }
            _ if message == self.taskbar_created && message != 0 => {
                self.added.set(false);
                self.retries.set(0);
                self.shared.post_sync(self.hwnd);
            }
            _ => return None,
        }
        Some(0)
    }

    fn shortcut(&self, action: Action) {
        // Settings can suspend shortcuts before the queued SYNC has released them.
        if self.shared.state().suspended || !dialog::allow_shortcut(self.ui_thread) {
            return;
        }
        self.emit(Request::Action(action));
    }

    /// Passes a request on, after closing the menu so that it can't end up in a screenshot.
    fn emit(&self, request: Request) {
        if self.menu_open.get() {
            self.pending.borrow_mut().push(request);
            unsafe { EndMenu() };
        } else {
            self.shared.previous.store(0, Ordering::Relaxed);
            self.shared.send(request);
        }
    }

    fn clicked(&self, anchor: POINT) {
        if self.menu_open.get() || !self.desktop {
            return;
        }
        if self.shared.state().recording {
            self.emit(Request::Action(Action::Stop));
            return;
        }
        let state = self.shared.state().clone();
        let previous = unsafe { GetForegroundWindow() };
        self.menu_open.set(true);
        let chosen = menu::show(self.hwnd, &state, anchor);
        self.menu_open.set(false);

        let pending = self.pending.take();
        if chosen.is_none() && pending.is_empty() {
            unsafe {
                // Dismissed: give the keyboard back, unless the user already went elsewhere.
                if is_external(previous) && GetForegroundWindow() == self.hwnd {
                    SetForegroundWindow(previous);
                }
            }
            return;
        }
        let previous = if !previous.is_null() && !is_taskbar(previous) {
            previous as isize
        } else {
            0
        };
        self.shared.previous.store(previous, Ordering::Relaxed);
        for request in chosen.into_iter().chain(pending) {
            if request == Request::Action(Action::ClearHistory) {
                self.confirm_clear();
            } else {
                self.shared.send(request);
            }
        }
    }

    /// The menu asks before it clears the history, as opposed to the shortcut. A thread of its own
    /// keeps the tray and shortcuts working in the meantime.
    fn confirm_clear(&self) {
        if self.shared.confirming.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = self.shared.clone();
        let thread = std::thread::Builder::new().name("winshot-confirm".into());
        let started = thread.spawn(move || {
            let clear = super::confirm_clear_history(null_mut());
            shared.confirming.store(false, Ordering::Release);
            if clear {
                shared.send(Request::Action(Action::ClearHistory));
            }
        });
        if started.is_err() {
            self.shared.confirming.store(false, Ordering::Release);
        }
    }

    fn promote(&self) {
        if !self.desktop || !self.added.get() || !promotion::windows_11() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let hwnd = self.hwnd as isize;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            for attempt in 0..=5 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_secs(1));
                }
                if shared.stopping.load(Ordering::Acquire) {
                    return;
                }
                match promotion::promote(&exe) {
                    Ok(false) => continue,
                    Ok(true) => unsafe { PostMessageW(hwnd as HWND, PROMOTED, 0, 0) },
                    Err(_) => 0,
                };
                return;
            }
        });
    }

    /// Brings the shortcuts and icon in line with the state. Only runs from posted messages, so it
    /// isn't called again while it waits for Explorer.
    fn sync(&self) {
        self.shared.sync_posted.store(false, Ordering::Release);
        if !self.desktop {
            return;
        }
        let (symbol, recording, visible, bindings) = {
            let state = self.shared.state();
            let symbol = if state.recording {
                "stop.circle.fill"
            } else {
                icon::preferred(&state.prefs)
            };
            (
                symbol.to_owned(),
                state.recording,
                state.recording || !state.prefs.flag("hideMenuBarIcon", false),
                wanted(&state, self.shared.document_focused.load(Ordering::Acquire)),
            )
        };
        self.hotkeys.borrow_mut().arm(bindings);
        if !visible {
            self.remove_icon();
            return;
        }

        let look = Look {
            symbol,
            size: icon::small_size(None),
            dark: icon::taskbar_dark(),
        };
        let current = self.icon.borrow().as_ref().map(|(look, _)| look.clone());
        let mut replaced = None;
        if current.as_ref() != Some(&look) {
            let color = if look.dark { [255; 4] } else { [0, 0, 0, 255] };
            match icon::tray(&look.symbol, look.size, color) {
                Some(icon) => replaced = self.icon.replace(Some((look, icon))),
                None => eprintln!("Could not draw the tray icon"),
            }
        }
        self.show_icon(if recording {
            tr("Stop Recording")
        } else {
            APP_NAME.to_owned()
        });
        // Only now is the old icon out of use.
        drop(replaced);
    }

    fn icon_data(&self, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uFlags: flags,
            uCallbackMessage: TRAY,
            Anonymous: NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            },
            ..Default::default()
        }
    }

    fn show_icon(&self, tip: String) {
        let Some(icon) = self.icon.borrow().as_ref().map(|(_, icon)| icon.0) else {
            return;
        };
        let mut data = self.icon_data(NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP);
        data.hIcon = icon;
        copy_text(&mut data.szTip, &tip);
        unsafe {
            if self.added.get() && Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
                return;
            }
            // Adding can time out after it worked, and TaskbarCreated also comes when only the
            // scale changed. The icon is already there then.
            let added =
                Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
            self.added.set(added);
            if added {
                self.retries.set(0);
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            } else if self.retries.get() < RETRIES {
                // Explorer is often too busy right after sign-in.
                self.retries.set(self.retries.get() + 1);
                SetTimer(self.hwnd, RETRY_TIMER, 2000, None);
            }
        }
    }

    fn remove_icon(&self) {
        unsafe {
            KillTimer(self.hwnd, RETRY_TIMER);
            if self.added.replace(false) {
                Shell_NotifyIconW(NIM_DELETE, &self.icon_data(0));
            }
        }
    }
}

/// The shortcuts that should be in force.
fn wanted(state: &MenuState, document: bool) -> Vec<(Action, crate::action::Chord)> {
    if state.suspended {
        return vec![];
    }
    state
        .prefs
        .bindings()
        .into_iter()
        .flat_map(|(action, chords)| chords.into_iter().map(move |chord| (action, chord)))
        .filter(|(_, chord)| !document || *chord != crate::action::Chord::new(b'S', 6))
        .collect()
}

/// Fills a fixed UTF-16 field, always with a terminator and never with half a character.
fn copy_text(field: &mut [u16], text: &str) {
    field.fill(0);
    let mut used = 0;
    for c in text.chars() {
        if used + c.len_utf16() >= field.len() {
            break;
        }
        used += c.encode_utf16(&mut field[used..]).len();
    }
}

fn is_external(hwnd: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        !hwnd.is_null()
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid != GetCurrentProcessId()
            && IsWindowVisible(hwnd) != 0
    }
}

/// Clicking the icon can bring the taskbar itself to the front.
fn is_taskbar(hwnd: HWND) -> bool {
    let mut name = [0; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
    ]
    .contains(&name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::{Receiver, unbounded};

    const WAIT: Duration = Duration::from_secs(5);

    fn names(test: &str) -> Names {
        let id = format!("Winshot.Test.{}.{test}", std::process::id());
        Names {
            mutex: format!(r"Local\{id}.Mutex"),
            title: format!("{id}.Window"),
            desktop: false,
        }
    }

    fn state(recording: bool) -> MenuState {
        MenuState {
            prefs: Prefs::default(),
            recording,
            history: None,
            suspended: false,
        }
    }

    fn start(test: &str, args: &[&str]) -> (Result<Option<Tray>>, Receiver<Request>) {
        let (send, receive) = unbounded();
        let args = args.iter().map(|arg| (*arg).to_owned()).collect();
        let tray = Tray::launch(names(test), args, state(false), move |request| {
            let _ = send.send(request);
        });
        (tray, receive)
    }

    fn args(args: &[&str]) -> Request {
        Request::Args(args.iter().map(|arg| (*arg).to_owned()).collect())
    }

    #[test]
    fn second_launch_forwards() {
        let (first, events) = start("forward", &["--settings"]);
        let first = first.unwrap().unwrap();
        assert_eq!(events.recv_timeout(WAIT), Ok(args(&["--settings"])));

        let (second, own) = start("forward", &["winshot://record", r"C:\ä 😀.png"]);
        assert!(second.unwrap().is_none());
        assert_eq!(
            events.recv_timeout(WAIT),
            Ok(args(&["winshot://record", r"C:\ä 😀.png"]))
        );
        let (third, _) = start("forward", &[]);
        assert!(third.unwrap().is_none());
        assert_eq!(events.recv_timeout(WAIT), Ok(args(&["--reopen"])));
        assert!(own.is_empty());

        // Dropping it makes room for the next one.
        drop(first);
        assert!(instance::find(&names("forward").title).is_null());
        let (next, events) = start("forward", &[]);
        assert!(next.unwrap().is_some());
        assert!(events.is_empty());
    }

    #[test]
    fn early_forwarding_only_sends_to_a_running_instance() -> Result<()> {
        let name = names("early-forward");
        let forward = |args: &[String]| instance::forward_existing(&name.mutex, &name.title, args);
        let command = ["--history".to_owned()];
        assert!(!forward(&command)?);
        let (tray, received) = start("early-forward", &[]);
        let tray = tray?.unwrap();
        assert!(!forward(&[instance::RELAUNCH.to_owned()])?);
        assert!(forward(&command)?);
        assert_eq!(received.recv_timeout(WAIT), Ok(args(&["--history"])));
        assert!(forward(&[])?);
        assert_eq!(received.recv_timeout(WAIT), Ok(args(&["--reopen"])));
        drop(tray);
        assert!(!forward(&command)?);
        Ok(())
    }

    #[test]
    fn relaunch_waits_for_the_old_instance() {
        let (old, old_events) = start("relaunch", &[]);
        let old = old.unwrap().unwrap();
        let new = std::thread::spawn(|| start("relaunch", &[instance::RELAUNCH, "--history"]));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!new.is_finished());
        drop(old);
        let (new, events) = new.join().unwrap();
        assert!(new.unwrap().is_some());
        assert_eq!(events.recv_timeout(WAIT), Ok(args(&["--history"])));
        assert!(old_events.is_empty());
    }

    #[test]
    fn window_messages() {
        let (tray, events) = start("messages", &[]);
        let tray = tray.unwrap().unwrap();
        let hwnd = tray.hwnd as HWND;
        unsafe {
            // Not a shortcut that is in force, not our data, and not a stop that we asked for.
            SendMessageW(hwnd, WM_HOTKEY, 1, 0);
            SendMessageW(hwnd, hotkeys::HOOK_HOTKEY, 0xBFFF, 0);
            SendMessageW(hwnd, hotkeys::HELPER_HOTKEY, 1, 0);
            assert_eq!(SendMessageW(hwnd, WM_COPYDATA, 0, 0), 0);
            SendMessageW(hwnd, STOP, 0, 0);
            assert_eq!(SendMessageW(hwnd, WM_QUERYENDSESSION, 0, 0), 1);
            assert!(events.is_empty());

            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            assert_eq!(events.recv_timeout(WAIT), Ok(Request::Action(Action::Quit)));
            assert_ne!(IsWindow(hwnd), 0);

            tray.protect_pending_work(true);
            assert_eq!(SendMessageW(hwnd, WM_QUERYENDSESSION, 0, 0), 0);
            assert_eq!(events.recv_timeout(WAIT), Ok(Request::Action(Action::Quit)));
            tray.protect_pending_work(false);
            assert_eq!(SendMessageW(hwnd, WM_QUERYENDSESSION, 0, 0), 1);
            tray.refresh(state(true));
            assert_eq!(SendMessageW(hwnd, WM_QUERYENDSESSION, 0, 0), 0);
            assert_eq!(events.recv_timeout(WAIT), Ok(Request::Action(Action::Quit)));
        }
        assert!(tray.take_previous_window().is_null());
    }

    #[test]
    fn a_failing_callback_does_not_stop_the_tray() {
        let (send, events) = unbounded();
        let tray = Tray::launch(
            names("panic"),
            vec!["a".into()],
            state(false),
            move |request| {
                assert_ne!(request, args(&["a"]), "expected in this test");
                let _ = send.send(request);
            },
        );
        let tray = tray.unwrap().unwrap();
        unsafe { SendMessageW(tray.hwnd as HWND, WM_CLOSE, 0, 0) };
        assert_eq!(events.recv_timeout(WAIT), Ok(Request::Action(Action::Quit)));
    }

    #[test]
    fn suspending_releases_every_shortcut() {
        let mut state = state(false);
        let keys = wanted(&state, false);
        assert_eq!(keys.len(), 8);
        assert_eq!(keys[0].0, Action::Area);
        state.suspended = true;
        assert!(wanted(&state, false).is_empty());
    }

    #[test]
    fn an_active_document_owns_save_but_leaves_other_shortcuts_available() {
        let state = state(false);
        let global = wanted(&state, false);
        let editing = wanted(&state, true);
        assert_eq!(global.len(), editing.len() + 1);
        assert!(global.iter().any(|(action, _)| *action == Action::Quick));
        assert!(editing.iter().all(|(action, _)| *action != Action::Quick));
        assert!(editing.iter().any(|(action, _)| *action == Action::Area));
    }

    #[test]
    fn tooltips_are_cut_between_characters() {
        let mut field = [7; 5];
        copy_text(&mut field, "abc😀d");
        assert_eq!(field, [97, 98, 99, 0, 0]);
        copy_text(&mut field, "ab😀d");
        assert_eq!(field[4], 0);
        assert_eq!(String::from_utf16_lossy(&field[..4]), "ab😀");
    }
}
