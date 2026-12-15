//! Resolve Windows 10 1607 DPI helpers optionally for 1507/1511.
use std::sync::OnceLock;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        UI::{
            Controls::{HTHEME, OpenThemeData},
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{AdjustWindowRectEx, WINDOW_EX_STYLE, WINDOW_STYLE},
        },
    },
    core::{BOOL, PCWSTR, s, w},
};

pub(crate) unsafe fn get_dpi_for_window(hwnd: HWND) -> u32 {
    type GetDpi = unsafe extern "system" fn(HWND) -> u32;
    static API: OnceLock<Option<GetDpi>> = OnceLock::new();
    let api = API.get_or_init(|| unsafe {
        let module = GetModuleHandleW(w!("user32.dll")).ok()?;
        GetProcAddress(module, s!("GetDpiForWindow"))
            .map(|proc| std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDpi>(proc))
    });
    if let Some(api) = api {
        let dpi = unsafe { api(hwnd) };
        if dpi != 0 {
            return dpi;
        }
    }
    let mut x = 96;
    let mut y = 96;
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.is_ok() && x != 0 {
        x
    } else {
        96
    }
}

pub(crate) unsafe fn adjust_window_rect_for_dpi(
    frame: &mut RECT,
    style: WINDOW_STYLE,
    menu: bool,
    ex_style: WINDOW_EX_STYLE,
    dpi: u32,
) -> windows::core::Result<()> {
    type Adjust =
        unsafe extern "system" fn(*mut RECT, WINDOW_STYLE, BOOL, WINDOW_EX_STYLE, u32) -> BOOL;
    static API: OnceLock<Option<Adjust>> = OnceLock::new();
    let api = API.get_or_init(|| unsafe {
        let module = GetModuleHandleW(w!("user32.dll")).ok()?;
        GetProcAddress(module, s!("AdjustWindowRectExForDpi"))
            .map(|proc| std::mem::transmute::<unsafe extern "system" fn() -> isize, Adjust>(proc))
    });
    if let Some(adjust) = api {
        unsafe { adjust(frame, style, menu.into(), ex_style, dpi) }.ok()
    } else {
        unsafe { AdjustWindowRectEx(frame, style, menu, ex_style) }
    }
}

pub(crate) unsafe fn open_theme_for_dpi(hwnd: Option<HWND>, name: PCWSTR, dpi: u32) -> HTHEME {
    type Open = unsafe extern "system" fn(HWND, PCWSTR, u32) -> HTHEME;
    static API: OnceLock<Option<Open>> = OnceLock::new();
    let api = API.get_or_init(|| unsafe {
        let module = GetModuleHandleW(w!("uxtheme.dll")).ok()?;
        GetProcAddress(module, s!("OpenThemeDataForDpi"))
            .map(|proc| std::mem::transmute::<unsafe extern "system" fn() -> isize, Open>(proc))
    });
    if let Some(open) = api {
        unsafe { open(hwnd.unwrap_or_default(), name, dpi) }
    } else {
        unsafe { OpenThemeData(hwnd, name) }
    }
}
