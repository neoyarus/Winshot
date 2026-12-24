//! Trust the Windows account and process at the other end of the local
//! connection. No user identity or executable name comes from a message.
use crate::HELPER;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, LocalFree, WAIT_TIMEOUT},
    Security::{Authorization::ConvertSidToStringSidW, *},
    System::{
        Com::CoTaskMemFree,
        RemoteDesktop::ProcessIdToSessionId,
        SystemServices::{SECURITY_MANDATORY_HIGH_RID, SECURITY_MANDATORY_SYSTEM_RID},
        Threading::*,
    },
    UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
};

pub(crate) fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

pub(crate) fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// Both callers pass a NUL-terminated buffer returned by a successful OS API.
unsafe fn from_wide(value: *const u16) -> OsString {
    unsafe {
        let mut len = 0;
        while *value.add(len) != 0 {
            len += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(value, len))
    }
}

pub(crate) fn installed_path() -> Result<PathBuf> {
    let mut path = null_mut();
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, 0, null_mut(), &mut path);
        ensure!(
            hr >= 0 && !path.is_null(),
            "Program Files is unavailable ({hr:#x})"
        );
        let base = PathBuf::from(from_wide(path));
        CoTaskMemFree(path.cast());
        Ok(base.join("Winshot Rust").join(HELPER))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub sid: String,
    pub session: u32,
    pub kind: TOKEN_ELEVATION_TYPE,
}

impl Identity {
    pub(crate) fn current() -> Result<Self> {
        unsafe { Self::get(GetCurrentProcess(), GetCurrentProcessId()) }
    }
    fn get(process: HANDLE, pid: u32) -> Result<Self> {
        let mut session = 0;
        unsafe {
            check(ProcessIdToSessionId(pid, &mut session))?;
        }
        let token = token(process)?;
        let kind = kind(&token)?;
        // TOKEN_USER begins with a pointer and must be pointer-aligned.
        let mut len = 0;
        unsafe {
            GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut len);
        }
        ensure!(
            len >= size_of::<TOKEN_USER>() as u32 && len <= 65536,
            "Invalid user token"
        );
        let mut buffer = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        let sid = unsafe {
            check(GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                len,
                &mut len,
            ))?;
            let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
            let mut text = null_mut();
            check(ConvertSidToStringSidW(user.User.Sid, &mut text))?;
            let result = from_wide(text);
            LocalFree(text.cast());
            result
                .into_string()
                .map_err(|_| anyhow::anyhow!("Invalid user SID"))?
        };
        Ok(Self { sid, session, kind })
    }

    pub(crate) fn pipe_name(&self) -> String {
        format!(
            r"\\.\pipe\WinshotRust.Elevated.{}.{}",
            self.sid, self.session
        )
    }
    pub(crate) fn require_admin(&self, sid: &str) -> Result<()> {
        ensure!(
            self.kind == TokenElevationTypeFull && self.sid == sid,
            "Winshot requires administrator consent from the same Windows account"
        );
        Ok(())
    }
    pub(crate) fn matches_app(&self, other: &Self) -> bool {
        self.sid == other.sid
            && self.session == other.session
            && other.kind == TokenElevationTypeLimited
    }
}

fn token(process: HANDLE) -> Result<OwnedHandle> {
    let mut value = null_mut();
    unsafe {
        check(OpenProcessToken(process, TOKEN_QUERY, &mut value))?;
        Ok(OwnedHandle::from_raw_handle(value))
    }
}
fn kind(token: &OwnedHandle) -> Result<TOKEN_ELEVATION_TYPE> {
    let mut value = 0i32;
    let mut len = 0;
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenElevationType,
            (&mut value as *mut i32).cast(),
            size_of::<i32>() as u32,
            &mut len,
        ))?;
    }
    Ok(value)
}

/// True only for a normal desktop process with a linked administrator token.
pub fn supported() -> bool {
    Identity::current().is_ok_and(|me| me.session != 0 && me.kind == TokenElevationTypeLimited)
}

pub(crate) fn is_elevated(pid: u32) -> bool {
    let Ok(handle) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return false;
    };
    token(handle.as_raw_handle())
        .and_then(|t| integrity(&t))
        .is_ok_and(administrator_window)
}

fn administrator_window(level: u32) -> bool {
    (SECURITY_MANDATORY_HIGH_RID as u32..SECURITY_MANDATORY_SYSTEM_RID as u32).contains(&level)
}
fn integrity(token: &OwnedHandle) -> Result<u32> {
    // A high-integrity window can belong to an account without a linked
    // token. The integrity SID describes the window owner's actual level.
    let mut label = [0usize; 32];
    let mut length = 0;
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            label.as_mut_ptr().cast(),
            size_of_val(&label) as u32,
            &mut length,
        ))?;
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        ensure!(
            !sid.is_null() && IsValidSid(sid) != 0,
            "Invalid integrity SID"
        );
        let count = *GetSidSubAuthorityCount(sid);
        ensure!(count > 0, "Missing integrity level");
        Ok(*GetSidSubAuthority(sid, (count - 1).into()))
    }
}

fn open(pid: u32, access: u32) -> Result<OwnedHandle> {
    unsafe {
        let value = OpenProcess(access, 0, pid);
        if value.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(OwnedHandle::from_raw_handle(value))
    }
}

pub(crate) struct Peer {
    pub pid: u32,
    process: OwnedHandle,
}
impl Peer {
    pub(crate) fn app(pid: u32, app: &Path, me: &Identity) -> Result<Self> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)?;
        let peer = Self { pid, process };
        let user = Identity::get(peer.handle(), pid)?;
        ensure!(me.matches_app(&user), "Unexpected account or session");
        peer.require_image(app)?;
        ensure!(
            unsafe { WaitForSingleObject(peer.handle(), 0) } == WAIT_TIMEOUT,
            "Winshot has exited"
        );
        Ok(peer)
    }

    pub(crate) fn helper(pid: u32, me: &Identity) -> Result<Self> {
        // An unelevated user may query the protected process image and
        // session even when the token is inaccessible.
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let peer = Self { pid, process };
        let mut session = 0;
        unsafe {
            check(ProcessIdToSessionId(pid, &mut session))?;
        }
        ensure!(
            session == me.session,
            "Administrator helper is in another desktop session"
        );
        peer.require_image(&installed_path()?)?;
        Ok(peer)
    }

    pub(crate) fn handle(&self) -> HANDLE {
        self.process.as_raw_handle()
    }
    fn require_image(&self, expected: &Path) -> Result<()> {
        let mut text = vec![0u16; 32768];
        let mut size = text.len() as u32;
        unsafe {
            check(QueryFullProcessImageNameW(
                self.handle(),
                0,
                text.as_mut_ptr(),
                &mut size,
            ))
            .context("Cannot identify pipe peer")?;
        }
        let image = OsString::from_wide(&text[..size as usize]);
        ensure!(
            image.eq_ignore_ascii_case(expected.as_os_str()),
            "Unexpected executable at the other end of the pipe"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_and_user_come_from_windows() {
        let me = Identity::current().unwrap();
        assert!(me.sid.starts_with("S-1-"));
        assert!(me.pipe_name().contains(&me.sid));
        let pid = std::process::id();
        let peer = Peer {
            pid,
            process: open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap(),
        };
        peer.require_image(&std::env::current_exe().unwrap())
            .unwrap();
        assert!(peer.require_image(&installed_path().unwrap()).is_err());
    }
    #[test]
    fn only_high_integrity_app_windows_use_the_helper() {
        assert!(!administrator_window(0x2000));
        assert!(administrator_window(0x3000));
        assert!(!administrator_window(0x4000));
        let current = token(unsafe { GetCurrentProcess() }).unwrap();
        assert!(integrity(&current).unwrap() > 0);
    }

    #[test]
    fn account_session_and_token_are_independent_checks() {
        let admin = Identity {
            sid: "S-1-5-21-123".into(),
            session: 9,
            kind: TokenElevationTypeFull,
        };
        let mut app = Identity {
            kind: TokenElevationTypeLimited,
            ..admin.clone()
        };
        assert!(admin.matches_app(&app));
        assert!(admin.require_admin(&admin.sid).is_ok());
        assert!(app.require_admin(&admin.sid).is_err());
        assert!(!admin.matches_app(&admin));
        app.session = 10;
        assert!(!admin.matches_app(&app));
        app.session = 9;
        app.sid.push('1');
        assert!(!admin.matches_app(&app));
        assert!(admin.require_admin(&app.sid).is_err());
    }
}
