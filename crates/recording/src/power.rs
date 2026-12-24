//! Keeping the computer awake, noticing sleep, and watching free disk space.

use crate::{engine::Shared, mf};
use anyhow::{Result, ensure};
use std::{ffi::c_void, path::Path};
use windows::Win32::{
    Foundation::HANDLE,
    Media::{timeBeginPeriod, timeEndPeriod},
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::Power::*,
    UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMSUSPEND},
};

/// Prevents idle sleep and gives waits millisecond precision. Belongs to the thread that created it.
pub struct Awake;

impl Awake {
    pub fn new() -> Self {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        unsafe {
            timeEndPeriod(1);
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

/// Ends the recording when the computer goes to sleep, so the file is complete before it does.
pub struct SuspendWatch {
    registration: *mut c_void,
    _parameters: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
    _shared: Box<Shared>,
}

impl SuspendWatch {
    pub fn new(shared: Shared) -> Option<Self> {
        let shared = Box::new(shared);
        let parameters = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(suspended),
            Context: (&raw const *shared).cast_mut().cast(),
        });
        let mut registration = std::ptr::null_mut();
        let recipient = HANDLE((&raw const *parameters).cast_mut().cast());
        let result = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                recipient,
                &mut registration,
            )
        };
        result.is_ok().then_some(Self {
            registration,
            _parameters: parameters,
            _shared: shared,
        })
    }
}

impl Drop for SuspendWatch {
    fn drop(&mut self) {
        // Waits for a running callback, so it never sees freed memory.
        let _ = unsafe {
            PowerUnregisterSuspendResumeNotification(HPOWERNOTIFY(self.registration as isize))
        };
    }
}

unsafe extern "system" fn suspended(
    context: *const c_void,
    kind: u32,
    _setting: *const c_void,
) -> u32 {
    if kind == PBT_APMSUSPEND {
        let shared = unsafe { &*(context as *const Shared) };
        shared.fail("the computer went to sleep");
    }
    0
}

pub fn check_disk(folder: &Path, minimum: u64) -> Result<()> {
    let mut free = 0;
    // A drive that cannot answer, such as some network drives, is given the benefit of the doubt.
    if unsafe { GetDiskFreeSpaceExW(&mf::path(folder), Some(&mut free), None, None) }.is_ok() {
        ensure!(free >= minimum, "there is not enough free disk space");
    }
    Ok(())
}
