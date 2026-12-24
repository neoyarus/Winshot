//! WinshotRust-Apply.exe: puts a staged component update in place after Winshot has quit, then relaunches it.
//!
//! It trusts only the signed manifest in the stage folder: it works out the changes itself, checks every staged file,
//! and only then touches the install folder. If a file can't be replaced it puts everything back.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant, SystemTime};

use tempfile::TempDir;
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, FILETIME, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

use crate::crypto::{TrustedKeys, hash_file};
use crate::error::{IoContext, Result, UpdateError, invalid, untrusted};
use crate::manifest::{RESERVED_PREFIX, local_path, read_signed, to_json};
use crate::stage::{STAGED_FILES, plan};
use crate::updater::{Cancel, LastResult};
use crate::{APP_EXE, FILE_LIST_NAME, INSTALLER_APP_ID, MANIFEST_NAME, Version};

const EXIT_TIMEOUT: Duration = Duration::from_secs(120);
/// How long to retry a file that an antivirus scan, say, still has open.
const RETRY_FOR: Duration = Duration::from_secs(10);

/// The whole program behind src/bin/apply.rs.
pub fn main() -> ExitCode {
    let Some(arguments) = Arguments::parse(std::env::args_os().skip(1)) else {
        return ExitCode::from(2);
    };
    if run(&arguments, &TrustedKeys::embedded(), RETRY_FOR) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[derive(Default)]
struct Arguments {
    stage: PathBuf,
    install: PathBuf,
    wait_for: Option<(u32, u64)>,
    relaunch: bool,
}

impl Arguments {
    fn parse(mut arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let mut parsed = Self::default();
        let (mut pid, mut created) = (None, None);
        while let Some(name) = arguments.next() {
            match name.to_str()? {
                "--stage" => parsed.stage = arguments.next()?.into(),
                "--install" => parsed.install = arguments.next()?.into(),
                "--wait-pid" => pid = Some(arguments.next()?.to_str()?.parse().ok()?),
                "--wait-created" => created = Some(arguments.next()?.to_str()?.parse().ok()?),
                "--relaunch" => parsed.relaunch = true,
                _ => return None,
            }
        }
        parsed.wait_for = match (pid, created) {
            (Some(pid), Some(created)) => Some((pid, created)),
            (None, None) => None,
            _ => return None,
        };
        (parsed.stage.is_absolute()
            && parsed.stage.parent().is_some()
            && parsed.install.is_absolute())
        .then_some(parsed)
    }
}

/// Waits, applies, records the result next to the stage folder and relaunches. Returns whether it was applied.
fn run(arguments: &Arguments, trusted: &TrustedKeys, retry_for: Duration) -> bool {
    let work = arguments.stage.parent().expect("checked when parsed");
    let log = |message: &str| {
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(work.join("update-apply.log"))
        {
            let _ = writeln!(file, "{time} {message}");
        }
    };

    let exited = arguments.wait_for.map_or(Ok(()), |(pid, created)| {
        wait_for_exit(pid, created, EXIT_TIMEOUT)
    });
    let still_running = exited.is_err();
    let result =
        exited.and_then(|()| apply(&arguments.stage, &arguments.install, trusted, retry_for));
    let result = match result {
        Ok(version) => {
            set_listed_version(&arguments.install, &version);
            LastResult {
                succeeded: true,
                message: version.to_string(),
            }
        }
        Err(error) => LastResult {
            succeeded: false,
            message: error.to_string(),
        },
    };
    log(&format!(
        "{}: {}",
        if result.succeeded {
            "updated to"
        } else {
            "not updated"
        },
        result.message
    ));
    if let Err(error) = result.save(work) {
        log(&format!("couldn't record the result: {error}"));
    }

    // After a failure this starts the old version again.
    if arguments.relaunch && !still_running {
        let app = arguments.install.join(APP_EXE);
        if let Err(error) = Command::new(&app).current_dir(&arguments.install).spawn() {
            log(&format!("couldn't start {}: {error}", app.display()));
        }
    }
    result.succeeded
}

/// Updates `install` from `stage`: all of it, or none of it.
fn apply(
    stage: &Path,
    install: &Path,
    trusted: &TrustedKeys,
    retry_for: Duration,
) -> Result<Version> {
    let manifest_path = stage.join(MANIFEST_NAME);
    let manifest = read_signed(
        &std::fs::read_to_string(&manifest_path).at("read", &manifest_path)?,
        trusted,
    )?;
    let _lock = InstallLock::acquire(install)?;
    delete_old_workspaces(install);
    let plan = plan(&manifest, install, &Cancel::new())?;

    // Everything is copied onto the install folder's drive and checked there first, so that the update itself is
    // only renames.
    let workspace = tempfile::Builder::new()
        .prefix(&format!("{RESERVED_PREFIX}-"))
        .tempdir_in(install)
        .at("create a folder in", install)?;
    let mut changes = Vec::new();
    for path in &plan.removals {
        changes.push(Change::new(install, path, None)?);
    }
    let staged_files = stage.join(STAGED_FILES);
    for (index, file) in plan.files.iter().enumerate() {
        let source = local_path(&staged_files, &file.path)?;
        let new = workspace.path().join(format!("{index}.new"));
        std::fs::copy(&source, &new).at("copy", &source)?;
        if hash_file(&new)? != (file.size, file.sha256.clone()) {
            return untrusted(format!("{} failed verification.", source.display()));
        }
        flush(&new)?;
        changes.push(Change::new(install, &file.path, Some(new))?);
    }
    // Last, so that a copy cut off halfway still counts as the old version and gets repaired by the next update.
    let list = workspace.path().join("list.new");
    std::fs::write(&list, to_json(&manifest.file_list())).at("write", &list)?;
    flush(&list)?;
    changes.push(Change::new(install, FILE_LIST_NAME, Some(list))?);

    commit(&mut changes, install, workspace, retry_for)?;
    manifest.version()
}

fn flush(path: &Path) -> Result<()> {
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .at("write", path)
}

/// One file to replace, add or, without `new`, delete.
struct Change {
    target: PathBuf,
    new: Option<PathBuf>,
    /// Where the old file went.
    backup: Option<PathBuf>,
    placed: bool,
}

impl Change {
    fn new(install: &Path, path: &str, new: Option<PathBuf>) -> Result<Self> {
        let target = local_path(install, path)?;
        if target.is_dir() {
            return invalid(format!("{} is a folder.", target.display()));
        }
        Ok(Self {
            target,
            new,
            backup: None,
            placed: false,
        })
    }
}

fn commit(
    changes: &mut [Change],
    install: &Path,
    workspace: TempDir,
    retry_for: Duration,
) -> Result<()> {
    let deadline = Instant::now() + retry_for;
    let mut created = Vec::new();
    let result = changes
        .iter_mut()
        .enumerate()
        .try_for_each(|(index, change)| {
            if change.target.try_exists().at("look up", &change.target)? {
                let backup = workspace.path().join(format!("{index}.old"));
                rename(&change.target, &backup, deadline).at("replace", &change.target)?;
                change.backup = Some(backup);
            }
            if let Some(new) = &change.new {
                create_parents(&change.target, install, &mut created)?;
                rename(new, &change.target, deadline).at("replace", &change.target)?;
                change.placed = true;
            }
            Ok(())
        });
    let Err(error) = result else { return Ok(()) };

    let deadline = Instant::now() + retry_for;
    let mut stuck = Vec::new();
    for change in changes.iter().rev() {
        let undone = (|| {
            if let (true, Some(new)) = (change.placed, &change.new) {
                rename(&change.target, new, deadline)?;
            }
            change
                .backup
                .as_ref()
                .map_or(Ok(()), |backup| rename(backup, &change.target, deadline))
        })();
        if undone.is_err() {
            stuck.push(change.target.display().to_string());
        }
    }
    for folder in created.iter().rev() {
        let _ = std::fs::remove_dir(folder);
    }
    if stuck.is_empty() {
        return Err(error);
    }
    // The only copies of those files are in there.
    let kept = workspace.keep();
    invalid(format!(
        "{error}. Couldn't restore {}; the old files are in {}",
        stuck.join(", "),
        kept.display()
    ))
}

fn create_parents(target: &Path, install: &Path, created: &mut Vec<PathBuf>) -> Result<()> {
    let missing: Vec<_> = target
        .ancestors()
        .skip(1)
        .take_while(|folder| *folder != install && !folder.exists())
        .collect();
    for folder in missing.into_iter().rev() {
        std::fs::create_dir(folder).at("create", folder)?;
        created.push(folder.to_owned());
    }
    Ok(())
}

fn rename(from: &Path, to: &Path, deadline: Instant) -> std::io::Result<()> {
    loop {
        match std::fs::rename(from, to) {
            // Access denied, sharing violation, lock violation.
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

/// Left by an update that was cut off, or that couldn't delete a file that was still in use.
fn delete_old_workspaces(install: &Path) {
    for entry in std::fs::read_dir(install).into_iter().flatten().flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(&format!("{RESERVED_PREFIX}-")));
        if ours && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Keeps a second update out of an install folder, and proves that the folder is writable. Gone when dropped.
pub(crate) struct InstallLock {
    _file: File,
}

impl InstallLock {
    pub fn acquire(install: &Path) -> Result<Self> {
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const DELETE: u32 = 0x1_0000;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let path = install.join(format!("{RESERVED_PREFIX}.lock"));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .access_mode(GENERIC_WRITE | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&path)
            .at("lock", &path)?;
        Ok(Self { _file: file })
    }
}

pub(crate) fn current_process() -> HANDLE {
    // SAFETY: returns a constant that needs no closing.
    unsafe { GetCurrentProcess() }
}

/// When a process started. With its id this names one process, because ids are reused.
pub(crate) fn created_at(process: HANDLE) -> Result<u64> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is open for the call and the pointers are to live locals.
    if unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return Err(last_error("Couldn't identify the running Winshot"));
    }
    Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

fn wait_for_exit(pid: u32, created: u64, timeout: Duration) -> Result<()> {
    // SAFETY: takes no pointers.
    let handle = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if handle.is_null() {
        // SAFETY: takes no pointers.
        return match unsafe { GetLastError() } {
            ERROR_INVALID_PARAMETER => Ok(()), // No such process: it has already exited.
            _ => Err(last_error("Couldn't wait for Winshot to quit")),
        };
    }
    // SAFETY: OpenProcess returned this handle to us alone.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    if created_at(process.as_raw_handle())? != created {
        return Ok(());
    }
    // SAFETY: the handle is open for the call.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), timeout.as_millis() as u32) } {
        WAIT_OBJECT_0 => Ok(()),
        _ => invalid("Winshot is still running."),
    }
}

fn last_error(context: &str) -> UpdateError {
    UpdateError::Io {
        context: context.into(),
        source: std::io::Error::last_os_error(),
    }
}

/// Updates the version Windows lists under Installed apps, if that entry is for this folder.
fn set_listed_version(install: &Path, version: &Version) {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(&format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{INSTALLER_APP_ID}_is1"
    ));
    let mut location = [0u16; 1024];
    let mut size = size_of_val(&location) as u32;
    // SAFETY: the strings end in NUL and `size` is the buffer's size in bytes.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("InstallLocation").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            location.as_mut_ptr().cast(),
            &mut size,
        )
    } == 0;
    let end = location.iter().position(|&c| c == 0).unwrap_or(0);
    let location = String::from_utf16_lossy(&location[..end]);
    if !found
        || !location
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(&install.to_string_lossy())
    {
        return;
    }
    let text = wide(&version.to_string());
    // SAFETY: the strings end in NUL and the length is the text's size in bytes, NUL included.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("DisplayVersion").as_ptr(),
            REG_SZ,
            text.as_ptr().cast(),
            size_of_val(&text[..]) as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, files_in, trusted, v};

    /// A fixture whose 2.0.0 is staged, as [`crate::PreparedUpdate::launch`] leaves it.
    fn staged() -> (Fixture, PathBuf) {
        let fixture = Fixture::new();
        let stage = fixture.stage(&Cancel::new()).unwrap();
        (fixture, stage)
    }

    fn apply_now(fixture: &Fixture, stage: &Path) -> Result<Version> {
        apply(stage, &fixture.install, &trusted(), Duration::ZERO)
    }

    #[test]
    fn applying_makes_the_install_match_the_release() {
        let (fixture, stage) = staged();
        std::fs::write(fixture.install.join("unins000.exe"), "not ours").unwrap();
        assert_eq!(apply_now(&fixture, &stage).unwrap(), v("2.0.0"));
        let mut expected = files_in(&fixture.publish);
        expected.push(("unins000.exe".into(), b"not ours".to_vec()));
        expected.push((
            FILE_LIST_NAME.into(),
            to_json(&fixture.manifest.file_list()).into_bytes(),
        ));
        expected.sort();
        assert_eq!(files_in(&fixture.install), expected);
        assert!(
            apply_now(&fixture, &stage).is_err(),
            "the same version again"
        );
    }

    #[test]
    fn a_file_in_use_rolls_everything_back() {
        // The new file list is last, so by then every other change has been made.
        for name in ["Winshot.exe", "obsolete.txt", FILE_LIST_NAME] {
            let (fixture, stage) = staged();
            let before = files_in(&fixture.install);
            // Readable, so that planning works, but not renamable.
            let open = OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(fixture.install.join(name))
                .unwrap();
            let error = apply_now(&fixture, &stage).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
            drop(open);
            assert_eq!(files_in(&fixture.install), before);
            assert!(!fixture.install.join("Resources").exists());
            apply_now(&fixture, &stage).unwrap();
        }
    }

    #[test]
    fn a_briefly_busy_file_is_retried() {
        let (fixture, stage) = staged();
        let open = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(fixture.install.join(APP_EXE))
            .unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(open);
        });
        apply(
            &stage,
            &fixture.install,
            &trusted(),
            Duration::from_secs(10),
        )
        .unwrap();
    }

    #[test]
    fn a_bad_stage_leaves_the_install_alone() {
        let damages: [fn(&Path); 4] = [
            |stage| std::fs::write(stage.join("files/Winshot.exe"), "evil").unwrap(),
            |stage| std::fs::remove_file(stage.join("files/Resources/new.txt")).unwrap(),
            |stage| std::fs::remove_file(stage.join(MANIFEST_NAME)).unwrap(),
            |stage| {
                let path = stage.join(MANIFEST_NAME);
                let text = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("2.0.0", "2.0.1");
                std::fs::write(path, text).unwrap();
            },
        ];
        for damage in damages {
            let (fixture, stage) = staged();
            let before = files_in(&fixture.install);
            damage(&stage);
            assert!(apply_now(&fixture, &stage).is_err());
            assert_eq!(files_in(&fixture.install), before);
        }
    }

    #[test]
    fn a_second_update_is_kept_out() {
        let (fixture, stage) = staged();
        let lock = InstallLock::acquire(&fixture.install).unwrap();
        assert!(apply_now(&fixture, &stage).is_err());
        drop(lock);
        apply_now(&fixture, &stage).unwrap();
    }

    #[test]
    fn the_result_reaches_the_next_launch() {
        let (fixture, stage) = staged();
        let mut child = Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        let created = created_at(child.as_raw_handle()).unwrap();
        let arguments = Arguments {
            stage,
            install: fixture.install.clone(),
            wait_for: Some((child.id(), created)),
            relaunch: false,
        };
        assert!(run(&arguments, &trusted(), Duration::ZERO));
        child.wait().unwrap();
        let updater = fixture.updater();
        assert_eq!(
            updater.take_last_result(),
            Some(LastResult {
                succeeded: true,
                message: "2.0.0".into()
            })
        );
        assert_eq!(updater.take_last_result(), None);

        assert!(!run(&arguments, &trusted(), Duration::ZERO));
        assert!(!updater.take_last_result().unwrap().succeeded);
    }

    #[test]
    fn waiting_ends_for_other_processes_and_times_out_for_this_one() {
        let pid = std::process::id();
        let created = created_at(current_process()).unwrap();
        wait_for_exit(pid, created + 1, Duration::ZERO).unwrap();
        assert!(wait_for_exit(pid, created, Duration::from_millis(10)).is_err());
    }

    #[test]
    fn arguments_are_strict() {
        let parse = |text: &str| Arguments::parse(text.split(' ').map(OsString::from));
        assert!(
            parse(r"--stage C:\w\s --install C:\i --wait-pid 1 --wait-created 2 --relaunch")
                .is_some()
        );
        for text in [
            r"--stage C:\w\s",
            r"--stage s --install C:\i",
            r"--stage C:\w\s --install C:\i --wait-pid 1",
            r"--stage C:\w\s --install C:\i --other",
            r"--stage C:\w\s --install",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
}
