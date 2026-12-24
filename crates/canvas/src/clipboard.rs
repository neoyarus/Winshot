//! Annotations on the Windows clipboard, so they can be pasted into another capture or window.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_core::{Error, Result, w};

struct Open;

impl Open {
    fn new() -> Result<Open> {
        // EmptyClipboard assigns ownership to the window passed here.
        unsafe { OpenClipboard(Some(GetActiveWindow()))? };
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

fn wpf_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("com.sw33tlie.macshot.annotations")) }
}

// Clipboard.SetData(key, byte[]) uses the WPF serialized-data GUID followed
// by a single primitive array (NRBF). Recognize *only* this fixed envelope.
// Never deserialize an object supplied by another process.
const ARRAY_PREFIX: &[u8] = &[
    0x96, 0xa7, 0x9e, 0xfd, 0x13, 0x3b, 0x70, 0x43, 0xa6, 0x79, 0x56, 0x10, 0x6b, 0xb2, 0x88, 0xfb, 0, 1, 0, 0, 0,
    0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0, 0x0f, 1, 0, 0, 0,
];

fn wpf_bytes(json: &[u8]) -> Option<Vec<u8>> {
    let length = i32::try_from(json.len()).ok()?.to_le_bytes();
    Some([ARRAY_PREFIX, &length, &[2], json, &[0x0b]].concat())
}

fn wpf_json(bytes: &[u8]) -> Option<&[u8]> {
    let (size, data) = bytes.strip_prefix(ARRAY_PREFIX)?.split_first_chunk::<4>()?;
    let size = usize::try_from(i32::from_le_bytes(*size)).ok()?;
    let data = data.strip_prefix(&[2])?;
    (data.get(size) == Some(&0x0b)).then(|| &data[..size])
}

fn put(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?;
        let target = GlobalLock(memory);
        if target.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        // The clipboard owns the memory only after SetClipboardData succeeds.
    }
    Ok(())
}

/// `text` is what other programs paste. It also has to be there for egui to report the paste.
pub(crate) fn write(json: &[u8], text: &str) -> Result<()> {
    let _open = Open::new()?;
    unsafe { EmptyClipboard()? };
    put(format(), json)?;
    if let Some(data) = wpf_bytes(json) {
        put(wpf_format(), &data)?;
    }
    let text: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_ne_bytes).collect();
    put(CF_UNICODETEXT.0 as u32, &text)
}

pub(crate) fn read() -> Option<Vec<u8>> {
    let _open = Open::new().ok()?;
    get(format(), false).or_else(|| get(wpf_format(), true))
}

fn get(format: u32, wpf: bool) -> Option<Vec<u8>> {
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let source = GlobalLock(memory);
        if source.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(source.cast::<u8>(), GlobalSize(memory));
        let bytes = if wpf {
            wpf_json(bytes)
        } else {
            // The block may be larger than what was put in it; JSON has no zero bytes.
            bytes.split(|b| *b == 0).next()
        }
        .map(<[u8]>::to_vec);
        let _ = GlobalUnlock(memory);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_uses_the_wpf_byte_array_envelope() {
        // Obtained from WPF DataObject.GetData(TYMED_HGLOBAL) with a byte[].
        let sample = "96A79EFD133B7043A67956106BB288FB0001000000FFFFFFFF01000000000000000F010000000C000000025B7B22746F6F6C223A337D5D0B";
        let bytes = (0..sample.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&sample[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let json = br#"[{"tool":3}]"#;
        assert_eq!(wpf_bytes(json).unwrap(), bytes);
        assert_eq!(wpf_json(&bytes), Some(json.as_slice()));
        for end in 0..bytes.len() {
            assert!(wpf_json(&bytes[..end]).is_none());
        }
        let mut damaged = bytes.clone();
        damaged[ARRAY_PREFIX.len() + 4] = 0x12;
        assert!(wpf_json(&damaged).is_none());
        let mut invalid = bytes;
        invalid[ARRAY_PREFIX.len()..][..4].copy_from_slice(&(-1i32).to_le_bytes());
        assert!(wpf_json(&invalid).is_none());
    }
}
