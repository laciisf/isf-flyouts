use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use tray_icon::menu::{Menu, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows::core::w;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: windows::core::PCWSTR = w!("ISFFlyouts");

pub struct TrayHandle {
    pub _tray: TrayIcon,
    pub show_hide_id: MenuId,
    pub settings_id: MenuId,
    pub quit_id: MenuId,
}

pub fn create_app_icon_rgba() -> Vec<u8> {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let center = 15.5f32;

    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - center).abs();
            let dy = (y as f32 - center).abs();
            let r = 7.0f32;
            let qx = (dx - (13.0 - r)).max(0.0);
            let qy = (dy - (13.0 - r)).max(0.0);
            let dist = (qx * qx + qy * qy).sqrt() - r;

            let idx = (y * size + x) * 4;
            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                let border = dist > -1.0;
                if border {
                    rgba[idx] = 130;
                    rgba[idx + 1] = 175;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = ((alpha as f32) * 0.55) as u8;
                } else {
                    rgba[idx] = 22;
                    rgba[idx + 1] = 26;
                    rgba[idx + 2] = 38;
                    rgba[idx + 3] = alpha;
                }

                let in_bar1 = (8..=10).contains(&x) && (15..=22).contains(&y);
                let in_bar2 = (14..=17).contains(&x) && (9..=22).contains(&y);
                let in_bar3 = (21..=23).contains(&x) && (12..=22).contains(&y);
                if in_bar1 || in_bar2 || in_bar3 {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    rgba
}

fn create_tray_icon() -> Icon {
    Icon::from_rgba(create_app_icon_rgba(), 32, 32).expect("tray icon")
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let exists = RegQueryValueExW(hkey, VALUE_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart(enable: bool) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_WRITE, &mut hkey).is_err() {
            return false;
        }

        let ok = if enable {
            let Ok(exe) = std::env::current_exe() else {
                let _ = RegCloseKey(hkey);
                return false;
            };
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = OsStr::new(&quoted)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let bytes =
                std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, VALUE_NAME, 0, REG_SZ, Some(bytes)).is_ok()
        } else {
            RegDeleteValueW(hkey, VALUE_NAME).is_ok()
        };

        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn build_tray() -> TrayHandle {
    let menu = Menu::new();
    let show_hide_item = MenuItem::new("Show / Hide Flyout", true, None);
    let settings_item = MenuItem::new("Settings", true, None);
    let quit_item = MenuItem::new("Quit", true, None);

    let show_hide_id = show_hide_item.id().clone();
    let settings_id = settings_item.id().clone();
    let quit_id = quit_item.id().clone();

    let sep = PredefinedMenuItem::separator();

    let _ = menu.append(&show_hide_item);
    let _ = menu.append(&settings_item);
    let _ = menu.append(&sep);
    let _ = menu.append(&quit_item);

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("isf-flyouts")
        .with_icon(create_tray_icon())
        .build()
        .expect("tray build");

    TrayHandle {
        _tray: tray,
        show_hide_id,
        settings_id,
        quit_id,
    }
}
