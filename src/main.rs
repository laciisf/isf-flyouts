#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod flyout_ctrl;
mod hook;
mod media;
mod state;
mod tray;
mod ui_callbacks;
mod win_backdrop;

use audio::{spawn_audio_worker, AudioState};
use config::AppConfig;
use flyout_ctrl::{
    hide_media_flyout, hide_volume_flyout, show_flyouts_for_media_event, show_media_flyout,
    show_settings_window, show_volume_flyout, sync_progress_timer,
};
use hook::{is_hook_blocked_by_foreground, spawn_volume_key_hook};
use media::{spawn_media_worker, ArtUpdate, MediaRefreshReason, MediaSnapshot};
use slint::{Color, ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode};
use state::{
    compute_progress, with_state, AppState, APP_STATE, HOVER_LEAVE_DURATION, SHARED_HIDE_DURATION,
};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray::build_tray;
use tray_icon::{MouseButtonState, TrayIconEvent};
use ui_callbacks::bind_ui_callbacks;
use win_backdrop::{
    clamp_to_nearest_monitor, enable_dark_mode_menus, hide_flyout, is_window_visible,
    set_window_alpha,
};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};

slint::include_modules!();

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const core::ffi::c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut core::ffi::c_void;
}

fn acquire_single_instance() -> Option<HANDLE> {
    unsafe {
        let raw = CreateMutexW(
            std::ptr::null(),
            0,
            w!("Local\\isf_flyouts_single_instance").as_ptr(),
        );
        if raw.is_null() {
            return None;
        }
        let handle = HANDLE(raw);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

fn main() {
    let Some(_single_instance_mutex) = acquire_single_instance() else { return };
    enable_dark_mode_menus();

    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|a| {
            a.with_transparent(true).with_decorations(false).with_visible(false)
        })
        .select()
        .expect("slint backend");

    let cfg = AppConfig::load();
    let media_ui = MediaFlyout::new().expect("media ui");
    let volume_ui = VolumeFlyout::new().expect("volume ui");
    let settings_ui = SettingsWindow::new().expect("settings ui");

    media_ui.set_theme_mode(cfg.theme as i32);
    volume_ui.set_theme_mode(cfg.theme as i32);
    media_ui.set_ui_scale(cfg.ui_scale);
    volume_ui.set_ui_scale(cfg.ui_scale);

    settings_ui.set_theme_mode(cfg.theme as i32);
    settings_ui.set_ui_scale(cfg.ui_scale);
    settings_ui.set_show_volume_on_media(cfg.show_volume_on_media);
    settings_ui.set_prioritise_spotify(cfg.prioritise_spotify);
    settings_ui.set_replace_osd(cfg.replace_osd);
    settings_ui.set_follow_cursor_monitor(cfg.follow_cursor_monitor);
    settings_ui.set_start_with_windows(tray::is_autostart_enabled());

    let scale = media_ui.window().scale_factor();
    let default_pos = (16.0 * scale).round() as i32;
    let has_custom_pos = cfg.anchor_x.is_some() && cfg.anchor_y.is_some();
    let (anchor_x, anchor_y) = match (cfg.anchor_x, cfg.anchor_y) {
        (Some(x), Some(y)) => clamp_to_nearest_monitor(
            x,
            y,
            (384.0 * cfg.ui_scale * scale).round() as i32,
            (256.0 * cfg.ui_scale * scale).round() as i32,
        ),
        _ => (default_pos, default_pos),
    };

    let media_weak = media_ui.as_weak();
    let volume_weak = volume_ui.as_weak();
    let settings_weak = settings_ui.as_weak();
    let init_replace_osd = cfg.replace_osd;
    let init_prioritise_spotify = cfg.prioritise_spotify;

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(AppState::new(
            None, None, scale, anchor_x, anchor_y, has_custom_pos, cfg,
        ));
    });

    let (m_audio, v_audio) = (media_weak.clone(), volume_weak.clone());
    let audio_tx = spawn_audio_worker(move |audio_state: AudioState| {
        let (m_weak, v_weak) = (m_audio.clone(), v_audio.clone());
        let _ = slint::invoke_from_event_loop(move || {
            let volume_locked = with_state(|st| {
                st.is_dragging_volume
                    || st.volume_lock_until.is_some_and(|t| Instant::now() < t)
            })
            .unwrap_or(false);
            if let Some(v_ui) = v_weak.upgrade() {
                if !volume_locked {
                    v_ui.set_volume(audio_state.volume);
                }
                v_ui.set_is_muted(audio_state.is_muted);
            }
            if audio_state.user_triggered {
                with_state(|st| {
                    if volume_locked {
                        if st.volume_visible {
                            st.volume_deadline = Some(Instant::now() + SHARED_HIDE_DURATION);
                        }
                        return;
                    }
                    if (st.is_playing && st.has_valid_track) || st.media_visible || st.is_pinned {
                        show_media_flyout(st, &m_weak, &v_weak);
                    }
                    show_volume_flyout(st, &v_weak);
                });
            }
        });
    });

    let (m_media, v_media, s_media) =
        (media_weak.clone(), volume_weak.clone(), settings_weak.clone());
    let media_tx = spawn_media_worker(init_prioritise_spotify, move |snap: MediaSnapshot| {
        let (m_weak, v_weak, s_weak) = (m_media.clone(), v_media.clone(), s_media.clone());
        let _ = slint::invoke_from_event_loop(move || {
            let Some(m_ui) = m_weak.upgrade() else { return };
            m_ui.set_track_title(snap.title.clone().into());
            m_ui.set_artist(snap.artist.clone().into());
            m_ui.set_album(snap.album.clone().into());
            m_ui.set_is_playing(snap.is_playing);
            m_ui.set_session_count(snap.session_count as i32);
            m_ui.set_session_index(snap.session_index as i32);

            match snap.art {
                ArtUpdate::Keep => {}
                ArtUpdate::Clear => {
                    let accent = Color::from_rgb_u8(74, 111, 165);
                    m_ui.set_has_album_art(false);
                    m_ui.set_album_art(Image::default());
                    m_ui.set_accent_color(accent);
                    if let Some(s_ui) = s_weak.upgrade() {
                        s_ui.set_accent_color(accent);
                    }
                }
                ArtUpdate::Image {
                    width,
                    height,
                    rgba,
                    accent_rgb,
                } => {
                    let buffer =
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, width, height);
                    let accent = Color::from_rgb_u8(accent_rgb.0, accent_rgb.1, accent_rgb.2);
                    m_ui.set_album_art(Image::from_rgba8(buffer));
                    m_ui.set_has_album_art(true);
                    m_ui.set_accent_color(accent);
                    if let Some(s_ui) = s_weak.upgrade() {
                        s_ui.set_accent_color(accent);
                    }
                }
            }

            let _ = &snap.source_app_id;
            let track_key = format!("{}|{}", snap.title, snap.artist);
            let has_valid_track = snap.has_session
                && !snap.title.is_empty()
                && snap.title != "No Media Playing"
                && snap.title != "Unknown Track";
            with_state(|st| {
                let media_changed = snap.reason != MediaRefreshReason::Initial
                    && has_valid_track
                    && (st.is_playing != snap.is_playing || st.last_track_key != track_key);
                st.is_playing = snap.is_playing;
                st.has_valid_track = has_valid_track;
                st.last_track_key = track_key;
                st.start_ticks = snap.start_ticks;
                st.end_ticks = snap.end_ticks;
                st.pos_ticks = snap.position_ticks;
                st.updated_utc_ticks = snap.last_updated_utc_ticks;

                let (ratio, elapsed, total) = compute_progress(st);
                let seek_locked =
                    st.is_seeking || st.seek_lock_until.is_some_and(|t| Instant::now() < t);
                if !seek_locked {
                    m_ui.set_progress(ratio);
                    m_ui.set_elapsed_text(elapsed.into());
                }
                m_ui.set_total_text(total.into());
                sync_progress_timer(st, m_weak.clone());

                // Media keys never reach the hook here, so react to the resulting change instead.
                if media_changed && is_hook_blocked_by_foreground() {
                    show_flyouts_for_media_event(st, &m_weak, &v_weak);
                }
            });
        });
    });

    let replace_osd_enabled = Arc::new(AtomicBool::new(init_replace_osd));
    let (m_key, v_key) = (media_weak.clone(), volume_weak.clone());
    spawn_volume_key_hook(replace_osd_enabled.clone(), audio_tx.clone(), move || {
        let (m_weak, v_weak) = (m_key.clone(), v_key.clone());
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|st| {
                show_flyouts_for_media_event(st, &m_weak, &v_weak);
            });
        });
    });

    let tray_handle = build_tray();
    bind_ui_callbacks(&media_ui, &volume_ui, &settings_ui, &audio_tx, &media_tx, &replace_osd_enabled);

    let hide_timer = Timer::default();
    let (m_hide, v_hide) = (media_weak.clone(), volume_weak.clone());
    hide_timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let m_hov = m_hide.upgrade().map(|u| u.get_hovered()).unwrap_or(false);
        let v_hov = v_hide.upgrade().map(|u| u.get_hovered()).unwrap_or(false);
        with_state(|st| {
            if st.settings_visible {
                return;
            }
            if !st.media_visible && !st.media_anim.active {
                if let Some(hwnd) = st.media_hwnd.filter(|&h| is_window_visible(h)) {
                    set_window_alpha(hwnd, 0);
                    hide_flyout(hwnd);
                }
            }
            if !st.volume_visible && !st.volume_anim.active {
                if let Some(hwnd) = st.volume_hwnd.filter(|&h| is_window_visible(h)) {
                    set_window_alpha(hwnd, 0);
                    hide_flyout(hwnd);
                }
            }
            let now = Instant::now();
            if st.is_pinned {
                if v_hov || st.is_dragging || st.was_volume_hovered {
                    st.was_volume_hovered = v_hov || st.is_dragging;
                    if st.volume_visible {
                        st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                    }
                    if st.was_volume_hovered {
                        return;
                    }
                }
                if st.volume_visible && st.volume_deadline.is_some_and(|dl| now >= dl) {
                    hide_volume_flyout(st);
                }
                return;
            }
            let hovered = m_hov || v_hov || st.is_dragging;
            if hovered || st.was_hovered {
                st.was_hovered = hovered;
                if st.media_visible {
                    st.media_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
                if st.volume_visible {
                    st.volume_deadline = Some(now + HOVER_LEAVE_DURATION);
                }
                if hovered {
                    return;
                }
            }
            if st.volume_visible && st.volume_deadline.is_some_and(|dl| now >= dl) {
                hide_volume_flyout(st);
            }
            if st.media_visible && st.media_deadline.is_some_and(|dl| now >= dl) {
                hide_media_flyout(st, &m_hide, &v_hide);
            }
        });
    });

    let tray_timer = Timer::default();
    let (m_tray, v_tray, s_tray) = (media_weak, volume_weak, settings_weak);
    tray_timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        while let Ok(tray_ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button_state: MouseButtonState::Up,
                ..
            } = tray_ev
            {
                with_state(|st| {
                    show_media_flyout(st, &m_tray, &v_tray);
                    show_volume_flyout(st, &v_tray);
                    st.media_deadline = None;
                    st.volume_deadline = None;
                    show_settings_window(st, &s_tray);
                });
            }
        }
    });

    slint::run_event_loop_until_quit().expect("event loop");
    drop(tray_handle);
}
