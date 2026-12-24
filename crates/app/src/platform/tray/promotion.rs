use crate::{platform::wide, preferences::Prefs};
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR},
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::{Registry::*, SystemInformation::*},
    },
    core::{PCWSTR, w},
};

const KEY: &str = "trayIconPromotedOnce";

pub(super) fn first_launch(prefs: &mut Prefs) -> bool {
    if prefs.flag(KEY, false) {
        return false;
    }
    prefs.set(KEY, true);
    true
}

pub(super) fn windows_11() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    (unsafe { GetVersionExW(&mut version) } != 0)
        && (
            version.dwMajorVersion,
            version.dwMinorVersion,
            version.dwBuildNumber,
        ) >= (10, 0, 22_000)
}

struct Key(HKEY);

impl Key {
    fn open(parent: HKEY, name: PCWSTR, access: REG_SAM_FLAGS) -> Result<Self, WIN32_ERROR> {
        let mut key = null_mut();
        match unsafe { RegOpenKeyExW(parent, name, 0, access, &mut key) } {
            ERROR_SUCCESS => Ok(Self(key)),
            error => Err(error),
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

pub(super) fn promote(exe: &std::path::Path) -> Result<bool, WIN32_ERROR> {
    let settings = match Key::open(
        HKEY_CURRENT_USER,
        w!(r"Control Panel\NotifyIconSettings"),
        KEY_READ,
    ) {
        Ok(key) => key,
        Err(ERROR_FILE_NOT_FOUND) => return Ok(false),
        Err(error) => return Err(error),
    };
    let exe = wide(exe);
    let mut path = vec![0u16; 32_768];
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut size = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                settings.0,
                index,
                name.as_mut_ptr(),
                &mut size,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        match status {
            ERROR_NO_MORE_ITEMS => return Ok(false),
            ERROR_SUCCESS => {}
            error => return Err(error),
        }
        let mut bytes = (path.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                settings.0,
                name.as_ptr(),
                w!("ExecutablePath"),
                RRF_RT_REG_SZ,
                null_mut(),
                path.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS || !same_path(&path, &exe) {
            continue;
        }
        let entry = Key::open(settings.0, name.as_ptr(), KEY_SET_VALUE)?;
        let promoted = 1u32.to_le_bytes();
        let status = unsafe {
            RegSetValueExW(
                entry.0,
                w!("IsPromoted"),
                0,
                REG_DWORD,
                promoted.as_ptr(),
                promoted.len() as u32,
            )
        };
        return match status {
            ERROR_SUCCESS => Ok(true),
            error => Err(error),
        };
    }
    Ok(false)
}

fn same_path(a: &[u16], b: &[u16]) -> bool {
    // Both callers supply NUL-terminated Windows paths.
    unsafe { CompareStringOrdinal(a.as_ptr(), -1, b.as_ptr(), -1, 1) == CSTR_EQUAL }
}

#[test]
fn promotion_is_recorded_once_and_matches_the_executable_path() {
    let mut prefs = Prefs::default();
    assert!(first_launch(&mut prefs));
    assert!(prefs.flag(KEY, false));
    assert!(!first_launch(&mut prefs));
    assert!(same_path(
        &wide(r"C:\Programs\Winshot.exe"),
        &wide(r"c:\programs\WINSHOT.exe")
    ));
    assert!(!same_path(
        &wide(r"C:\Portable\Winshot.exe"),
        &wide(r"C:\Programs\Winshot.exe")
    ));
}
