use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
};

/// Close the UI thread's owned native modal before handing the key to the host.
/// An unowned dialog can stay open, so consume the shortcut while it is active.
pub(super) fn allow_shortcut(ui_thread: u32) -> bool {
    let mut dialog: HWND = std::ptr::null_mut();
    unsafe {
        EnumThreadWindows(ui_thread, Some(find_dialog), (&raw mut dialog) as LPARAM);
        if dialog.is_null() {
            return true;
        }
        if GetWindow(dialog, GW_OWNER).is_null() {
            return false;
        }
        let stopped = SendMessageTimeoutW(
            dialog,
            WM_CLOSE,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            250,
            std::ptr::null_mut(),
        );
        stopped != 0 && IsWindowVisible(dialog) == 0
    }
}

unsafe extern "system" fn find_dialog(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 7];
        if IsWindowVisible(hwnd) != 0
            && IsWindowEnabled(hwnd) != 0
            && GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) == 6
            && class[..6].iter().copied().eq("#32770".encode_utf16())
        {
            *(data as *mut HWND) = hwnd;
            return 0;
        }
    }
    1
}
