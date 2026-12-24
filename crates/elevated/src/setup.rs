//! Only the Settings installation action and the uninstaller may request
//! consent. Normal startup has no elevation verb and cannot install a task.
use crate::{
    HELPER, VERSION,
    identity::{Identity, check, installed_path, wide},
    protected::Directory,
    task,
    trust::{Verified, path_text, read_envelope},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    Security::{TokenElevationTypeFull, TokenElevationTypeLimited},
    System::{
        LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
        Threading::{GetExitCodeProcess, WaitForSingleObject},
    },
    UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
};

fn consent(exe: &Path, parameters: &str) -> Result<()> {
    path_text(exe)?;
    let program = wide(exe);
    let directory = wide(exe.parent().unwrap());
    let verb = wide("runas");
    let args = wide(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: program.as_ptr(),
        lpDirectory: directory.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let launch = check(ShellExecuteExW(&mut info));
        CoUninitialize();
        launch.context("Administrator permission was declined or unavailable")?;
        ensure!(
            !info.hProcess.is_null(),
            "Windows did not start the administrator setup"
        );
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        ensure!(
            WaitForSingleObject(process.as_raw_handle(), 120000) == WAIT_OBJECT_0,
            "Administrator setup did not complete"
        );
        let mut code = 0;
        check(GetExitCodeProcess(process.as_raw_handle(), &mut code))?;
        ensure!(
            code == 0,
            "Windows could not complete administrator setup. Check that the same account approved the request and that Task Scheduler is available."
        );
    }
    Ok(())
}

pub(crate) fn install(me: &Identity, app: &Path, manifest: &Path) -> Result<()> {
    ensure!(
        me.kind == TokenElevationTypeLimited,
        "Winshot requires a linked administrator account"
    );
    let command = format!(
        "--install \"{}\" \"{}\" {}",
        path_text(app)?,
        path_text(manifest)?,
        me.sid
    );
    ensure!(
        command.encode_utf16().count() < 30000,
        "Winshot path is too long"
    );
    consent(&app.with_file_name(HELPER), &command)
}

fn require_protected() -> Result<()> {
    ensure!(
        std::env::current_exe()?
            .as_os_str()
            .eq_ignore_ascii_case(installed_path()?.as_os_str()),
        "This command requires the protected copy of Winshot's administrator helper"
    );
    Ok(())
}

fn remove(me: &Identity, sid: &str) -> Result<()> {
    me.require_admin(sid)?;
    let dir = Directory::lock(false)?;
    if task::remove(me)? {
        dir.remove()?;
    }
    Ok(())
}

fn sid(value: &std::ffi::OsStr) -> Result<&str> {
    value.to_str().context("Invalid account SID")
}

pub fn helper_main() -> Result<()> {
    unsafe {
        check(SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32))?;
    }
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let me = Identity::current()?;
    match args.as_slice() {
        [verb, app, manifest, user] if verb == "--install" => {
            me.require_admin(sid(user)?)?;
            let app = Path::new(app);
            let running = std::env::current_exe()?;
            ensure!(
                running
                    .as_os_str()
                    .eq_ignore_ascii_case(app.with_file_name(HELPER).as_os_str()),
                "Administrator setup must run from Winshot's installation"
            );
            let signed = read_envelope(Path::new(manifest))?;
            let mut verified = Verified::verify(app, &signed, Some(VERSION))?;
            let dir = Directory::lock(true)?;
            dir.install(&mut verified, || task::register(&me, app))
        }
        [verb, app, user] if verb == "--serve" => {
            me.require_admin(sid(user)?)?;
            require_protected()?;
            let app = Path::new(app);
            path_text(app)?;
            crate::server::serve(&me, app)
        }
        [verb] if verb == "--is-installed" => {
            require_protected()?;
            ensure!(
                task::installed(&me, None)?,
                "No administrator task for this account"
            );
            Ok(())
        }
        [verb] if verb == "--uninstall" => {
            require_protected()?;
            if !task::installed(&me, None)? {
                return Ok(());
            }
            if me.kind == TokenElevationTypeFull {
                return remove(&me, &me.sid);
            }
            ensure!(
                me.kind == TokenElevationTypeLimited,
                "The current account cannot remove this task"
            );
            consent(&installed_path()?, &format!("--remove-user {}", me.sid))
        }
        [verb, user] if verb == "--remove-user" => {
            require_protected()?;
            remove(&me, sid(user)?)
        }
        _ => bail!("Winshot's administrator helper is managed by Winshot Settings"),
    }
}
