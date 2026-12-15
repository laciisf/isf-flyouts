use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub anchor_x: Option<i32>,
    pub anchor_y: Option<i32>,
    pub theme: u8,
    pub follow_cursor_monitor: bool,
    pub replace_osd: bool,
    pub ui_scale: f32,
    pub show_volume_on_media: bool,
    pub prioritise_spotify: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            anchor_x: None,
            anchor_y: None,
            theme: 0,
            follow_cursor_monitor: false,
            replace_osd: true,
            ui_scale: 1.0,
            show_volume_on_media: true,
            prioritise_spotify: false,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("isf-flyouts").join("config.ini"))
}

impl AppConfig {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        let Some(path) = config_path() else {
            return cfg;
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return cfg;
        };

        for line in contents.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((key, val)) = trimmed.split_once('=') else {
                continue;
            };
            let k = key.trim();
            let v = val.trim();
            match k {
                "anchor_x" => cfg.anchor_x = v.parse::<i32>().ok(),
                "anchor_y" => cfg.anchor_y = v.parse::<i32>().ok(),
                "theme" => {
                    if let Ok(t) = v.parse::<u8>() {
                        cfg.theme = t.min(5);
                    }
                }
                "follow_cursor_monitor" => {
                    if let Ok(b) = v.parse::<bool>() {
                        cfg.follow_cursor_monitor = b;
                    }
                }
                "replace_osd" => {
                    if let Ok(b) = v.parse::<bool>() {
                        cfg.replace_osd = b;
                    }
                }
                "ui_scale" => {
                    if let Ok(s) = v.parse::<f32>() {
                        cfg.ui_scale = s.clamp(0.50, 1.35);
                    }
                }
                "show_volume_on_media" => {
                    if let Ok(b) = v.parse::<bool>() {
                        cfg.show_volume_on_media = b;
                    }
                }
                "prioritise_spotify" => {
                    if let Ok(b) = v.parse::<bool>() {
                        cfg.prioritise_spotify = b;
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        let mut out = String::new();
        if let Some(x) = self.anchor_x {
            out.push_str(&format!("anchor_x={}\n", x));
        }
        if let Some(y) = self.anchor_y {
            out.push_str(&format!("anchor_y={}\n", y));
        }
        out.push_str(&format!("theme={}\n", self.theme.min(5)));
        out.push_str(&format!(
            "follow_cursor_monitor={}\n",
            self.follow_cursor_monitor
        ));
        out.push_str(&format!("replace_osd={}\n", self.replace_osd));
        out.push_str(&format!("ui_scale={:.2}\n", self.ui_scale.clamp(0.50, 1.35)));
        out.push_str(&format!(
            "show_volume_on_media={}\n",
            self.show_volume_on_media
        ));
        out.push_str(&format!(
            "prioritise_spotify={}\n",
            self.prioritise_spotify
        ));
        let _ = fs::write(path, out);
    }
}
