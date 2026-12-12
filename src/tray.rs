use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem};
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
    pub theme_dynamic_item: CheckMenuItem,
    pub theme_frosted_item: CheckMenuItem,
    pub theme_midnight_item: CheckMenuItem,
    pub follow_monitor_item: CheckMenuItem,
    pub reset_pos_id: MenuId,
    pub replace_osd_item: CheckMenuItem,
    pub autostart_item: CheckMenuItem,
    pub quit_id: MenuId,
}

impl TrayHandle {
    pub fn set_theme_checks(&self, theme: u8) {
        self.theme_dynamic_item.set_checked(theme == 0);
        self.theme_frosted_item.set_checked(theme == 1);
        self.theme_midnight_item.set_checked(theme == 2);
    }
}

fn create_tray_icon() -> Icon {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let center = 15.5f32;

    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - center).abs();
            let dy = (y as f32 - center).abs();
            let r = 6.0f32;
            let qx = (dx - (12.0 - r)).max(0.0);
            let qy = (dy - (12.0 - r)).max(0.0);
            let dist = (qx * qx + qy * qy).sqrt() - r;

            let idx = (y * size + x) * 4;
            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                rgba[idx] = 36;
                rgba[idx + 1] = 40;
                rgba[idx + 2] = 52;
                rgba[idx + 3] = alpha;

                let in_bar1 = (8..=11).contains(&x) && (16..=22).contains(&y);
                let in_bar2 = (14..=17).contains(&x) && (10..=22).contains(&y);
                let in_bar3 = (20..=23).contains(&x) && (13..=22).contains(&y);
                if in_bar1 || in_bar2 || in_bar3 {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    Icon::from_rgba(rgba, size as u32, size as u32).expect("tray icon")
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

pub fn build_tray(
    replace_osd_enabled: bool,
    theme: u8,
    follow_cursor_monitor: bool,
) -> TrayHandle {
    let menu = Menu::new();
    let show_hide_item = MenuItem::new("Show / Hide Flyout", true, None);
    let theme_dynamic_item = CheckMenuItem::new("Theme: Dynamic Glass", true, theme == 0, None);
    let theme_frosted_item = CheckMenuItem::new("Theme: Pure Frosted", true, theme == 1, None);
    let theme_midnight_item = CheckMenuItem::new("Theme: Midnight", true, theme == 2, None);
    let follow_monitor_item =
        CheckMenuItem::new("Follow Active Monitor", true, follow_cursor_monitor, None);
    let reset_pos_item = MenuItem::new("Reset Position", true, None);
    let replace_osd_item =
        CheckMenuItem::new("Replace Windows Volume OSD", true, replace_osd_enabled, None);
    let autostart_item =
        CheckMenuItem::new("Start with Windows", true, is_autostart_enabled(), None);
    let quit_item = MenuItem::new("Quit", true, None);

    let show_hide_id = show_hide_item.id().clone();
    let reset_pos_id = reset_pos_item.id().clone();
    let quit_id = quit_item.id().clone();

    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    let sep3 = PredefinedMenuItem::separator();
    let sep4 = PredefinedMenuItem::separator();

    let _ = menu.append(&show_hide_item);
    let _ = menu.append(&sep1);
    let _ = menu.append(&theme_dynamic_item);
    let _ = menu.append(&theme_frosted_item);
    let _ = menu.append(&theme_midnight_item);
    let _ = menu.append(&sep2);
    let _ = menu.append(&follow_monitor_item);
    let _ = menu.append(&reset_pos_item);
    let _ = menu.append(&sep3);
    let _ = menu.append(&replace_osd_item);
    let _ = menu.append(&autostart_item);
    let _ = menu.append(&sep4);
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
        theme_dynamic_item,
        theme_frosted_item,
        theme_midnight_item,
        follow_monitor_item,
        reset_pos_id,
        replace_osd_item,
        autostart_item,
        quit_id,
    }
}
