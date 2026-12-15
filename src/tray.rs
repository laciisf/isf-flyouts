use image::imageops::FilterType;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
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
}

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

pub fn create_app_icon_rgba() -> Vec<u8> {
    let img = image::load_from_memory(APP_ICON_PNG).expect("app icon png");
    img.resize_exact(32, 32, FilterType::Lanczos3)
        .into_rgba8()
        .into_raw()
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
    let tray = TrayIconBuilder::new()
        .with_tooltip("ISF-FlyOut")
        .with_icon(create_tray_icon())
        .build()
        .expect("tray build");

    TrayHandle { _tray: tray }
}
