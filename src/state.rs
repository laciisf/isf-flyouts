use crate::config::AppConfig;
use slint::Timer;
use std::cell::RefCell;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::HWND;

pub(crate) const TICKS_PER_SEC: i64 = 10_000_000;
pub(crate) const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;
pub(crate) const SHARED_HIDE_DURATION: Duration = Duration::from_millis(3200);
pub(crate) const HOVER_LEAVE_DURATION: Duration = Duration::from_millis(1000);

pub(crate) const FADE_IN_MS: f32 = 150.0;
pub(crate) const FADE_OUT_MS: f32 = 260.0;
pub(crate) const SETTINGS_LOGICAL_W: f32 = 420.0;
pub(crate) const SETTINGS_LOGICAL_H: f32 = 584.0;

#[derive(Clone, Copy)]
pub(crate) struct FadeAnim {
    pub(crate) current_alpha: f32,
    pub(crate) start_alpha: f32,
    pub(crate) target_alpha: f32,
    pub(crate) start_time: Instant,
    pub(crate) duration_ms: f32,
    pub(crate) active: bool,
}

impl FadeAnim {
    pub(crate) fn new() -> Self {
        Self {
            current_alpha: 0.0,
            start_alpha: 0.0,
            target_alpha: 0.0,
            start_time: Instant::now(),
            duration_ms: FADE_IN_MS,
            active: false,
        }
    }

    pub(crate) fn start_fade_in(&mut self) {
        if self.target_alpha >= 254.5 && (self.active || self.current_alpha >= 254.5) {
            return;
        }
        self.start_alpha = self.current_alpha;
        self.target_alpha = 255.0;
        self.start_time = Instant::now();
        self.duration_ms = FADE_IN_MS;
        self.active = true;
    }

    pub(crate) fn start_fade_out(&mut self) {
        if self.target_alpha <= 0.5 && (self.active || self.current_alpha <= 0.5) {
            return;
        }
        self.start_alpha = self.current_alpha;
        self.target_alpha = 0.0;
        self.start_time = Instant::now();
        self.duration_ms = FADE_OUT_MS;
        self.active = true;
    }

    pub(crate) fn step(&mut self, now: Instant, scale: f32) -> (u8, i32, bool) {
        if !self.active {
            return (
                self.current_alpha.round().clamp(0.0, 255.0) as u8,
                0,
                false,
            );
        }
        let elapsed_ms = now.duration_since(self.start_time).as_secs_f32() * 1000.0;
        let t = (elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
        let appearing = self.target_alpha > self.start_alpha;
        let eased = if appearing {
            1.0 - (1.0 - t).powi(3)
        } else {
            t * t * t
        };
        self.current_alpha = self.start_alpha + (self.target_alpha - self.start_alpha) * eased;
        let y_offset = if appearing {
            (-12.0 * scale) * (1.0 - self.current_alpha / 255.0)
        } else {
            (-14.0 * scale) * eased
        };
        let finished = t >= 1.0;
        if finished {
            self.current_alpha = self.target_alpha;
            self.active = false;
        }
        (
            self.current_alpha.round().clamp(0.0, 255.0) as u8,
            if finished { 0 } else { y_offset.round() as i32 },
            finished,
        )
    }
}

pub(crate) struct AppState {
    pub(crate) media_hwnd: Option<HWND>,
    pub(crate) volume_hwnd: Option<HWND>,
    pub(crate) settings_hwnd: Option<HWND>,
    pub(crate) scale: f32,
    pub(crate) anchor_x: i32,
    pub(crate) anchor_y: i32,
    pub(crate) has_custom_pos: bool,
    pub(crate) is_dragging: bool,
    pub(crate) drag_start_cursor: (i32, i32),
    pub(crate) drag_start_anchor: (i32, i32),
    pub(crate) is_dragging_volume: bool,
    pub(crate) volume_lock_until: Option<Instant>,
    pub(crate) is_seeking: bool,
    pub(crate) seek_lock_until: Option<Instant>,
    pub(crate) settings_dragging: bool,
    pub(crate) settings_drag_cursor: (i32, i32),
    pub(crate) settings_drag_pos: (i32, i32),
    pub(crate) settings_pos: (i32, i32),
    pub(crate) media_visible: bool,
    pub(crate) volume_visible: bool,
    pub(crate) settings_visible: bool,
    pub(crate) media_deadline: Option<Instant>,
    pub(crate) volume_deadline: Option<Instant>,
    pub(crate) media_anim: FadeAnim,
    pub(crate) volume_anim: FadeAnim,
    pub(crate) settings_anim: FadeAnim,
    pub(crate) is_playing: bool,
    pub(crate) has_valid_track: bool,
    pub(crate) is_pinned: bool,
    pub(crate) was_hovered: bool,
    pub(crate) was_volume_hovered: bool,
    pub(crate) last_track_key: String,
    pub(crate) start_ticks: i64,
    pub(crate) end_ticks: i64,
    pub(crate) pos_ticks: i64,
    pub(crate) updated_utc_ticks: i64,
    pub(crate) progress_timer: Timer,
    pub(crate) anim_timer: Timer,
    pub(crate) config: AppConfig,
}

impl AppState {
    pub(crate) fn new(
        media_hwnd: Option<HWND>,
        volume_hwnd: Option<HWND>,
        scale: f32,
        anchor_x: i32,
        anchor_y: i32,
        has_custom_pos: bool,
        config: AppConfig,
    ) -> Self {
        Self {
            media_hwnd,
            volume_hwnd,
            settings_hwnd: None,
            scale,
            anchor_x,
            anchor_y,
            has_custom_pos,
            is_dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_anchor: (anchor_x, anchor_y),
            is_dragging_volume: false,
            volume_lock_until: None,
            is_seeking: false,
            seek_lock_until: None,
            settings_dragging: false,
            settings_drag_cursor: (0, 0),
            settings_drag_pos: (0, 0),
            settings_pos: (0, 0),
            media_visible: false,
            volume_visible: false,
            settings_visible: false,
            media_deadline: None,
            volume_deadline: None,
            media_anim: FadeAnim::new(),
            volume_anim: FadeAnim::new(),
            settings_anim: FadeAnim::new(),
            is_playing: false,
            has_valid_track: false,
            is_pinned: false,
            was_hovered: false,
            was_volume_hovered: false,
            last_track_key: String::new(),
            start_ticks: 0,
            end_ticks: 0,
            pos_ticks: 0,
            updated_utc_ticks: 0,
            progress_timer: Timer::default(),
            anim_timer: Timer::default(),
            config,
        }
    }
}

thread_local! {
    pub(crate) static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub(crate) fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(f)
    })
}

pub(crate) fn now_utc_ticks() -> i64 {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH_DIFF_TICKS
        + (dur.as_secs() as i64) * TICKS_PER_SEC
        + (dur.subsec_nanos() as i64 / 100)
}

pub(crate) fn format_ticks(ticks: i64) -> String {
    let total_secs = (ticks.max(0)) / TICKS_PER_SEC;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("{}:{:02}", mins, secs)
    }
}

pub(crate) fn compute_progress(state: &AppState) -> (f32, String, String) {
    let duration = (state.end_ticks - state.start_ticks).max(0);
    if duration <= 0 {
        return (0.0, String::from("0:00"), String::from("0:00"));
    }
    let mut current = state.pos_ticks;
    if state.is_playing && state.updated_utc_ticks > 0 {
        let elapsed_since_update = (now_utc_ticks() - state.updated_utc_ticks).max(0);
        current = current.saturating_add(elapsed_since_update);
    }
    let rel = (current - state.start_ticks).clamp(0, duration);
    let ratio = (rel as f64 / duration as f64) as f32;
    (ratio, format_ticks(rel), format_ticks(duration))
}

pub(crate) fn media_phys_size(scale: f32, ui_scale: f32) -> (i32, i32) {
    (
        (384.0 * ui_scale * scale).round().max(1.0) as i32,
        (198.0 * ui_scale * scale).round().max(1.0) as i32,
    )
}

pub(crate) fn volume_phys_size(scale: f32, ui_scale: f32) -> (i32, i32) {
    (
        (384.0 * ui_scale * scale).round().max(1.0) as i32,
        (50.0 * ui_scale * scale).round().max(1.0) as i32,
    )
}

pub(crate) fn settings_phys_size(scale: f32) -> (i32, i32) {
    (
        (SETTINGS_LOGICAL_W * scale).round().max(1.0) as i32,
        (SETTINGS_LOGICAL_H * scale).round().max(1.0) as i32,
    )
}

pub(crate) fn volume_y_for_state(state: &AppState) -> i32 {
    if state.media_visible || state.media_anim.active {
        state.anchor_y + ((198.0 + 8.0) * state.config.ui_scale * state.scale).round() as i32
    } else {
        state.anchor_y
    }
}
