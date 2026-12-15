use crate::state::{SETTINGS_LOGICAL_H, SETTINGS_LOGICAL_W};
use crate::tray::create_app_icon_rgba;
use core::ffi::c_void;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{s, w, PCSTR};
use windows::Win32::Foundation::{
    COLORREF, GetLastError, SetLastError, HWND, LPARAM, LRESULT, POINT, WIN32_ERROR, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateIcon, DefWindowProcW, GetCursorPos, GetWindowLongPtrW, IsWindowVisible,
    SendMessageW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, GWLP_WNDPROC, GWL_EXSTYLE, GWL_STYLE, HWND_TOP, HWND_TOPMOST, ICON_BIG, ICON_SMALL,
    LWA_ALPHA, MA_NOACTIVATE, STYLESTRUCT, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WM_ACTIVATE, WM_MOUSEACTIVATE,
    WM_NCACTIVATE, WM_NCCALCSIZE, WM_SETICON, WM_STYLECHANGING, WS_BORDER, WS_CAPTION,
    WS_CLIPCHILDREN, WS_DLGFRAME, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};

const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
const DWMWCP_ROUND: i32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

pub fn get_hwnd_and_scale(window: &slint::Window) -> Option<(HWND, f32)> {
    let mut result = None;
    window.with_winit_window(|winit_win| {
        let scale = winit_win
            .current_monitor()
            .map(|m| m.scale_factor() as f32)
            .unwrap_or_else(|| winit_win.scale_factor() as f32);
        if let Ok(handle) = winit_win.window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                let hwnd = HWND(win32.hwnd.get() as *mut c_void);
                result = Some((hwnd, scale));
            }
        }
    });
    result
}

static FLYOUT_ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn flyout_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCACTIVATE => return LRESULT(1),
        WM_ACTIVATE if wparam.0 != 0 => return LRESULT(0),
        WM_STYLECHANGING if wparam.0 == GWL_EXSTYLE.0 as usize && lparam.0 != 0 => {
            let st = lparam.0 as *mut STYLESTRUCT;
            (*st).styleNew = ((*st).styleNew
                | WS_EX_NOACTIVATE.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_TOPMOST.0
                | WS_EX_LAYERED.0)
                & !WS_EX_APPWINDOW.0;
        }
        _ => {}
    }
    let orig = FLYOUT_ORIG_WNDPROC.load(Ordering::Acquire);
    if orig != 0 {
        CallWindowProcW(Some(std::mem::transmute(orig)), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

pub fn configure_flyout_window(
    window: &slint::Window,
    logical_w: f32,
    logical_h: f32,
) -> Option<(HWND, f32)> {
    let (hwnd, scale) = get_hwnd_and_scale(window)?;
    let phys_w = (logical_w * scale).round().max(1.0) as i32;
    let phys_h = (logical_h * scale).round().max(1.0) as i32;
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);

        let cur = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        if cur != flyout_wndproc as *const () as isize {
            let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, flyout_wndproc as *const () as isize);
            if FLYOUT_ORIG_WNDPROC.load(Ordering::Acquire) == 0 {
                FLYOUT_ORIG_WNDPROC.store(prev, Ordering::Release);
            }
        }

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let new_base_style = style & !(WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0);
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, new_base_style as isize);

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = (ex_style
            | (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0)
                as isize)
            & !(WS_EX_APPWINDOW.0 as isize);
        SetLastError(WIN32_ERROR(0));
        let prev = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
        if prev == 0 {
            let err = GetLastError();
            if err.0 != 0 {
                #[cfg(debug_assertions)]
                eprintln!("SetWindowLongPtrW failed: {:?}", err);
            }
        }

        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        if let Err(_e) = DwmExtendFrameIntoClientArea(hwnd, &margins) {
            #[cfg(debug_assertions)]
            eprintln!("DwmExtendFrameIntoClientArea failed: {:?}", _e);
        }

        let dark_mode: i32 = 1;
        if let Err(_e) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        ) {
            #[cfg(debug_assertions)]
            eprintln!("DWMWA_USE_IMMERSIVE_DARK_MODE failed: {:?}", _e);
        }

        let corner_pref: i32 = DWMWCP_ROUND;
        if let Err(_e) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        ) {
            #[cfg(debug_assertions)]
            eprintln!("DWMWA_WINDOW_CORNER_PREFERENCE failed: {:?}", _e);
        }

        let border_none: u32 = DWMWA_COLOR_NONE;
        if let Err(_e) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_none as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        ) {
            #[cfg(debug_assertions)]
            eprintln!("DWMWA_BORDER_COLOR failed: {:?}", _e);
        }

        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(proc) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
                let set_wca: SetWindowCompositionAttributeFn = std::mem::transmute(proc);
                let mut policy = AccentPolicy {
                    accent_state: ACCENT_ENABLE_BLURBEHIND,
                    accent_flags: 0,
                    gradient_color: 0,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attrib: WCA_ACCENT_POLICY,
                    pv_data: &mut policy as *mut AccentPolicy as *mut c_void,
                    cb_data: std::mem::size_of::<AccentPolicy>(),
                };
                let _ = set_wca(hwnd, &mut data);
            }
        }

        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            phys_w,
            phys_h,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    Some((hwnd, scale))
}

fn monitor_work_area_for_point(pt: POINT) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let rc = info.rcWork;
            Some((rc.left, rc.top, rc.right, rc.bottom))
        } else {
            None
        }
    }
}

pub fn cursor_monitor_work_area() -> Option<(i32, i32, i32, i32)> {
    let (x, y) = get_cursor_pos()?;
    monitor_work_area_for_point(POINT { x, y })
}

pub fn clamp_to_nearest_monitor(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let Some((left, top, right, bottom)) = monitor_work_area_for_point(POINT { x, y }) else {
        return (x, y);
    };
    let max_x = (right - w).max(left);
    let max_y = (bottom - h).max(top);
    (x.clamp(left, max_x), y.clamp(top, max_y))
}

pub fn set_window_alpha(hwnd: HWND, alpha: u8) {
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
    }
}

pub fn show_window_noactivate(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn move_and_size(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    }
}

pub fn move_window(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn get_cursor_pos() -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn enable_dark_mode_menus() {
    unsafe {
        let uxtheme = GetModuleHandleW(w!("uxtheme.dll")).or_else(|_| LoadLibraryW(w!("uxtheme.dll")));
        if let Ok(hmod) = uxtheme {
            if let Some(proc) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
                let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(proc);
                let _ = set_preferred_app_mode(2);
            }
            if let Some(proc) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
                let flush_menu_themes: unsafe extern "system" fn() = std::mem::transmute(proc);
                flush_menu_themes();
            }
        }
    }
}

const SETTINGS_FORBIDDEN_STYLES: u32 = WS_CAPTION.0
    | WS_THICKFRAME.0
    | WS_MINIMIZEBOX.0
    | WS_MAXIMIZEBOX.0
    | WS_SYSMENU.0
    | WS_BORDER.0
    | WS_DLGFRAME.0;

static SETTINGS_ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_STYLECHANGING if wparam.0 == GWL_STYLE.0 as usize && lparam.0 != 0 => {
            let st = lparam.0 as *mut STYLESTRUCT;
            (*st).styleNew =
                ((*st).styleNew & !SETTINGS_FORBIDDEN_STYLES) | WS_POPUP.0 | WS_CLIPCHILDREN.0;
        }
        WM_NCCALCSIZE if wparam.0 != 0 => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        _ => {}
    }
    let orig = SETTINGS_ORIG_WNDPROC.load(Ordering::Acquire);
    if orig != 0 {
        CallWindowProcW(Some(std::mem::transmute(orig)), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

pub fn configure_settings_hwnd(window: &slint::Window) -> Option<(HWND, f32)> {
    let (hwnd, scale) = get_hwnd_and_scale(window)?;
    let phys_w = (SETTINGS_LOGICAL_W * scale).round().max(1.0) as i32;
    let phys_h = (SETTINGS_LOGICAL_H * scale).round().max(1.0) as i32;
    unsafe {
        if SETTINGS_ORIG_WNDPROC.load(Ordering::Acquire) == 0 {
            let prev = SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                settings_wndproc as *const () as isize,
            );
            SETTINGS_ORIG_WNDPROC.store(prev, Ordering::Release);
        }

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let new_base_style =
            (style & !SETTINGS_FORBIDDEN_STYLES) | WS_POPUP.0 | WS_CLIPCHILDREN.0;
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, new_base_style as isize);

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | (WS_EX_LAYERED.0 as isize));
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let dark_mode: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let corner_pref: i32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let border_none: u32 = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_none as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
            if let Some(proc) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
                let set_wca: SetWindowCompositionAttributeFn = std::mem::transmute(proc);
                let mut policy = AccentPolicy {
                    accent_state: ACCENT_ENABLE_BLURBEHIND,
                    accent_flags: 0,
                    gradient_color: 0,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attrib: WCA_ACCENT_POLICY,
                    pv_data: &mut policy as *mut AccentPolicy as *mut c_void,
                    cb_data: std::mem::size_of::<AccentPolicy>(),
                };
                let _ = set_wca(hwnd, &mut data);
            }
        }

        let mut bgra = create_app_icon_rgba();
        for chunk in bgra.chunks_exact_mut(4) {
            chunk.swap(0, 2);
        }
        let and_mask = vec![0u8; (32 * 32) / 8];
        if let Ok(hicon) = CreateIcon(None, 32, 32, 1, 32, and_mask.as_ptr(), bgra.as_ptr()) {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(hicon.0 as isize));
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(hicon.0 as isize));
        }

        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            phys_w,
            phys_h,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    Some((hwnd, scale))
}

pub fn center_window_pos(logical_w: f32, logical_h: f32, scale: f32) -> (i32, i32) {
    let phys_w = (logical_w * scale).round().max(1.0) as i32;
    let phys_h = (logical_h * scale).round().max(1.0) as i32;
    let (left, top, right, bottom) = cursor_monitor_work_area().unwrap_or((0, 0, 1920, 1080));
    let x = left + ((right - left - phys_w) / 2).max(0);
    let y = top + ((bottom - top - phys_h) / 2).max(0);
    (x, y)
}

pub fn move_settings_window(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

pub fn show_settings_hwnd(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOP, x, y, w, h, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn get_window_pos(hwnd: HWND) -> Option<(i32, i32)> {
    unsafe {
        let mut rc = windows::Win32::Foundation::RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
            Some((rc.left, rc.top))
        } else {
            None
        }
    }
}

pub fn get_window_rect(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let mut rc = windows::Win32::Foundation::RECT::default();
        if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
            Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

pub fn is_window_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn hide_flyout(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}
