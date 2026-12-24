//! Mouse clicks, keystrokes and pointer movement during recording.

mod keyboard;
mod shapes;
mod streams;
use crate::{clock, config::Region, sidecar::SidecarWriter};
use anyhow::{Context, Result, anyhow};
use keyboard::Keys;
use std::{
    cell::RefCell,
    sync::mpsc::{self, RecvTimeoutError},
    thread::{self, JoinHandle},
    time::Duration,
};
pub(crate) use streams::{Event, Keyboard, Modifiers};
pub use streams::{Input, RecentInputs, RecordingScope};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, POINT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::PCWSTR;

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
    keys: Option<Keys>,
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
        keyboard: Option<Keyboard>,
        send: impl Fn(Input) + Send + 'static,
    ) -> Result<Self> {
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("winshot input".into())
            .spawn(move || {
                use_physical_pixels();
                HANDLER.set(Some(Handler {
                    send: Box::new(send),
                    keys: keyboard.map(Keys::start),
                }));
                let mut message = MSG::default();
                // Creates the message queue before anyone posts to it.
                let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
                match install(mouse, keyboard.is_some()) {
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
            (handler.send)(Input::local(Event::Click {
                x: point.x,
                y: point.y,
                button,
            }))
        });
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn keyboard_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let transition = match message.0 as u32 {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
        WM_KEYUP | WM_SYSKEYUP => Some(false),
        _ => None,
    };
    if code >= 0
        && let Some(down) = transition
    {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        with_handler(|handler| {
            if let Some(event) = handler.keys.as_mut().and_then(|keys| keys.event(key, down)) {
                (handler.send)(Input::local(event));
            }
        });
    }
    unsafe { CallNextHookEx(None, code, message, data) }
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
                            Event::Click { x, y, .. } => {
                                sidecar.pointer(input.time, x, y, true)?;
                            }
                            Event::Key { modifiers, text } => {
                                sidecar.key(input.time, modifiers.label(&text, "+"));
                            }
                            Event::Modifiers(_) => {}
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
