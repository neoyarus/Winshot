use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    },
    core::w,
};

pub(super) fn process_name(pid: u32) -> String {
    process_path(pid).map_or_else(String::new, |path| exe_stem(&path))
}

pub(crate) fn app_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    if let Some(path) = process_path(pid) {
        file_description(&path).unwrap_or_else(|| exe_stem(&path))
    } else {
        snapshot_name(pid).unwrap_or_default()
    }
}

fn exe_stem(path: &[u16]) -> String {
    Path::new(&OsString::from_wide(path))
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn process_path(pid: u32) -> Option<Vec<u16>> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut path = vec![0; 32_768];
        let mut count = path.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut count) != 0;
        CloseHandle(process);
        path.truncate(count as usize);
        found.then_some(path)
    }
}

fn snapshot_name(pid: u32) -> Option<String> {
    unsafe {
        let processes = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if processes == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Process32FirstW(processes, &mut entry);
        while found != 0 && entry.th32ProcessID != pid {
            found = Process32NextW(processes, &mut entry);
        }
        CloseHandle(processes);
        (found != 0).then(|| exe_stem(without_nul(&entry.szExeFile)))
    }
}

fn file_description(path: &[u16]) -> Option<String> {
    let path: Vec<_> = path.iter().copied().chain([0]).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if size == 0 {
            return None;
        }
        let mut info = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, info.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut data = null_mut();
        let mut len = 0;
        let translations = if VerQueryValueW(
            info.as_ptr().cast(),
            w!(r"\VarFileInfo\Translation"),
            &mut data,
            &mut len,
        ) != 0
            && len >= 4
        {
            std::slice::from_raw_parts(data.cast::<u8>(), len as usize)
        } else {
            &[]
        };
        let codes = translations.as_chunks::<4>().0.iter().map(|v| {
            (
                u16::from_le_bytes([v[0], v[1]]),
                u16::from_le_bytes([v[2], v[3]]),
            )
        });
        for (language, page) in codes.chain([(0x0409, 1200), (0x0409, 1252), (0x0409, 0)]) {
            let key = super::super::wide(format!(
                r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"
            ));
            if VerQueryValueW(info.as_ptr().cast(), key.as_ptr(), &mut data, &mut len) != 0
                && len > 0
            {
                let text = std::slice::from_raw_parts(data.cast::<u16>(), len as usize);
                let description = String::from_utf16_lossy(without_nul(text));
                if !description.trim().is_empty() {
                    return Some(description);
                }
            }
        }
        None
    }
}

fn without_nul(text: &[u16]) -> &[u16] {
    &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]
}

#[test]
fn app_names_use_version_resources_and_fall_back_to_the_executable() {
    let exe = std::env::current_exe().unwrap();
    let path = crate::platform::wide(&exe);
    assert_eq!(
        file_description(without_nul(&path)).as_deref(),
        Some("Winshot")
    );
    assert_eq!(app_name(std::process::id()), "Winshot");
    assert_eq!(app_name(0), "");
    let no_version = crate::platform::wide("app-with-no-version.exe");
    assert!(file_description(without_nul(&no_version)).is_none());
    assert_eq!(exe_stem(without_nul(&no_version)), "app-with-no-version");
}
