#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod hook;
mod media;
mod tray;
mod win_backdrop;

use audio::{spawn_audio_worker, AudioCommand, AudioState};
use config::AppConfig;
use hook::spawn_volume_key_hook;
use media::{spawn_media_worker, ArtUpdate, MediaCommand, MediaSnapshot};
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer,
    TimerMode,
};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tray::build_tray;
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use win_backdrop::{
    center_and_show_window, clamp_to_nearest_monitor, configure_flyout_window,
    configure_settings_hwnd, cursor_monitor_work_area, enable_dark_mode_menus, get_cursor_pos,
    get_window_pos, hide_flyout, move_and_size, set_window_alpha, show_window_noactivate,
};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};

slint::include_modules!();

const TICKS_PER_SEC: i64 = 10_000_000;
const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;
const SHARED_HIDE_DURATION: Duration = Duration::from_millis(3200);
const HOVER_LEAVE_DURATION: Duration = Duration::from_millis(1000);

const FADE_IN_MS: f32 = 150.0;
const FADE_OUT_MS: f32 = 260.0;

#[derive(Clone, Copy)]
struct FadeAnim {
    current_alpha: f32,
    start_alpha: f32,
    target_alpha: f32,
    start_time: Instant,
    duration_ms: f32,
    active: bool,
}

impl FadeAnim {
    fn new() -> Self {
        Self {
            current_alpha: 0.0,
            start_alpha: 0.0,
            target_alpha: 0.0,
            start_time: Instant::now(),
            duration_ms: FADE_IN_MS,
            active: false,
        }
    }

    fn start_fade_in(&mut self) {
        if self.target_alpha >= 254.5 && (self.active || self.current_alpha >= 254.5) {
            return;
        }
        self.start_alpha = self.current_alpha;
        self.target_alpha = 255.0;
        self.start_time = Instant::now();
        self.duration_ms = FADE_IN_MS;
        self.active = true;
    }

    fn start_fade_out(&mut self) {
        if self.target_alpha <= 0.5 && (self.active || self.current_alpha <= 0.5) {
            return;
        }
        self.start_alpha = self.current_alpha;
        self.target_alpha = 0.0;
        self.start_time = Instant::now();
        self.duration_ms = FADE_OUT_MS;
        self.active = true;
    }

    fn step(&mut self, now: Instant, scale: f32) -> (u8, i32, bool) {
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

struct AppState {
    media_hwnd: Option<HWND>,
    volume_hwnd: Option<HWND>,
    settings_hwnd: Option<HWND>,
    scale: f32,
    anchor_x: i32,
    anchor_y: i32,
    has_custom_pos: bool,
    is_dragging: bool,
    drag_start_cursor: (i32, i32),
    drag_start_anchor: (i32, i32),
    settings_dragging: bool,
    settings_drag_cursor: (i32, i32),
    settings_drag_pos: (i32, i32),
    media_visible: bool,
    volume_visible: bool,
    media_deadline: Option<Instant>,
    volume_deadline: Option<Instant>,
    media_anim: FadeAnim,
    volume_anim: FadeAnim,
    is_playing: bool,
    has_valid_track: bool,
    is_pinned: bool,
    was_hovered: bool,
    was_volume_hovered: bool,
    last_track_key: String,
    start_ticks: i64,
    end_ticks: i64,
    pos_ticks: i64,
    updated_utc_ticks: i64,
    progress_timer: Timer,
    anim_timer: Timer,
    config: AppConfig,
}

thread_local! {
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    APP_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        borrow.as_mut().map(f)
    })
}

fn now_utc_ticks() -> i64 {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH_DIFF_TICKS
        + (dur.as_secs() as i64) * TICKS_PER_SEC
        + (dur.subsec_nanos() as i64 / 100)
}

fn format_ticks(ticks: i64) -> String {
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

fn compute_progress(state: &AppState) -> (f32, String, String) {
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

fn sync_progress_timer(state: &mut AppState, media_weak: slint::Weak<MediaFlyout>) {
    if state.media_visible && state.is_playing {
        if !state.progress_timer.running() {
            state.progress_timer.start(
                TimerMode::Repeated,
                Duration::from_millis(250),
                move || {
                    let Some(ui) = media_weak.upgrade() else {
                        return;
                    };
                    with_state(|st| {
                        if !st.media_visible || !st.is_playing {
                            return;
                        }
                        let (ratio, elapsed, total) = compute_progress(st);
                        ui.set_progress(ratio);
                        ui.set_elapsed_text(elapsed.into());
                        ui.set_total_text(total.into());
                    });
                },
            );
        }
    } else if state.progress_timer.running() {
        state.progress_timer.stop();
    }
}

fn media_phys_size(scale: f32, ui_scale: f32) -> (i32, i32) {
    (
        (384.0 * ui_scale * scale).round().max(1.0) as i32,
        (198.0 * ui_scale * scale).round().max(1.0) as i32,
    )
}

fn volume_phys_size(scale: f32, ui_scale: f32) -> (i32, i32) {
    (
        (384.0 * ui_scale * scale).round().max(1.0) as i32,
        (50.0 * ui_scale * scale).round().max(1.0) as i32,
    )
}

fn ensure_media_hwnd(state: &mut AppState, media_weak: &slint::Weak<MediaFlyout>) -> Option<HWND> {
    if state.media_hwnd.is_some() {
        return state.media_hwnd;
    }
    let ui = media_weak.upgrade()?;
    let (hwnd, scale) = configure_flyout_window(ui.window(), 384.0 * state.config.ui_scale, 198.0 * state.config.ui_scale)?;
    state.media_hwnd = Some(hwnd);
    state.scale = scale;
    if !state.has_custom_pos && !state.config.follow_cursor_monitor {
        state.anchor_x = (16.0 * scale).round() as i32;
        state.anchor_y = (16.0 * scale).round() as i32;
    }
    Some(hwnd)
}

fn ensure_volume_hwnd(state: &mut AppState, volume_weak: &slint::Weak<VolumeFlyout>) -> Option<HWND> {
    if state.volume_hwnd.is_some() {
        return state.volume_hwnd;
    }
    let ui = volume_weak.upgrade()?;
    let (hwnd, scale) = configure_flyout_window(ui.window(), 384.0 * state.config.ui_scale, 50.0 * state.config.ui_scale)?;
    state.volume_hwnd = Some(hwnd);
    state.scale = scale;
    if !state.has_custom_pos && !state.config.follow_cursor_monitor {
        state.anchor_x = (16.0 * scale).round() as i32;
        state.anchor_y = (16.0 * scale).round() as i32;
    }
    Some(hwnd)
}

fn ensure_settings_hwnd(
    state: &mut AppState,
    settings_weak: &slint::Weak<SettingsWindow>,
) -> Option<HWND> {
    if state.settings_hwnd.is_some() {
        return state.settings_hwnd;
    }
    let ui = settings_weak.upgrade()?;
    let (hwnd, _) = configure_settings_hwnd(ui.window())?;
    state.settings_hwnd = Some(hwnd);
    Some(hwnd)
}

fn update_anchor_for_active_monitor(state: &mut AppState) {
    if state.config.follow_cursor_monitor {
        if let Some((left, top, _, _)) = cursor_monitor_work_area() {
            let margin = (16.0 * state.scale).round() as i32;
            state.anchor_x = left + margin;
            state.anchor_y = top + margin;
        }
    } else if state.has_custom_pos {
        let w = (384.0 * state.config.ui_scale * state.scale).round() as i32;
        let h = (256.0 * state.config.ui_scale * state.scale).round() as i32;
        let (cx, cy) = clamp_to_nearest_monitor(state.anchor_x, state.anchor_y, w, h);
        state.anchor_x = cx;
        state.anchor_y = cy;
    }
}

fn volume_y_for_state(state: &AppState) -> i32 {
    if state.media_visible {
        state.anchor_y + ((198.0 + 8.0) * state.config.ui_scale * state.scale).round() as i32
    } else {
        state.anchor_y
    }
}

fn ensure_anim_timer(state: &mut AppState) {
    if !(state.media_anim.active || state.volume_anim.active) {
        if state.anim_timer.running() {
            state.anim_timer.stop();
        }
        return;
    }
    if state.anim_timer.running() {
        return;
    }
    state.anim_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        with_state(|st| {
            let now = Instant::now();
            let scale = st.scale;
            let ui_scale = st.config.ui_scale;
            let dragging = st.is_dragging;
            let (mw, mh) = media_phys_size(scale, ui_scale);
            let (vw, vh) = volume_phys_size(scale, ui_scale);
            if st.media_anim.active {
                let (alpha, y_off, finished) = st.media_anim.step(now, scale);
                if let Some(hwnd) = st.media_hwnd {
                    set_window_alpha(hwnd, alpha);
                    if !dragging {
                        move_and_size(hwnd, st.anchor_x, st.anchor_y + y_off, mw, mh);
                    }
                    if finished && alpha == 0 {
                        hide_flyout(hwnd);
                        move_and_size(hwnd, st.anchor_x, st.anchor_y, mw, mh);
                    }
                }
            }
            if st.volume_anim.active {
                let (alpha, y_off, finished) = st.volume_anim.step(now, scale);
                let base_y = if st.media_visible || st.media_anim.active {
                    st.anchor_y + ((198.0 + 8.0) * ui_scale * scale).round() as i32
                } else {
                    st.anchor_y
                };
                if let Some(hwnd) = st.volume_hwnd {
                    set_window_alpha(hwnd, alpha);
                    if !dragging {
                        move_and_size(hwnd, st.anchor_x, base_y + y_off, vw, vh);
                    }
                    if finished && alpha == 0 {
                        hide_flyout(hwnd);
                        move_and_size(hwnd, st.anchor_x, volume_y_for_state(st), vw, vh);
                    }
                }
            }
            if !st.media_anim.active && !st.volume_anim.active && st.anim_timer.running() {
                st.anim_timer.stop();
            }
        });
    });
}

fn show_media_flyout(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
    volume_weak: &slint::Weak<VolumeFlyout>,
) {
    let Some(media_hwnd) = ensure_media_hwnd(state, media_weak) else {
        return;
    };
    update_anchor_for_active_monitor(state);
    let start_y = state.anchor_y
        + if state.is_dragging {
            0
        } else {
            ((-12.0 * state.scale) * (1.0 - state.media_anim.current_alpha / 255.0)).round() as i32
        };
    let (mw, mh) = media_phys_size(state.scale, state.config.ui_scale);
    move_and_size(media_hwnd, state.anchor_x, start_y, mw, mh);
    if !state.media_visible {
        set_window_alpha(media_hwnd, state.media_anim.current_alpha.round() as u8);
        show_window_noactivate(media_hwnd);
    }
    state.media_visible = true;
    state.media_deadline = if state.is_pinned {
        None
    } else {
        Some(Instant::now() + SHARED_HIDE_DURATION)
    };
    state.media_anim.start_fade_in();
    if state.volume_visible {
        if let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) {
            let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
            move_and_size(volume_hwnd, state.anchor_x, volume_y_for_state(state), vw, vh);
        }
    }
    ensure_anim_timer(state);
    sync_progress_timer(state, media_weak.clone());
}

fn show_volume_flyout(state: &mut AppState, volume_weak: &slint::Weak<VolumeFlyout>) {
    let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) else {
        return;
    };
    update_anchor_for_active_monitor(state);
    let base_y = volume_y_for_state(state);
    let start_y = base_y
        + if state.is_dragging {
            0
        } else {
            ((-12.0 * state.scale) * (1.0 - state.volume_anim.current_alpha / 255.0)).round()
                as i32
        };
    let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
    move_and_size(volume_hwnd, state.anchor_x, start_y, vw, vh);
    if !state.volume_visible {
        set_window_alpha(volume_hwnd, state.volume_anim.current_alpha.round() as u8);
        show_window_noactivate(volume_hwnd);
    }
    state.volume_visible = true;
    state.volume_deadline = Some(Instant::now() + SHARED_HIDE_DURATION);
    state.volume_anim.start_fade_in();
    ensure_anim_timer(state);
}

fn hide_media_flyout(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
    volume_weak: &slint::Weak<VolumeFlyout>,
) {
    state.media_visible = false;
    state.media_deadline = None;
    state.media_anim.start_fade_out();
    if state.volume_visible {
        if let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) {
            let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
            move_and_size(volume_hwnd, state.anchor_x, volume_y_for_state(state), vw, vh);
        }
    }
    ensure_anim_timer(state);
    sync_progress_timer(state, media_weak.clone());
}

fn hide_volume_flyout(state: &mut AppState) {
    state.volume_visible = false;
    state.volume_deadline = None;
    state.volume_anim.start_fade_out();
    ensure_anim_timer(state);
}

fn begin_drag(state: &mut AppState) {
    if let Some(cursor) = get_cursor_pos() {
        state.is_dragging = true;
        state.drag_start_cursor = cursor;
        state.drag_start_anchor = (state.anchor_x, state.anchor_y);
    }
}

fn update_drag(state: &mut AppState) {
    if !state.is_dragging {
        return;
    }
    if let Some((cx, cy)) = get_cursor_pos() {
        let dx = cx - state.drag_start_cursor.0;
        let dy = cy - state.drag_start_cursor.1;
        state.anchor_x = state.drag_start_anchor.0 + dx;
        state.anchor_y = state.drag_start_anchor.1 + dy;
        state.has_custom_pos = true;
        if state.media_visible {
            if let Some(hwnd) = state.media_hwnd {
                let (mw, mh) = media_phys_size(state.scale, state.config.ui_scale);
                move_and_size(hwnd, state.anchor_x, state.anchor_y, mw, mh);
            }
        }
        if state.volume_visible {
            if let Some(hwnd) = state.volume_hwnd {
                let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
                move_and_size(hwnd, state.anchor_x, volume_y_for_state(state), vw, vh);
            }
        }
    }
}

fn end_drag(state: &mut AppState) -> bool {
    let was_dragging = state.is_dragging;
    state.is_dragging = false;
    if was_dragging && state.has_custom_pos {
        state.config.anchor_x = Some(state.anchor_x);
        state.config.anchor_y = Some(state.anchor_y);
        let disabled_follow = state.config.follow_cursor_monitor;
        state.config.follow_cursor_monitor = false;
        state.config.save();
        return disabled_follow;
    }
    false
}

fn begin_settings_drag(state: &mut AppState) {
    if let (Some(cursor), Some(hwnd)) = (get_cursor_pos(), state.settings_hwnd) {
        if let Some(pos) = get_window_pos(hwnd) {
            state.settings_dragging = true;
            state.settings_drag_cursor = cursor;
            state.settings_drag_pos = pos;
        }
    }
}

fn update_settings_drag(state: &mut AppState) {
    if !state.settings_dragging {
        return;
    }
    if let (Some((cx, cy)), Some(hwnd)) = (get_cursor_pos(), state.settings_hwnd) {
        let dx = cx - state.settings_drag_cursor.0;
        let dy = cy - state.settings_drag_cursor.1;
        let sw = (420.0 * state.scale).round().max(1.0) as i32;
        let sh = (500.0 * state.scale).round().max(1.0) as i32;
        move_and_size(
            hwnd,
            state.settings_drag_pos.0 + dx,
            state.settings_drag_pos.1 + dy,
            sw,
            sh,
        );
    }
}

fn end_settings_drag(state: &mut AppState) {
    state.settings_dragging = false;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const core::ffi::c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut core::ffi::c_void;
}

fn main() {
    let _single_instance_mutex = unsafe {
        let raw = CreateMutexW(
            std::ptr::null(),
            0,
            w!("Local\\isf_flyouts_single_instance").as_ptr(),
        );
        if raw.is_null() {
            return;
        }
        let handle = HANDLE(raw);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return;
        }
        handle
    };

    enable_dark_mode_menus();

    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attrs| {
            attrs
                .with_transparent(true)
                .with_decorations(false)
                .with_visible(false)
        })
        .select()
        .expect("slint backend");

    let media_ui = MediaFlyout::new().expect("media ui");
    let volume_ui = VolumeFlyout::new().expect("volume ui");
    let settings_ui = SettingsWindow::new().expect("settings ui");

    media_ui.show().expect("init media window");
    volume_ui.show().expect("init volume window");

    let cfg = AppConfig::load();
    let media_hwnd = configure_flyout_window(
        media_ui.window(),
        384.0 * cfg.ui_scale,
        198.0 * cfg.ui_scale,
    )
    .map(|(h, _)| h);
    let volume_hwnd = configure_flyout_window(
        volume_ui.window(),
        384.0 * cfg.ui_scale,
        50.0 * cfg.ui_scale,
    )
    .map(|(h, _)| h);
    let settings_hwnd = None;
    let scale = media_ui.window().scale_factor();
    let default_pos = (16.0 * scale).round() as i32;
    let has_custom_pos = cfg.anchor_x.is_some() && cfg.anchor_y.is_some();
    let (anchor_x, anchor_y) = match (cfg.anchor_x, cfg.anchor_y) {
        (Some(x), Some(y)) => {
            let w = (384.0 * cfg.ui_scale * scale).round() as i32;
            let h = (256.0 * cfg.ui_scale * scale).round() as i32;
            clamp_to_nearest_monitor(x, y, w, h)
        }
        _ => (default_pos, default_pos),
    };

    media_ui.set_theme_mode(cfg.theme as i32);
    volume_ui.set_theme_mode(cfg.theme as i32);
    media_ui.set_ui_scale(cfg.ui_scale);
    volume_ui.set_ui_scale(cfg.ui_scale);

    settings_ui.set_theme_mode(cfg.theme as i32);
    settings_ui.set_ui_scale(cfg.ui_scale);
    settings_ui.set_show_volume_on_media(cfg.show_volume_on_media);
    settings_ui.set_replace_osd(cfg.replace_osd);
    settings_ui.set_follow_cursor_monitor(cfg.follow_cursor_monitor);
    settings_ui.set_start_with_windows(tray::is_autostart_enabled());

    let media_weak = media_ui.as_weak();
    let volume_weak = volume_ui.as_weak();
    let settings_weak = settings_ui.as_weak();

    let init_replace_osd = cfg.replace_osd;

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(AppState {
            media_hwnd,
            volume_hwnd,
            settings_hwnd,
            scale,
            anchor_x,
            anchor_y,
            has_custom_pos,
            is_dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_anchor: (anchor_x, anchor_y),
            settings_dragging: false,
            settings_drag_cursor: (0, 0),
            settings_drag_pos: (0, 0),
            media_visible: false,
            volume_visible: false,
            media_deadline: None,
            volume_deadline: None,
            media_anim: FadeAnim::new(),
            volume_anim: FadeAnim::new(),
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
            config: cfg,
        });
    });

    let media_weak_init = media_weak.clone();
    let volume_weak_init = volume_weak.clone();
    Timer::single_shot(Duration::ZERO, move || {
        with_state(|st| {
            let _ = ensure_media_hwnd(st, &media_weak_init);
            let _ = ensure_volume_hwnd(st, &volume_weak_init);
        });
    });

    let media_weak_for_audio = media_weak.clone();
    let volume_weak_for_audio = volume_weak.clone();
    let audio_tx = spawn_audio_worker(move |audio_state: AudioState| {
        let m_weak = media_weak_for_audio.clone();
        let v_weak = volume_weak_for_audio.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(v_ui) = v_weak.upgrade() {
                v_ui.set_volume(audio_state.volume);
                v_ui.set_is_muted(audio_state.is_muted);
            }
            if audio_state.user_triggered {
                with_state(|st| {
                    if (st.is_playing && st.has_valid_track) || st.media_visible || st.is_pinned {
                        show_media_flyout(st, &m_weak, &v_weak);
                    }
                    show_volume_flyout(st, &v_weak);
                });
            }
        });
    });

    let media_weak_for_media = media_weak.clone();
    let media_tx = spawn_media_worker(move |snap: MediaSnapshot| {
        let m_weak = media_weak_for_media.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(m_ui) = m_weak.upgrade() else {
                return;
            };
            m_ui.set_track_title(snap.title.clone().into());
            m_ui.set_artist(snap.artist.clone().into());
            m_ui.set_album(snap.album.clone().into());
            m_ui.set_is_playing(snap.is_playing);
            m_ui.set_session_count(snap.session_count as i32);
            m_ui.set_session_index(snap.session_index as i32);

            match snap.art {
                ArtUpdate::Keep => {}
                ArtUpdate::Clear => {
                    m_ui.set_has_album_art(false);
                    m_ui.set_album_art(Image::default());
                    m_ui.set_accent_color(Color::from_rgb_u8(74, 111, 165));
                }
                ArtUpdate::Image {
                    width,
                    height,
                    rgba,
                    accent_rgb,
                } => {
                    let buffer =
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, width, height);
                    m_ui.set_album_art(Image::from_rgba8(buffer));
                    m_ui.set_has_album_art(true);
                    m_ui.set_accent_color(Color::from_rgb_u8(
                        accent_rgb.0,
                        accent_rgb.1,
                        accent_rgb.2,
                    ));
                }
            }

            let _ = (&snap.source_app_id, snap.reason);
            let track_key = format!("{}|{}", snap.title, snap.artist);
            let has_valid_track = snap.has_session
                && !snap.title.is_empty()
                && snap.title != "No Media Playing"
                && snap.title != "Unknown Track";
            with_state(|st| {
                st.is_playing = snap.is_playing;
                st.has_valid_track = has_valid_track;
                st.last_track_key = track_key;
                st.start_ticks = snap.start_ticks;
                st.end_ticks = snap.end_ticks;
                st.pos_ticks = snap.position_ticks;
                st.updated_utc_ticks = snap.last_updated_utc_ticks;

                let (ratio, elapsed, total) = compute_progress(st);
                m_ui.set_progress(ratio);
                m_ui.set_elapsed_text(elapsed.into());
                m_ui.set_total_text(total.into());

                sync_progress_timer(st, m_weak.clone());
            });
        });
    });

    let replace_osd_enabled = Arc::new(AtomicBool::new(init_replace_osd));
    let media_weak_key = media_weak.clone();
    let volume_weak_key = volume_weak.clone();
    spawn_volume_key_hook(replace_osd_enabled.clone(), audio_tx.clone(), move || {
        let m_weak = media_weak_key.clone();
        let v_weak = volume_weak_key.clone();
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|st| {
                if st.has_valid_track || st.media_visible {
                    show_media_flyout(st, &m_weak, &v_weak);
                    if st.config.show_volume_on_media {
                        show_volume_flyout(st, &v_weak);
                    }
                }
            });
        });
    });

    let tray_handle = build_tray();

    let media_tx_play = media_tx.clone();
    media_ui.on_play_pause(move || {
        let _ = media_tx_play.send(MediaCommand::PlayPause);
    });

    let media_tx_next = media_tx.clone();
    media_ui.on_next_track(move || {
        let _ = media_tx_next.send(MediaCommand::Next);
    });

    let media_tx_prev = media_tx.clone();
    media_ui.on_previous_track(move || {
        let _ = media_tx_prev.send(MediaCommand::Previous);
    });

    let media_tx_seek = media_tx.clone();
    let media_weak_seek = media_weak.clone();
    media_ui.on_seek(move |ratio| {
        let clamped = ratio.clamp(0.0, 1.0);
        with_state(|st| {
            let duration = (st.end_ticks - st.start_ticks).max(0);
            if duration > 0 {
                let rel = (duration as f64 * clamped as f64) as i64;
                st.pos_ticks = st.start_ticks + rel;
                st.updated_utc_ticks = now_utc_ticks();
                if let Some(ui) = media_weak_seek.upgrade() {
                    ui.set_progress(clamped);
                    ui.set_elapsed_text(format_ticks(rel).into());
                }
            }
        });
        let _ = media_tx_seek.send(MediaCommand::Seek(clamped as f64));
    });

    let media_weak_pin = media_weak.clone();
    media_ui.on_toggle_pin(move || {
        with_state(|st| {
            st.is_pinned = !st.is_pinned;
            if st.is_pinned {
                st.media_deadline = None;
            } else if st.media_visible {
                st.media_deadline = Some(Instant::now() + SHARED_HIDE_DURATION);
            }
            if let Some(ui) = media_weak_pin.upgrade() {
                ui.set_is_pinned(st.is_pinned);
            }
        });
    });

    let audio_tx_m_scroll = audio_tx.clone();
    media_ui.on_scroll_volume(move |delta| {
        let _ = audio_tx_m_scroll.send(AudioCommand::StepVolume(delta));
    });

    let media_weak_dismiss = media_weak.clone();
    let volume_weak_m_dismiss = volume_weak.clone();
    media_ui.on_dismiss(move || {
        with_state(|st| {
            if !st.is_pinned {
                if st.volume_visible {
                    hide_volume_flyout(st);
                }
                if st.media_visible {
                    hide_media_flyout(st, &media_weak_dismiss, &volume_weak_m_dismiss);
                }
            }
        });
    });

    let media_tx_switch = media_tx.clone();
    media_ui.on_switch_session(move || {
        let _ = media_tx_switch.send(MediaCommand::SwitchSession);
    });

    media_ui.on_drag_start(move || {
        with_state(begin_drag);
    });
    media_ui.on_drag_move(move || {
        with_state(update_drag);
    });
    let settings_weak_m_drag = settings_weak.clone();
    media_ui.on_drag_end(move || {
        if let Some(true) = with_state(end_drag) {
            if let Some(s_ui) = settings_weak_m_drag.upgrade() {
                s_ui.set_follow_cursor_monitor(false);
            }
        }
    });

    let audio_tx_v_set = audio_tx.clone();
    let volume_weak_set = volume_weak.clone();
    volume_ui.on_set_volume(move |vol| {
        let clamped = vol.clamp(0.0, 1.0);
        if let Some(ui) = volume_weak_set.upgrade() {
            ui.set_volume(clamped);
        }
        let _ = audio_tx_v_set.send(AudioCommand::SetVolume(clamped));
    });

    let audio_tx_v_mute = audio_tx.clone();
    volume_ui.on_toggle_mute(move || {
        let _ = audio_tx_v_mute.send(AudioCommand::ToggleMute);
    });

    let audio_tx_v_scroll = audio_tx.clone();
    volume_ui.on_scroll_volume(move |delta| {
        let _ = audio_tx_v_scroll.send(AudioCommand::StepVolume(delta));
    });

    let media_weak_v_dismiss = media_weak.clone();
    let volume_weak_v_dismiss = volume_weak.clone();
    volume_ui.on_dismiss(move || {
        with_state(|st| {
            if st.volume_visible {
                hide_volume_flyout(st);
            }
            if !st.is_pinned && st.media_visible {
                hide_media_flyout(st, &media_weak_v_dismiss, &volume_weak_v_dismiss);
            }
        });
    });

    volume_ui.on_drag_start(move || {
        with_state(begin_drag);
    });
    volume_ui.on_drag_move(move || {
        with_state(update_drag);
    });
    let settings_weak_v_drag = settings_weak.clone();
    volume_ui.on_drag_end(move || {
        if let Some(true) = with_state(end_drag) {
            if let Some(s_ui) = settings_weak_v_drag.upgrade() {
                s_ui.set_follow_cursor_monitor(false);
            }
        }
    });

    settings_ui.window().on_close_requested(move || {
        with_state(|st| {
            if let Some(hwnd) = st.settings_hwnd {
                hide_flyout(hwnd);
            }
        });
        CloseRequestResponse::HideWindow
    });

    let settings_weak_close = settings_weak.clone();
    settings_ui.on_close_settings(move || {
        if let Some(s_ui) = settings_weak_close.upgrade() {
            let _ = s_ui.hide();
        }
        with_state(|st| {
            if let Some(hwnd) = st.settings_hwnd {
                hide_flyout(hwnd);
            }
        });
    });

    settings_ui.on_drag_start(move || {
        with_state(begin_settings_drag);
    });
    settings_ui.on_drag_move(move || {
        with_state(update_settings_drag);
    });
    settings_ui.on_drag_end(move || {
        with_state(end_settings_drag);
    });

    let media_weak_theme = media_weak.clone();
    let volume_weak_theme = volume_weak.clone();
    let settings_weak_theme = settings_weak.clone();
    settings_ui.on_set_theme(move |theme| {
        let t = theme.clamp(0, 2) as u8;
        with_state(|st| {
            st.config.theme = t;
            st.config.save();
        });
        if let Some(ui) = media_weak_theme.upgrade() {
            ui.set_theme_mode(t as i32);
        }
        if let Some(ui) = volume_weak_theme.upgrade() {
            ui.set_theme_mode(t as i32);
        }
        if let Some(ui) = settings_weak_theme.upgrade() {
            ui.set_theme_mode(t as i32);
        }
    });

    let media_weak_scale = media_weak.clone();
    let volume_weak_scale = volume_weak.clone();
    let settings_weak_scale = settings_weak.clone();
    settings_ui.on_set_ui_scale(move |new_scale| {
        let clamped = new_scale.clamp(0.75, 1.35);
        if let Some(ui) = media_weak_scale.upgrade() {
            ui.set_ui_scale(clamped);
        }
        if let Some(ui) = volume_weak_scale.upgrade() {
            ui.set_ui_scale(clamped);
        }
        if let Some(ui) = settings_weak_scale.upgrade() {
            ui.set_ui_scale(clamped);
        }
        with_state(|st| {
            st.config.ui_scale = clamped;
            st.config.save();
            show_media_flyout(st, &media_weak_scale, &volume_weak_scale);
            show_volume_flyout(st, &volume_weak_scale);
        });
    });

    let settings_weak_vol_media = settings_weak.clone();
    settings_ui.on_toggle_show_volume_on_media(move || {
        let mut next = true;
        with_state(|st| {
            next = !st.config.show_volume_on_media;
            st.config.show_volume_on_media = next;
            st.config.save();
        });
        if let Some(ui) = settings_weak_vol_media.upgrade() {
            ui.set_show_volume_on_media(next);
        }
    });

    let replace_osd_settings = replace_osd_enabled.clone();
    let settings_weak_osd = settings_weak.clone();
    settings_ui.on_toggle_replace_osd(move || {
        let next = !replace_osd_settings.load(Ordering::Relaxed);
        replace_osd_settings.store(next, Ordering::Relaxed);
        with_state(|st| {
            st.config.replace_osd = next;
            st.config.save();
        });
        if let Some(ui) = settings_weak_osd.upgrade() {
            ui.set_replace_osd(next);
        }
    });

    let settings_weak_follow = settings_weak.clone();
    settings_ui.on_toggle_follow_monitor(move || {
        let mut next = false;
        with_state(|st| {
            next = !st.config.follow_cursor_monitor;
            st.config.follow_cursor_monitor = next;
            st.config.save();
        });
        if let Some(ui) = settings_weak_follow.upgrade() {
            ui.set_follow_cursor_monitor(next);
        }
    });

    let settings_weak_auto = settings_weak.clone();
    settings_ui.on_toggle_autostart(move || {
        let next = !tray::is_autostart_enabled();
        let _ = tray::set_autostart(next);
        if let Some(ui) = settings_weak_auto.upgrade() {
            ui.set_start_with_windows(tray::is_autostart_enabled());
        }
    });

    let settings_weak_reset = settings_weak.clone();
    settings_ui.on_reset_position(move || {
        with_state(|st| {
            let default_pos = (16.0 * st.scale).round() as i32;
            st.anchor_x = default_pos;
            st.anchor_y = default_pos;
            st.has_custom_pos = false;
            st.config.anchor_x = None;
            st.config.anchor_y = None;
            st.config.follow_cursor_monitor = false;
            st.config.save();
            if st.media_visible {
                if let Some(hwnd) = st.media_hwnd {
                    let (mw, mh) = media_phys_size(st.scale, st.config.ui_scale);
                    move_and_size(hwnd, st.anchor_x, st.anchor_y, mw, mh);
                }
            }
            if st.volume_visible {
                if let Some(hwnd) = st.volume_hwnd {
                    let (vw, vh) = volume_phys_size(st.scale, st.config.ui_scale);
                    move_and_size(hwnd, st.anchor_x, volume_y_for_state(st), vw, vh);
                }
            }
        });
        if let Some(ui) = settings_weak_reset.upgrade() {
            ui.set_follow_cursor_monitor(false);
        }
    });

    settings_ui.on_quit_app(move || {
        let _ = slint::quit_event_loop();
    });

    let hide_timer = Timer::default();
    let media_weak_hide = media_weak.clone();
    let volume_weak_hide = volume_weak.clone();
    hide_timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let media_hovered = media_weak_hide
            .upgrade()
            .map(|u| u.get_hovered())
            .unwrap_or(false);
        let volume_hovered = volume_weak_hide
            .upgrade()
            .map(|u| u.get_hovered())
            .unwrap_or(false);

        with_state(|st| {
            let now = Instant::now();
            if st.is_pinned {
                if volume_hovered || st.is_dragging {
                    st.was_volume_hovered = true;
                    if st.volume_visible {
                        st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                    }
                    return;
                }
                if st.was_volume_hovered {
                    st.was_volume_hovered = false;
                    if st.volume_visible {
                        st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                    }
                }
                if st.volume_visible {
                    if let Some(dl) = st.volume_deadline {
                        if now >= dl {
                            hide_volume_flyout(st);
                        }
                    }
                }
                return;
            }

            let hovered = media_hovered || volume_hovered;
            if hovered || st.is_dragging {
                st.was_hovered = true;
                if st.media_visible {
                    st.media_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
                if st.volume_visible {
                    st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
                return;
            }
            if st.was_hovered {
                st.was_hovered = false;
                if st.media_visible {
                    st.media_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
                if st.volume_visible {
                    st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
            }

            if st.volume_visible {
                if let Some(dl) = st.volume_deadline {
                    if now >= dl {
                        hide_volume_flyout(st);
                    }
                }
            }
            if st.media_visible {
                if let Some(dl) = st.media_deadline {
                    if now >= dl {
                        hide_media_flyout(st, &media_weak_hide, &volume_weak_hide);
                    }
                }
            }
        });
    });

    let tray_timer = Timer::default();
    let media_weak_tray = media_weak.clone();
    let volume_weak_tray = volume_weak.clone();
    let settings_weak_tray = settings_weak.clone();
    let show_hide_id = tray_handle.show_hide_id.clone();
    let settings_id = tray_handle.settings_id.clone();
    let quit_id = tray_handle.quit_id.clone();

    tray_timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        while let Ok(tray_ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = tray_ev
            {
                with_state(|st| {
                    if st.media_visible || st.volume_visible {
                        if st.volume_visible {
                            hide_volume_flyout(st);
                        }
                        if st.media_visible {
                            hide_media_flyout(st, &media_weak_tray, &volume_weak_tray);
                        }
                    } else {
                        show_media_flyout(st, &media_weak_tray, &volume_weak_tray);
                        if st.config.show_volume_on_media {
                            show_volume_flyout(st, &volume_weak_tray);
                        }
                    }
                });
            }
        }

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == show_hide_id {
                with_state(|st| {
                    if st.media_visible || st.volume_visible {
                        if st.volume_visible {
                            hide_volume_flyout(st);
                        }
                        if st.media_visible {
                            hide_media_flyout(st, &media_weak_tray, &volume_weak_tray);
                        }
                    } else {
                        show_media_flyout(st, &media_weak_tray, &volume_weak_tray);
                        show_volume_flyout(st, &volume_weak_tray);
                    }
                });
            } else if event.id == settings_id {
                if let Some(s_ui) = settings_weak_tray.upgrade() {
                    let _ = s_ui.show();
                }
                with_state(|st| {
                    if let Some(hwnd) = ensure_settings_hwnd(st, &settings_weak_tray) {
                        center_and_show_window(hwnd, 420.0, 500.0, st.scale);
                    }
                });
            } else if event.id == quit_id {
                let _ = slint::quit_event_loop();
            }
        }
    });

    slint::run_event_loop_until_quit().expect("event loop");
    drop(tray_handle);
}
