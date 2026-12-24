//! Annotations on the Windows clipboard, so they can be pasted into another capture or window.

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows_core::{Result, w};

struct Open;

impl Open {
    fn new() -> Result<Open> {
        unsafe { OpenClipboard(None)? };
        Ok(Open)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("WinshotAnnotations")) }
}

fn put(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let target = GlobalLock(memory);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        // The clipboard owns the memory from here on.
        SetClipboardData(format, Some(HANDLE(memory.0)))?;
    }
    Ok(())
}

/// `text` is what other programs paste. It also has to be there for egui to report the paste.
pub(crate) fn write(json: &[u8], text: &str) -> Result<()> {
    let _open = Open::new()?;
    unsafe { EmptyClipboard()? };
    put(format(), json)?;
    let text: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_ne_bytes).collect();
    put(CF_UNICODETEXT.0 as u32, &text)
}

pub(crate) fn read() -> Option<Vec<u8>> {
    let _open = Open::new().ok()?;
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format()).ok()?.0);
        let source = GlobalLock(memory);
        if source.is_null() {
            return None;
        }
        // The block may be larger than what was put in it; JSON has no zero bytes.
        let bytes = std::slice::from_raw_parts(source.cast::<u8>(), GlobalSize(memory));
        let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default().to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}
