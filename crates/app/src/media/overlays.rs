//! Local previews of recording effects. The same clicks and approved shortcut
//! labels already used by the recorder are drawn in small click-through windows.
//! Capture must exclude each window so a baked or editable effect appears once.
use crate::platform::layered::Dib;
use anyhow::{Context, Result, ensure};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};
use winshot_recording::{LiveEffects, OverlayFrame};

pub(super) struct Preview {
    input: LiveEffects,
    windows: Vec<Window>,
}

impl Preview {
    pub fn new(input: LiveEffects) -> Self {
        Self {
            input,
            windows: vec![],
        }
    }

    pub fn update(&mut self, paused: bool) -> Result<()> {
        let frames = self.input.update();
        if paused {
            self.windows.clear();
        } else if let Some(frames) = frames {
            self.windows.truncate(frames.len());
            for (index, frame) in frames.iter().enumerate() {
                if index == self.windows.len() {
                    self.windows.push(Window::new()?);
                }
                self.windows[index].present(frame)?;
            }
        }
        Ok(())
    }
}

struct Window {
    hwnd: HWND,
    surface: Option<Dib>,
    visible: bool,
}

impl Window {
    fn new() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: w!("Winshot.RecordingEffect"),
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
                "Could not register recording overlays"
            );
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                class.lpszClassName,
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            ensure!(!hwnd.is_null(), "Could not create a recording overlay");
            let window = Self {
                hwnd,
                surface: None,
                visible: false,
            };
            ensure!(
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0,
                "Could not exclude recording effects from screen capture"
            );
            Ok(window)
        }
    }

    fn present(&mut self, frame: &OverlayFrame) -> Result<()> {
        let rect = frame.rect;
        let (w, h) = (rect.width as usize, rect.height as usize);
        if self
            .surface
            .as_ref()
            .is_none_or(|s| s.width != w || s.height != h)
        {
            self.surface = Some(Dib::new(w, h)?);
        }
        let mut affinity = WDA_NONE;
        ensure!(
            unsafe { GetWindowDisplayAffinity(self.hwnd, &mut affinity) } != 0
                && affinity == WDA_EXCLUDEFROMCAPTURE,
            "Windows could not isolate the recording overlay"
        );
        self.surface
            .as_mut()
            .context("Missing overlay surface")?
            .present(self.hwnd, rect.x, rect.y, |pixels| frame.write_bgra(pixels))?;
        if !self.visible {
            let flags =
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER;
            ensure!(
                unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) } != 0,
                "Could not show recording effects"
            );
            self.visible = true;
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}
