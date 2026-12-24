pub mod border;
pub mod desktop;
pub(crate) mod layered;

pub mod clipboard;
pub mod elements;
pub mod share;
pub mod tray;
pub mod window_capture;
use anyhow::{Result, ensure};
use desktop::Region;
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Com::CoTaskMemFree, Registry::*, Threading::GetCurrentProcessId},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_sys::core::w;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Called only for successfully opened or saved editable projects.
pub fn recent_document(path: &Path) {
    let path = wide(path);
    unsafe {
        SHAddToRecentDocs(SHARD_PATHW as u32, path.as_ptr().cast());
    }
}

pub fn caption_menu(hwnd: HWND) {
    let (x, y) = desktop::cursor();
    let position = ((y as u16 as u32) << 16) | x as u16 as u32;
    unsafe {
        PostMessageW(hwnd, WM_NCRBUTTONUP, HTCAPTION as usize, position as isize);
    }
}

pub fn pictures() -> Option<PathBuf> {
    unsafe {
        let mut path = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Pictures, 0, null_mut(), &mut path) < 0 || path.is_null()
        {
            return None;
        }
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1;
        }
        let result = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)));
        CoTaskMemFree(path.cast());
        Some(result)
    }
}

pub fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("Winshot"),
            MB_OK | MB_ICONERROR | MB_TOPMOST,
        );
    }
}

pub fn ask(message: &str) -> bool {
    unsafe {
        MessageBoxW(
            GetActiveWindow(),
            wide(message).as_ptr(),
            w!("Winshot"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_TOPMOST,
        ) == IDYES
    }
}

pub enum SaveChoice {
    Save,
    Discard,
    Cancel,
}

/// Keep the editor open on Escape, a dismissed dialog or a failed prompt.
pub fn save_changes(owner: HWND) -> SaveChoice {
    use windows_sys::Win32::UI::Controls::*;
    use winshot_resources::tr;
    let title = wide(tr("Save changes?"));
    let body = wide(tr(
        "Your annotations will be lost if you close without saving.",
    ));
    let save = wide(tr("Save & Close").replace('&', "&&"));
    let discard = wide(tr("Discard"));
    let cancel = wide(tr("Cancel"));
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: IDYES,
            pszButtonText: save.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: IDNO,
            pszButtonText: discard.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: IDCANCEL,
            pszButtonText: cancel.as_ptr(),
        },
    ];
    let dialog = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        pszWindowTitle: w!("Winshot"),
        pszMainInstruction: title.as_ptr(),
        pszContent: body.as_ptr(),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: IDYES,
        ..Default::default()
    };
    // All borrowed text and buttons remain alive throughout the modal call.
    let mut result = IDCANCEL;
    unsafe {
        if TaskDialogIndirect(&dialog, &mut result, null_mut(), null_mut()) < 0 {
            result = MessageBoxW(
                owner,
                body.as_ptr(),
                title.as_ptr(),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            );
        }
    }
    match result {
        IDYES => SaveChoice::Save,
        IDNO => SaveChoice::Discard,
        _ => SaveChoice::Cancel,
    }
}
pub fn notify_capture() {
    // Use the current Windows scheme, including its silent setting.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(MB_OK);
    }
}

pub fn open_web(address: &str) -> Result<()> {
    let url = url::Url::parse(address)?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "Only web links can be opened"
    );
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            wide(url.as_str()).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result as usize > 32,
        "Windows could not open the web browser"
    );
    Ok(())
}

pub fn reveal(path: &Path) -> Result<()> {
    ensure!(path.exists(), "The file no longer exists");
    let explorer = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe");
    let mut cmd = std::process::Command::new(explorer);
    if !path.is_dir() {
        cmd.arg("/select,");
    }
    cmd.arg(path).spawn()?;
    Ok(())
}

const RUN_KEY: windows_sys::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn legacy_startup() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            w!("Winshot"),
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            null_mut(),
        ) == ERROR_SUCCESS
    }
}

pub fn startup(enable: bool) -> Result<()> {
    let exe = std::env::current_exe()?;
    unsafe {
        let mut key = null_mut();
        let r = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        );
        ensure!(r == 0, "{}", std::io::Error::from_raw_os_error(r as i32));
        let status = if enable {
            let command = wide(format!("\"{}\"", exe.display()));
            RegSetValueExW(
                key,
                w!("WinshotRust"),
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, w!("WinshotRust"))
        };
        RegCloseKey(key);
        ensure!(
            status == 0 || (!enable && status == ERROR_FILE_NOT_FOUND),
            "{}",
            std::io::Error::from_raw_os_error(status as i32)
        );
    }
    Ok(())
}

pub fn position(hwnd: HWND, area: Region, focus: bool, exclude: bool) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        if exclude {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        let flags = SWP_SHOWWINDOW | if focus { 0 } else { SWP_NOACTIVATE };
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            area.x,
            area.y,
            area.w as i32,
            area.h as i32,
            flags,
        );
        if focus {
            foreground(hwnd);
        }
    }
}

pub fn focus(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            foreground(hwnd);
        }
    }
}

fn foreground(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd) != 0 || winshot_elevated::session_id() == 0 {
            return;
        }
        // Restoring a previous app after capture also goes through focus(). Only
        // Winshot's own windows can ask the helper for a second attempt.
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) != 0 && pid == GetCurrentProcessId() {
            let _ = winshot_elevated::activate(hwnd as isize);
        }
    }
}

use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

pub fn dark_title(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let enable = 1i32;
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            20,
            (&enable as *const i32).cast(),
            4,
        );
    }
}

pub fn desktop_sync() {
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
}

pub fn hide(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}
pub fn show_inactive(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls_restrict_external_handlers() {
        for s in [
            "file:///C:/foo.exe",
            "javascript:bad()",
            "cmd:evil",
            r"C:\foo.exe",
            "winshot://capture",
        ] {
            assert!(open_web(s).is_err());
        }
    }
}
