//! The Win32 side of the borderless gallery windows. Everything here runs on
//! the UI thread. Menus, dialogs and drags block it and keep pumping messages.
use crate::platform::{self, desktop::Region, wide};
use anyhow::{Context, Result, ensure};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use std::{
    num::NonZeroIsize,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::Ole::{DROPEFFECT_COPY, OleInitialize, OleUninitialize},
    UI::{Input::KeyboardAndMouse::ReleaseCapture, Shell::*, WindowsAndMessaging::*},
};
use winshot_resources::tr;

/// Keeps a window at a physical frame and opacity. winit resizes a window that
/// enters a display with another scale, so the frame is checked every time.
#[derive(Default)]
pub struct Window {
    alpha: Option<u8>,
    style: u32,
    styled: bool,
    /// Whether Windows rounds the corners (Windows 11).
    pub rounded: bool,
}

impl Window {
    /// Extended styles to keep in addition to those winit sets.
    pub fn new(style: u32) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }

    pub fn sync(&mut self, hwnd: HWND, frame: Region, opacity: f32, corners: i32) {
        if hwnd.is_null() {
            return;
        }
        let alpha = (opacity.clamp(0., 1.) * 255.).round() as u8;
        if alpha < 255 {
            self.style |= WS_EX_LAYERED;
        }
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let restyled = style & self.style != self.style;
            if restyled {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (style | self.style) as i32);
            }
            if self.style & WS_EX_LAYERED != 0
                && (restyled || self.alpha != Some(alpha))
                && SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
            {
                self.alpha = Some(alpha);
            }
            if !self.styled {
                self.styled = true;
                self.rounded = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    (&raw const corners).cast(),
                    4,
                ) >= 0;
                let border = DWMWA_COLOR_NONE;
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR as u32,
                    (&raw const border).cast(),
                    4,
                );
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect) != 0 && Region::from_rect(rect) != frame {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    frame.x,
                    frame.y,
                    frame.w as i32,
                    frame.h as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
                );
            }
        }
    }

    /// Lets clicks through, for a window that only exists to own a share sheet.
    pub fn click_through(&mut self) {
        self.style |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
    }
}

pub fn focused(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { GetForegroundWindow() } == hwnd
}

pub fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) != 0 }
}

pub struct Backdrop(HWND);

impl Backdrop {
    pub fn new(panel: HWND, area: Region) -> Result<Self> {
        use windows_sys::core::w;
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                null(),
                WS_POPUP,
                area.x,
                area.y,
                area.w as i32,
                area.h as i32,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            ensure!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
            let backdrop = Self(hwnd);
            ensure!(
                SetWindowSubclass(hwnd, Some(backdrop_message), 1, panel as usize) != 0
                    && SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) != 0,
                "{}",
                std::io::Error::last_os_error()
            );
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            Ok(backdrop)
        }
    }

    pub fn set_visible(&self, visible: bool) {
        platform::set_capture_visibility(self.0, visible);
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn backdrop_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    panel: usize,
) -> LRESULT {
    match message {
        WM_NCHITTEST => HTCLIENT as LRESULT,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            unsafe { PostMessageW(panel as HWND, WM_CLOSE, 0, 0) };
            0
        }
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

pub fn screens() -> Vec<Region> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, rect: *mut RECT, list: LPARAM) -> i32 {
        unsafe { (*(list as *mut Vec<Region>)).push(Region::from_rect(*rect)) };
        1
    }
    let mut list: Vec<Region> = vec![];
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(add), (&raw mut list) as LPARAM);
    }
    list
}

/// Runs a dialog that has no owner window, which a topmost window would cover.
pub fn below_dialog<T>(hwnd: HWND, run: impl FnOnce() -> T) -> T {
    let order = |after| {
        if !hwnd.is_null() {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, flags) };
        }
    };
    order(HWND_NOTOPMOST);
    let result = run();
    order(HWND_TOPMOST);
    result
}

/// Drags a file as Explorer does, with its preview under the cursor. Returns
/// once the button is released, and whether a target took the file.
pub fn drag_file(hwnd: HWND, path: &Path) -> Result<bool> {
    use windows::Win32::{
        System::Com::IDataObject,
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
    };
    use windows_core::{HSTRING, Interface};
    struct Ole(bool);
    impl Drop for Ole {
        fn drop(&mut self) {
            if self.0 {
                unsafe { OleUninitialize() };
            }
        }
    }
    let _ole = Ole(unsafe { OleInitialize(null()) } >= 0);
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)
            .context("The image file is unavailable")?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
        // egui's window still has the mouse captured from the press.
        ReleaseCapture();
        let mut effect = 0;
        // Only offer a copy. A target may never move or delete the source.
        let status = SHDoDragDrop(
            hwnd,
            data.as_raw(),
            null_mut(),
            DROPEFFECT_COPY,
            &mut effect,
        );
        ensure!(status >= 0, "Windows could not start the drag");
        Ok(status == DRAGDROP_S_DROP && effect & DROPEFFECT_COPY != 0)
    }
}

pub fn open_with(owner: HWND, path: &Path) -> Result<()> {
    const CANCELLED: i32 = 0x8007_04C7_u32 as i32;
    let file = wide(path);
    let info = OPENASINFO {
        pcszFile: file.as_ptr(),
        pcszClass: null(),
        oaifInFlags: OAIF_EXEC,
    };
    let status = unsafe { SHOpenWithDialog(owner, &info) };
    ensure!(
        status >= 0 || status == CANCELLED,
        "Windows could not open the file: {}",
        std::io::Error::from_raw_os_error(status)
    );
    Ok(())
}

/// Lets an rfd dialog be modal to a view's window.
pub struct Owner(pub HWND);
impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        // The view's window outlives the modal dialog that borrows it.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd)))
        })
    }
}
impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

/// A row of a context menu. Without a command it is a separator.
#[derive(Debug)]
pub struct Item<T> {
    pub title: &'static str,
    pub symbol: &'static str,
    pub shortcut: &'static str,
    pub command: Option<T>,
}

impl<T> Item<T> {
    pub fn new(title: &'static str, symbol: &'static str, command: T) -> Self {
        Self {
            title,
            symbol,
            shortcut: "",
            command: Some(command),
        }
    }
    pub fn key(mut self, shortcut: &'static str) -> Self {
        self.shortcut = shortcut;
        self
    }
    pub fn separator() -> Self {
        Self {
            title: "",
            symbol: "",
            shortcut: "",
            command: None,
        }
    }
}

fn caption(title: &str, shortcut: &str) -> String {
    let title = title
        .replace('&', "&&")
        .replace(|c: char| c.is_control(), " ");
    if shortcut.is_empty() {
        title
    } else {
        format!("{title}\t{shortcut}")
    }
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

/// A menu image: BGRA with premultiplied alpha, top row first.
fn bitmap(symbol: &str, size: u32, color: [u8; 4]) -> Option<Bitmap> {
    let image = winshot_resources::icon(symbol, size, color)?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    unsafe {
        let handle = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if handle.is_null() || bits.is_null() {
            return None;
        }
        let result = Bitmap(handle);
        let out = std::slice::from_raw_parts_mut(bits.cast::<u8>(), image.as_raw().len());
        for (out, pixel) in out.as_chunks_mut::<4>().0.iter_mut().zip(image.pixels()) {
            let [r, g, b, a] = pixel.0;
            let scale = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
            out.copy_from_slice(&[scale(b), scale(g), scale(r), a]);
        }
        Some(result)
    }
}

/// Whether menus have light text. The tray applies the user's app theme to the
/// whole process, so the menu's own text color is only a fallback.
fn dark_menus() -> bool {
    use windows_sys::{Win32::System::Registry::*, core::w};
    let (mut light, mut size) = (1u32, 4u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut light).cast(),
            &mut size,
        );
    }
    light == 0
}

struct Popup {
    menu: HMENU,
    /// Menus don't own their images.
    _images: Vec<Bitmap>,
}
impl Popup {
    fn new<T>(items: &[Item<T>], size: u32, color: [u8; 4]) -> Self {
        let menu = unsafe { CreatePopupMenu() };
        let mut images = vec![];
        for (index, item) in items.iter().enumerate() {
            unsafe {
                if item.command.is_none() {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    continue;
                }
                let text = wide(caption(&tr(item.title), item.shortcut));
                AppendMenuW(menu, MF_STRING, index + 1, text.as_ptr());
                if let Some(image) = bitmap(item.symbol, size, color) {
                    let info = MENUITEMINFOW {
                        cbSize: size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_BITMAP,
                        hbmpItem: image.0,
                        ..Default::default()
                    };
                    SetMenuItemInfoW(menu, index as u32, 1, &info);
                    images.push(image);
                }
            }
        }
        Self {
            menu,
            _images: images,
        }
    }
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.menu) };
    }
}

/// Shows a context menu at the cursor and waits for a choice. Without one, the
/// window that was active before gets the focus back.
pub fn menu<T: Copy>(hwnd: HWND, items: &[Item<T>]) -> Option<T> {
    if hwnd.is_null() {
        return None;
    }
    let (x, y) = platform::desktop::cursor();
    let scale = platform::desktop::monitor((x, y)).scale;
    let color = if dark_menus() {
        [0xF2, 0xF2, 0xF2, 255]
    } else {
        [0x1A, 0x1A, 0x1A, 255]
    };
    let popup = Popup::new(items, (16. * scale).round() as u32, color);
    let choice = unsafe {
        let previous = GetForegroundWindow();
        // Otherwise a click elsewhere doesn't close the menu.
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenuEx(
            popup.menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            x,
            y,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        // Clicking another window already moved the focus there.
        if choice == 0 && previous != hwnd && focused(hwnd) {
            platform::focus(previous);
        }
        choice
    };
    items.get((choice as usize).checked_sub(1)?)?.command
}

pub fn activating_menu<T: Copy>(hwnd: HWND, items: &[Item<T>]) -> Option<T> {
    if hwnd.is_null() {
        return None;
    }
    let previous = unsafe { GetForegroundWindow() };
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(hwnd, GWL_EXSTYLE, style & !(WS_EX_NOACTIVATE as i32));
    }
    let choice = menu(hwnd, items);
    platform::non_activating_tool(hwnd);
    if previous != hwnd && focused(hwnd) {
        platform::focus(previous);
    }
    choice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_text_is_literal() {
        assert_eq!(caption("Run OCR & QR", ""), "Run OCR && QR");
        assert_eq!(caption("a\tb", "Ctrl+C"), "a b\tCtrl+C");
    }

    #[test]
    fn menu_commands_skip_separators() {
        let items = [
            Item::new("Copy", "doc.on.doc", 'c').key("Ctrl+C"),
            Item::separator(),
            Item::new("Delete", "trash", 'd'),
        ];
        let popup = Popup::new(&items, 20, [255; 4]);
        unsafe {
            assert_eq!(GetMenuItemCount(popup.menu), 3);
            assert_eq!(GetMenuItemID(popup.menu, 0), 1);
            assert_eq!(GetMenuItemID(popup.menu, 2), 3);
        }
        assert_eq!(popup._images.len(), 2);
    }

    #[test]
    fn windows_keep_their_frame_style_and_opacity() {
        use windows_sys::core::w;
        // Never shown, so this does not disturb the desktop.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                50,
                50,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        let style = || unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        let state = || unsafe {
            let (mut rect, mut alpha) = (RECT::default(), 0);
            GetWindowRect(hwnd, &mut rect);
            GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, null_mut());
            (Region::from_rect(rect), alpha)
        };
        // A session without a desktop compositor refuses any opacity.
        let mut composed = 0;
        unsafe { DwmIsCompositionEnabled(&mut composed) };
        let opacity = |alpha: u8| if composed != 0 { alpha } else { 0 };
        let mut window = Window::new(WS_EX_NOACTIVATE);
        let frame = Region::new(-30, 7, 240, 160);
        window.sync(hwnd, frame, 1., DWMWCP_ROUND);
        assert_eq!(state().0, frame);
        // An opaque window is not layered until it first fades.
        assert_eq!(
            style() & (WS_EX_NOACTIVATE | WS_EX_LAYERED),
            WS_EX_NOACTIVATE
        );
        window.sync(hwnd, frame, 0.5, DWMWCP_ROUND);
        assert_eq!(state(), (frame, opacity(128)));
        // winit resizes windows and resets their styles on its own.
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                90,
                90,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            SetWindowLongW(hwnd, GWL_EXSTYLE, 0);
        }
        window.sync(hwnd, frame, 1., DWMWCP_ROUND);
        assert_eq!(state(), (frame, opacity(255)));
        assert_ne!(style() & WS_EX_NOACTIVATE, 0);
        assert!(!visible(hwnd));
        unsafe { DestroyWindow(hwnd) };
    }
}
