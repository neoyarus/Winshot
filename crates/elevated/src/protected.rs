//! Changes to the Program Files copy are serialized across accounts.
//! Never follow a junction or adopt a folder writable by a desktop user.
use crate::{
    HELPER,
    identity::{check, installed_path, wide},
    trust::{Installed, Verified, helper_hash, receipt},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, LocalFree},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
};

const DIR_SECURITY: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
const FILE_SECURITY: &str = "O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)";
const RETIRED: &str = "WinshotRust-Elevated.exe.retired-";

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
impl Descriptor {
    fn new(sddl: &str) -> Result<Self> {
        let mut sd = Self(null_mut());
        unsafe {
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(sddl).as_ptr(),
                SDDL_REVISION_1,
                &mut sd.0,
                null_mut(),
            ))?;
        }
        Ok(sd)
    }
    fn secure(&self) -> Result<()> {
        let trusted = |sid: PSID| unsafe {
            !sid.is_null()
                && (IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0
                    || IsWellKnownSid(sid, WinLocalSystemSid) != 0)
        };
        unsafe {
            let mut owner = null_mut();
            let mut defaulted = 0;
            check(GetSecurityDescriptorOwner(
                self.0,
                &mut owner,
                &mut defaulted,
            ))?;
            ensure!(
                trusted(owner),
                "Unexpected owner of Winshot's protected directory"
            );
            let (mut present, mut acl) = (0, null_mut());
            check(GetSecurityDescriptorDacl(
                self.0,
                &mut present,
                &mut acl,
                &mut defaulted,
            ))?;
            ensure!(
                present != 0 && !acl.is_null(),
                "Unprotected Winshot directory"
            );
            for i in 0..(*acl).AceCount {
                let mut ace = null_mut();
                check(GetAce(acl, i.into(), &mut ace))?;
                let header = &*ace.cast::<ACE_HEADER>();
                if header.AceType as u32 == ACCESS_DENIED_ACE_TYPE {
                    continue;
                }
                ensure!(
                    header.AceType as u32 == ACCESS_ALLOWED_ACE_TYPE
                        && header.AceSize as usize >= size_of::<ACCESS_ALLOWED_ACE>(),
                    "Unexpected permission on Winshot directory"
                );
                let data = &*ace.cast::<ACCESS_ALLOWED_ACE>();
                let sid = std::ptr::addr_of!(data.SidStart).cast_mut().cast();
                ensure!(
                    trusted(sid) || data.Mask & !(FILE_GENERIC_READ | FILE_GENERIC_EXECUTE) == 0,
                    "Winshot's protected directory is writable by other users"
                );
            }
        }
        Ok(())
    }
}

pub(crate) struct Directory {
    pub exe: PathBuf,
    _lock: File,
    _dir: File,
}
impl Directory {
    pub fn install(
        &self,
        verified: &mut Verified,
        finish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        publish(
            &self.exe,
            verified,
            &winshot_update::TrustedKeys::embedded(),
            protect,
            finish,
        )
    }
    pub fn lock(create: bool) -> Result<Self> {
        let exe = installed_path()?;
        let dir = exe.parent().unwrap();
        if create {
            let descriptor = Descriptor::new(DIR_SECURITY)?;
            let attrs = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: 0,
            };
            let ok = unsafe { CreateDirectoryW(wide(dir).as_ptr(), &attrs) };
            if ok == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
                    return Err(e.into());
                }
            }
        }
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)?;
        let meta = handle.metadata()?;
        ensure!(
            meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Invalid administrator directory"
        );
        let mut sd = Descriptor(null_mut());
        let result = unsafe {
            GetSecurityInfo(
                handle.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut sd.0,
            )
        };
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        sd.secure()?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
            .open(dir.join(".setup.lock"))
            .context("Another Winshot administrator installation is in progress")?;
        if let Ok(entries) = fs::read_dir(dir) {
            for file in entries.flatten() {
                if file.file_name().to_str().is_some_and(retired_name)
                    && file.file_type().is_ok_and(|t| t.is_file())
                {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
        Ok(Self {
            exe,
            _lock: lock,
            _dir: handle,
        })
    }
    pub fn remove(self) -> Result<()> {
        let folder = self.exe.parent().unwrap().to_owned();
        if self.exe.try_exists()? {
            let retired = retire(&self.exe)?;
            remove_or_defer(&retired)?;
        }
        prune_receipts(&folder, None);
        drop(self);
        // This only succeeds on an empty directory. Never remove unrelated files.
        if fs::remove_dir(&folder).is_err() {
            unsafe {
                MoveFileExW(
                    wide(&folder).as_ptr(),
                    std::ptr::null(),
                    MOVEFILE_DELAY_UNTIL_REBOOT,
                );
            }
        }
        Ok(())
    }
}

fn protect(path: &Path) -> Result<()> {
    let security = Descriptor::new(FILE_SECURITY)?;
    unsafe {
        check(SetFileSecurityW(
            wide(path).as_ptr(),
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            security.0,
        ))?;
    }
    Ok(())
}

fn prune_receipts(dir: &Path, keep: Option<&Path>) {
    if let Ok(files) = fs::read_dir(dir) {
        for file in files.flatten() {
            let name = file.file_name();
            let Some(digest) = name
                .to_str()
                .and_then(|s| s.strip_prefix("WinshotRust-"))
                .and_then(|s| s.strip_suffix(".json"))
            else {
                continue;
            };
            if digest.len() == 64
                && digest.bytes().all(|b| b.is_ascii_hexdigit())
                && file.file_type().is_ok_and(|t| t.is_file())
                && Some(file.path().as_path()) != keep
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

// Keep a signed receipt for each staged image until the swap and registration
// both succeed. Rollback leaves the previous receipt valid.
fn publish(
    exe: &Path,
    verified: &mut Verified,
    keys: &winshot_update::TrustedKeys,
    protect: fn(&Path) -> Result<()>,
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if let Ok(existing) = Installed::using(exe, keys)
        && existing.compatible(&verified.version, &verified.sha256)
    {
        protect(exe)?;
        protect(&receipt(exe, &existing.sha256)?)?;
        return finish();
    }
    let dir = exe
        .parent()
        .context("Missing administrator helper directory")?;
    let proof = receipt(exe, &verified.sha256)?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(verified.signed.as_bytes())?;
    temporary.as_file().sync_all()?;
    let temporary = temporary.into_temp_path();
    protect(&temporary)?;
    temporary.persist(&proof)?;
    if let Err(error) = deploy(exe, verified, protect, finish) {
        let _ = fs::remove_file(&proof);
        return Err(error);
    }
    prune_receipts(dir, Some(&proof));
    Ok(())
}

fn retired_name(name: &str) -> bool {
    name.strip_prefix(RETIRED)
        .is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}
fn retire(exe: &Path) -> Result<PathBuf> {
    let placeholder = tempfile::Builder::new()
        .prefix(RETIRED)
        .rand_bytes(12)
        .tempfile_in(exe.parent().unwrap())?;
    let path = placeholder.path().to_owned();
    placeholder.close()?;
    ensure!(
        retired_name(path.file_name().unwrap().to_str().unwrap()),
        "Invalid staging filename"
    );
    unsafe {
        check(MoveFileExW(
            wide(exe).as_ptr(),
            wide(&path).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        ))?;
    }
    Ok(path)
}
fn remove_or_defer(file: &Path) -> Result<()> {
    if fs::remove_file(file).is_err() {
        unsafe {
            check(MoveFileExW(
                wide(file).as_ptr(),
                std::ptr::null(),
                MOVEFILE_DELAY_UNTIL_REBOOT,
            ))?;
        }
    }
    Ok(())
}

/// Copy from the exact handle that was hashed. The old binary can be
/// executing during an upgrade, so move it aside before publishing the new one.
fn deploy(
    exe: &Path,
    verified: &mut Verified,
    protect: fn(&Path) -> Result<()>,
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(
        exe.file_name() == Some(HELPER.as_ref()),
        "Invalid installation destination"
    );
    if exe.try_exists()? && helper_hash(exe)? == verified.sha256 {
        protect(exe)?;
        return finish();
    }
    let mut staged = tempfile::Builder::new()
        .prefix(".winshot-")
        .tempfile_in(exe.parent().unwrap())?;
    io::copy(&mut verified.helper, &mut staged)?;
    staged.as_file().sync_all()?;
    let staged = staged.into_temp_path();
    protect(&staged)?;
    ensure!(
        helper_hash(&staged)? == verified.sha256,
        "Could not verify staged administrator helper"
    );
    let backup = if exe.try_exists()? {
        Some(retire(exe)?)
    } else {
        None
    };
    let placed = staged.persist_noclobber(exe);
    let result = match placed {
        Ok(()) => {
            let result = finish();
            if result.is_err() {
                fs::remove_file(exe).context("Unable to remove an incomplete installation")?;
            }
            result
        }
        Err(error) => Err(error.into()),
    };
    if let Some(old) = backup {
        if let Err(error) = result {
            fs::rename(old, exe)
                .context("Could not restore Winshot's previous administrator helper")?;
            bail!(error)
        }
        // On self-update the previous image remains in use until exit.
        // The next maintenance pass will collect any still-locked file.
        let _ = fs::remove_file(old);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::tests::Fixture;
    #[test]
    fn protection_rejects_weak_permissions_and_non_admin_owner() {
        Descriptor::new(DIR_SECURITY).unwrap().secure().unwrap();
        Descriptor::new(FILE_SECURITY).unwrap().secure().unwrap();
        for bad in [
            "O:BUG:BAD:P(A;;FR;;;BU)",
            "O:BAG:BAD:P(A;;FA;;;BU)",
            "O:BAG:BAD:P(A;;FW;;;WD)",
            "O:BAG:BAD:P(A;;WD;;;AU)",
        ] {
            assert!(Descriptor::new(bad).unwrap().secure().is_err());
        }
    }
    #[test]
    fn an_open_process_can_finish_while_its_replacement_is_published() {
        use std::{
            io::Read,
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        const CHILD: &str = "WINSHOT_ELEVATED_TEST_WAIT_FOR_PARENT";
        if std::env::var_os(CHILD).is_some() {
            // A copy of this test runner stands in for the active image.
            // It only waits for its parent to close the private stdin pipe.
            let _ = std::io::stdin().read(&mut [0u8; 1]);
            return;
        }
        let fixture = Fixture::new();
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(HELPER);
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut child = Command::new(&exe)
            .args([
                "--exact",
                "protected::tests::an_open_process_can_finish_while_its_replacement_is_published",
            ])
            .env(CHILD, "1")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let changed = publish(
            &exe,
            &mut fixture.verified().unwrap(),
            &fixture.keys,
            |_| Ok(()),
            || Ok(()),
        );
        let still_running = child.try_wait().unwrap().is_none();
        drop(child.stdin.take());
        let exit = child.wait().unwrap();
        changed.unwrap();
        assert!(still_running && exit.success());
        assert_eq!(fs::read(exe).unwrap(), b"verified helper");
    }
    #[test]
    fn install_replace_and_registration_rollback_in_private_sandbox() {
        let f = Fixture::new();
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(HELPER);
        let fail = || bail!("synthetic registration failure");
        assert!(publish(&exe, &mut f.verified().unwrap(), &f.keys, |_| Ok(()), fail).is_err());
        assert!(!exe.exists());
        fs::write(&exe, b"previous helper").unwrap();
        assert!(publish(&exe, &mut f.verified().unwrap(), &f.keys, |_| Ok(()), fail).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"previous helper");
        publish(
            &exe,
            &mut f.verified().unwrap(),
            &f.keys,
            |_| Ok(()),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"verified helper");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        let prior = Installed::using(&exe, &f.keys).unwrap();
        assert_eq!(prior.version.to_string(), "1.2.3");
        let next = Fixture::build(None, "1.3.0", b"newer signed helper");
        assert!(
            publish(
                &exe,
                &mut next.verified().unwrap(),
                &f.keys,
                |_| Ok(()),
                fail
            )
            .is_err()
        );
        assert_eq!(
            Installed::using(&exe, &f.keys).unwrap().sha256,
            prior.sha256
        );
        publish(
            &exe,
            &mut next.verified().unwrap(),
            &f.keys,
            |_| Ok(()),
            || Ok(()),
        )
        .unwrap();
        // A second user on the previous app version keeps the newer helper.
        publish(
            &exe,
            &mut f.verified().unwrap(),
            &f.keys,
            |_| Ok(()),
            || Ok(()),
        )
        .unwrap();
        let current = Installed::using(&exe, &f.keys).unwrap();
        assert_eq!(current.version.to_string(), "1.3.0");
        assert!(current.compatible(&prior.version, &prior.sha256));
        assert!(!prior.compatible(&current.version, &current.sha256));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        fs::write(receipt(&exe, &current.sha256).unwrap(), &f.signed).unwrap();
        assert!(Installed::using(&exe, &f.keys).is_err());
        assert!(receipt(&exe, "../other.json").is_err());
        assert!(!retired_name("WinshotRust-Elevated.exe.retired-my-file"));
    }
}
