//! The few window behaviours that need Win32 directly.

use std::ffi::OsStr;

use eframe::egui::{Rect, pos2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, IsIconic, SW_RESTORE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowPos, ShowWindow,
};
use windows::core::{HSTRING, w};

pub const TITLE: &str = "Thermal Eye";

/// Returns false, after raising the running window, if the app is already open.
pub fn claim_single_instance() -> bool {
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\ThermalEyeWidget"));
        if mutex.is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            // The handle stays open for the life of the process, holding the name.
            return true;
        }
        if let Ok(window) = FindWindowW(None, &HSTRING::from(TITLE)) {
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
        false
    }
}

pub fn open_url(url: &str) {
    open(url.as_ref());
}

/// Opens a page in the browser, or a folder in Explorer.
pub fn open(target: &OsStr) {
    let target = HSTRING::from(target);
    let _ = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
}

fn hwnd(window: &impl HasWindowHandle) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// The raw window handle, for another thread to restore or close the window.
pub fn handle(window: &impl HasWindowHandle) -> Option<isize> {
    hwnd(window).map(|hwnd| hwnd.0 as isize)
}

// Window positions are kept in physical pixels. Logical points depend on the
// scaling of the monitor the window is on, so with mixed scaling a position saved
// on one monitor lands somewhere else when restored on another.

/// Guards against a saved position on a monitor that is no longer attached.
pub fn is_on_screen(position: [f32; 2]) -> bool {
    let corner = POINT { x: position[0] as i32 + 40, y: position[1] as i32 + 20 };
    // Before there is a window, Windows counts a scaled screen in larger pixels, which
    // would leave out its right and bottom parts.
    unsafe {
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let monitor = MonitorFromPoint(corner, MONITOR_DEFAULTTONULL);
        SetThreadDpiAwarenessContext(before);
        !monitor.is_invalid()
    }
}

/// The window, and the part of its screen that the taskbar leaves free.
#[derive(Clone, Copy)]
pub struct Place {
    pub window: Rect,
    pub screen: Rect,
}

/// Where the window is, or `None` while it is minimised.
pub fn place(window: &impl HasWindowHandle) -> Option<Place> {
    let hwnd = hwnd(window)?;
    let mut rect = RECT::default();
    let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        GetWindowRect(hwnd, &mut rect).ok()?;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor).ok().ok()?;
    }
    let area = |r: RECT| Rect::from_min_max(pos2(r.left as f32, r.top as f32), pos2(r.right as f32, r.bottom as f32));
    Some(Place { window: area(rect), screen: area(monitor.rcWork) })
}

pub fn move_to(window: &impl HasWindowHandle, position: [f32; 2]) {
    let Some(hwnd) = hwnd(window) else { return };
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(hwnd, None, position[0] as i32, position[1] as i32, 0, 0, flags) };
}

/// Asks DWM for the standard Windows 11 rounded corners on the frameless window.
pub fn round_corners(window: &impl HasWindowHandle) {
    let Some(hwnd) = hwnd(window) else { return };
    let preference = DWMWCP_ROUND;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const preference).cast(),
            size_of_val(&preference) as u32,
        )
    };
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};

    use super::*;

    #[test]
    fn a_window_can_be_anywhere_on_a_scaled_screen() {
        // The size in physical pixels, whatever the scaling. Only a scaled screen puts this to the test.
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        assert!(unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool());
        let corner = [mode.dmPelsWidth as f32 - 60.0, mode.dmPelsHeight as f32 - 60.0];
        assert!(is_on_screen([0.0, 0.0]) && is_on_screen(corner), "{corner:?}");
        assert!(!is_on_screen([-30_000.0, 0.0]));
    }
}
