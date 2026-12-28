//! Lets the page draw where Windows puts its title bar, keeping snapping, resizing, the shadow and round corners.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn hide_title_bar(w: &impl HasWindowHandle) {
    let Ok(h) = w.window_handle() else { return };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return };
    let hwnd = h.hwnd.get() as HWND;
    unsafe {
        SetWindowSubclass(hwnd, Some(proc), 1, 0);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

unsafe fn edge(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if w != 0 => {
            // Keep the side and bottom borders Windows wants, and give the page the title bar's place.
            let r = l as *mut RECT;
            let top = (*r).top;
            let res = DefSubclassProc(hwnd, msg, w, l);
            // A maximized window hangs over the screen's edge by the width of its border.
            (*r).top = top + if IsZoomed(hwnd) != 0 { edge(hwnd) } else { 0 };
            res
        }
        WM_NCHITTEST => {
            let res = DefSubclassProc(hwnd, msg, w, l);
            if res == HTCLIENT as LRESULT && IsZoomed(hwnd) == 0 {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut r);
                let y = (l >> 16) as i16 as i32;
                if y < r.top + edge(hwnd) / 2 {
                    return HTTOP as LRESULT;
                }
            }
            res
        }
        _ => DefSubclassProc(hwnd, msg, w, l),
    }
}
