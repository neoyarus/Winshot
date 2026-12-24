//! Single instance: a named mutex, and WM_COPYDATA to hand arguments to the running copy.
//!
//! The mutex, window title and payload are the ones Winshot has always used, so the installer sees
//! this version running, and it can take over from (or forward to) an older one.

use anyhow::{Result, bail, ensure};
use std::{
    io::Error,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::COPYDATASTRUCT, Threading::*},
    UI::WindowsAndMessaging::*,
};

use crate::{action::forward_arguments, platform::wide};

pub const MUTEX: &str = r"Local\Winshot.SingleInstance.{0B5F3C1A-7B0C-4D8E-9F1E-5A4C2D7E9B13}";
pub const TITLE: &str = "Winshot.MessageWindow.{6E2D1C0B-5B7E-4C1E-9C69-2B8D4D7C1A11}";
/// Passed to the replacement by "Restart Winshot": wait for the old copy instead of forwarding.
pub const RELAUNCH: &str = "--relaunch-handoff";

const MAGIC: usize = 0x5753_4854; // "WSHT"
const MAX_BYTES: usize = 1024 * 1024;
const MAX_ARGS: usize = 1024;
const MAX_ARG_CHARS: usize = 32 * 1024;
const PATIENCE: Duration = Duration::from_secs(8);
const SEND_TIMEOUT_MS: u32 = 10_000;

/// Ownership of the mutex. Must be dropped on the thread that claimed it.
pub struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Give arguments to an instance that already owns the mutex. The tray still
/// claims the mutex when a window is unavailable or a restart needs to wait.
pub(super) fn forward_existing(mutex: &str, title: &str, args: &[String]) -> Result<bool> {
    if args.iter().any(|arg| arg == RELAUNCH) {
        return Ok(false);
    }
    let handle = Handle(unsafe { OpenMutexW(MUTEX_ALL_ACCESS, 0, wide(mutex).as_ptr()) });
    if handle.0.is_null() {
        // An elevated Winshot can still receive WM_COPYDATA.
        if Error::last_os_error().raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
            return Ok(false);
        }
    } else {
        match unsafe { WaitForSingleObject(handle.0, 0) } {
            WAIT_TIMEOUT => {}
            WAIT_OBJECT_0 | WAIT_ABANDONED => {
                unsafe { ReleaseMutex(handle.0) };
                return Ok(false);
            }
            _ => return Ok(false),
        }
    }
    send(title, &encode(forward_arguments(args.to_vec()))?)
}

/// Becomes the running instance, or returns `None` once the running one accepted `args`.
pub fn claim(mutex: &str, title: &str, args: &[String]) -> Result<Option<Instance>> {
    let handle = Handle(unsafe { CreateMutexW(std::ptr::null(), 0, wide(mutex).as_ptr()) });
    // An elevated instance's mutex can't be opened, but it is still an instance to forward to.
    if handle.0.is_null() {
        let error = Error::last_os_error();
        ensure!(
            error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32),
            "Could not check for a running Winshot: {error}"
        );
    }
    let relaunch = args.iter().any(|arg| arg == RELAUNCH);
    let payload = encode(forward_arguments(args.to_vec()))?;
    let start = Instant::now();
    loop {
        if handle.0.is_null() {
            std::thread::sleep(Duration::from_millis(50));
        } else {
            // The first look doesn't wait, so forwarding is immediate.
            let wait = if start.elapsed().as_millis() < 5 {
                0
            } else {
                50
            };
            match unsafe { WaitForSingleObject(handle.0, wait) } {
                WAIT_OBJECT_0 | WAIT_ABANDONED => {
                    let owned = handle.0;
                    std::mem::forget(handle);
                    return Ok(Some(Instance(owned)));
                }
                WAIT_TIMEOUT => {}
                _ => bail!("Could not wait for Winshot: {}", Error::last_os_error()),
            }
        }
        if !relaunch && send(title, &payload)? {
            return Ok(None);
        }
        ensure!(
            start.elapsed() < PATIENCE,
            "Winshot is already running but isn't responding"
        );
    }
}

fn encode(args: Vec<String>) -> Result<Vec<u16>> {
    ensure!(
        args.len() <= MAX_ARGS && args.iter().all(|arg| arg.len() <= MAX_ARG_CHARS),
        "Too many files to open at once"
    );
    let payload: Vec<u16> = serde_json::to_string(&args)?.encode_utf16().collect();
    ensure!(
        payload.len() * 2 <= MAX_BYTES,
        "Too many files to open at once"
    );
    Ok(payload)
}

/// False when there is no window (yet, or any more) to send to.
fn send(title: &str, payload: &[u16]) -> Result<bool> {
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if hwnd.is_null() {
            return Ok(false);
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        // The user started this process, so it may pass on the right to come to the front.
        AllowSetForegroundWindow(pid);
        let data = COPYDATASTRUCT {
            dwData: MAGIC,
            cbData: size_of_val(payload) as u32,
            lpData: payload.as_ptr().cast_mut().cast(),
        };
        let mut accepted = 0;
        SetLastError(0);
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            (&raw const data) as LPARAM,
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            &mut accepted,
        );
        if sent == 0 {
            let error = GetLastError();
            if error != ERROR_ACCESS_DENIED && IsWindow(hwnd) == 0 {
                return Ok(false); // It quit in the meantime.
            }
            // Not tried again: a slow instance could still act on the first message.
            ensure!(
                error != ERROR_ACCESS_DENIED,
                "Winshot is already running as administrator"
            );
            bail!("Winshot is already running but isn't responding");
        }
        ensure!(
            accepted != 0,
            "The running Winshot didn't accept the request"
        );
        Ok(true)
    }
}

/// Copies the arguments out of a WM_COPYDATA message. Any process on the desktop can send one, so
/// everything about it is checked and `action::argument` decides later what each argument may do.
///
/// # Safety
/// `lparam` must be the parameter of a WM_COPYDATA message that has not been replied to.
pub unsafe fn receive(lparam: LPARAM) -> Option<Vec<String>> {
    let data = unsafe { (lparam as *const COPYDATASTRUCT).as_ref()? };
    let size = data.cbData as usize;
    if data.dwData != MAGIC || data.lpData.is_null() || size == 0 || size > MAX_BYTES {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), size) };
    decode(bytes)
}

fn decode(bytes: &[u8]) -> Option<Vec<String>> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let args: Vec<String> = serde_json::from_str(&String::from_utf16(&units).ok()?).ok()?;
    let fine = !args.is_empty()
        && args.len() <= MAX_ARGS
        && args
            .iter()
            .all(|arg| arg.len() <= MAX_ARG_CHARS && !arg.contains('\0'));
    fine.then_some(args)
}

#[cfg(test)]
pub fn find(title: &str) -> HWND {
    unsafe { FindWindowW(std::ptr::null(), wide(title).as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn payload_round_trip() {
        let args = vec![r"C:\ä 😀\x.png".to_owned(), "--settings".to_owned()];
        let payload: Vec<u8> = encode(args.clone())
            .unwrap()
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode(&payload), Some(args));
    }

    #[test]
    fn bad_payloads_are_refused() {
        for text in ["", "[]", "{}", "[1]", "[\"a\"", "\"a\"", "[\"a\\u0000b\"]"] {
            assert_eq!(decode(&bytes(text)), None, "{text}");
        }
        assert_eq!(decode(&bytes("[\"a\"]")[1..]), None);
        assert_eq!(decode(&0xd800u16.to_le_bytes()), None);
        let many = serde_json::to_string(&vec!["a"; MAX_ARGS + 1]).unwrap();
        assert_eq!(decode(&bytes(&many)), None);
        assert!(encode(vec!["a".into(); MAX_ARGS + 1]).is_err());
        assert!(encode(vec!["a".repeat(MAX_ARG_CHARS); 40]).is_err());

        let text = bytes("[\"a\"]");
        let mut data = COPYDATASTRUCT {
            dwData: MAGIC,
            cbData: text.len() as u32,
            lpData: text.as_ptr().cast_mut().cast(),
        };
        let read = |data: &COPYDATASTRUCT| unsafe { receive((&raw const *data) as LPARAM) };
        assert_eq!(read(&data), Some(vec!["a".to_owned()]));
        data.dwData = 1;
        assert_eq!(read(&data), None);
        data.dwData = MAGIC;
        data.cbData = MAX_BYTES as u32 + 2;
        assert_eq!(read(&data), None);
        assert_eq!(unsafe { receive(0) }, None);
    }
}
