//! The editor draws its own caption. Give only its outside edges back to
//! Windows for native resizing, without covering the buttons or drawing area.
use windows_sys::Win32::{
    Foundation::*,
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub fn install(hwnd: HWND) -> bool {
    unsafe { SetWindowSubclass(hwnd, Some(frame), 1, 0) != 0 }
}

fn edge(r: RECT, x: i32, y: i32, border: i32) -> Option<u32> {
    if x < r.left || y < r.top || x >= r.right || y >= r.bottom {
        return None;
    }
    let row = if y < r.top + border {
        -1
    } else if y >= r.bottom - border {
        1
    } else {
        0
    };
    let col = if x < r.left + border {
        -1
    } else if x >= r.right - border {
        1
    } else {
        0
    };
    Some(match (row, col) {
        (-1, -1) => HTTOPLEFT,
        (-1, 0) => HTTOP,
        (-1, 1) => HTTOPRIGHT,
        (0, -1) => HTLEFT,
        (0, 1) => HTRIGHT,
        (1, -1) => HTBOTTOMLEFT,
        (1, 0) => HTBOTTOM,
        (1, 1) => HTBOTTOMRIGHT,
        _ => return None,
    })
}

unsafe extern "system" fn frame(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCHITTEST && IsZoomed(hwnd) == 0 {
            // Screen coordinates in this message are signed, including on
            // monitors to the left of or above the primary monitor.
            let x = l as i16 as i32;
            let y = (l >> 16) as i16 as i32;
            let border = (GetDpiForWindow(hwnd) / 24).clamp(4, 32) as i32;
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r) != 0
                && let Some(hit) = edge(r, x, y, border)
            {
                return hit as LRESULT;
            }
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(frame), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_scale_and_accept_negative_screen_coordinates() {
        let r = RECT {
            left: -1570,
            top: -100,
            right: -410,
            bottom: 530,
        };
        assert_eq!(edge(r, -1569, -96, 6), Some(HTTOPLEFT));
        assert_eq!(edge(r, -412, 525, 6), Some(HTBOTTOMRIGHT));
        assert_eq!(edge(r, -490, -94, 6), None);
        assert_eq!(edge(r, -411, 190, 6), Some(HTRIGHT));
        assert_eq!(edge(r, -410, 190, 6), None);
    }
}
