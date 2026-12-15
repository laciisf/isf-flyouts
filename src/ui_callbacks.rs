use crate::audio::AudioCommand;
use crate::flyout_ctrl::{
    begin_drag, begin_settings_drag, end_drag, end_settings_drag, hide_media_flyout,
    hide_settings_window, hide_volume_flyout, show_media_flyout, show_volume_flyout, update_drag,
    update_settings_drag,
};
use crate::media::MediaCommand;
use crate::state::{
    format_ticks, media_phys_size, now_utc_ticks, volume_phys_size, volume_y_for_state, with_state,
    AppState, SHARED_HIDE_DURATION,
};
use crate::tray;
use crate::win_backdrop::move_and_size;
use crate::{MediaFlyout, SettingsWindow, VolumeFlyout};
use slint::{CloseRequestResponse, ComponentHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) fn bind_ui_callbacks(
    media_ui: &MediaFlyout,
    volume_ui: &VolumeFlyout,
    settings_ui: &SettingsWindow,
    audio_tx: &Sender<AudioCommand>,
    media_tx: &Sender<MediaCommand>,
    replace_osd_enabled: &Arc<AtomicBool>,
) {
    let media_weak = media_ui.as_weak();
    let volume_weak = volume_ui.as_weak();
    let settings_weak = settings_ui.as_weak();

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

    let media_weak_preview = media_weak.clone();
    media_ui.on_seek_preview(move |ratio| {
        let clamped = ratio.clamp(0.0, 1.0);
        with_state(|st| {
            st.is_seeking = true;
            let duration = (st.end_ticks - st.start_ticks).max(0);
            if let Some(ui) = media_weak_preview.upgrade() {
                ui.set_progress(clamped);
                if duration > 0 {
                    let rel = (duration as f64 * clamped as f64) as i64;
                    ui.set_elapsed_text(format_ticks(rel).into());
                }
            }
        });
    });

    let media_tx_seek = media_tx.clone();
    let media_weak_seek = media_weak.clone();
    media_ui.on_seek_commit(move |ratio| {
        let clamped = ratio.clamp(0.0, 1.0);
        with_state(|st| {
            st.is_seeking = false;
            st.seek_lock_until = Some(Instant::now() + Duration::from_millis(450));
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
            if !st.is_pinned && !st.settings_visible {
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

    volume_ui.on_volume_drag_start(move || {
        with_state(|st| {
            st.is_dragging_volume = true;
        });
    });

    let audio_tx_v_end = audio_tx.clone();
    let volume_weak_end = volume_weak.clone();
    volume_ui.on_volume_drag_end(move |vol| {
        let clamped = vol.clamp(0.0, 1.0);
        if let Some(ui) = volume_weak_end.upgrade() {
            ui.set_volume(clamped);
        }
        with_state(|st| {
            st.is_dragging_volume = false;
            st.volume_lock_until = Some(Instant::now() + Duration::from_millis(200));
        });
        let _ = audio_tx_v_end.send(AudioCommand::SetVolume(clamped));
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
            if st.settings_visible {
                return;
            }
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
        with_state(close_settings_and_resume_flyouts);
        CloseRequestResponse::KeepWindowShown
    });

    settings_ui.on_close_settings(move || {
        with_state(close_settings_and_resume_flyouts);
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
        let t = theme.clamp(0, 5) as u8;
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
        let clamped = new_scale.clamp(0.50, 1.35);
        let changed = with_state(|st| {
            if (clamped - st.config.ui_scale).abs() < 0.001 {
                return false;
            }
            st.config.ui_scale = clamped;
            st.config.save();
            true
        })
        .unwrap_or(false);
        if !changed {
            return;
        }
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

    let media_tx_spotify = media_tx.clone();
    let settings_weak_spotify = settings_weak.clone();
    settings_ui.on_toggle_prioritise_spotify(move || {
        let mut next = false;
        with_state(|st| {
            next = !st.config.prioritise_spotify;
            st.config.prioritise_spotify = next;
            st.config.save();
        });
        if let Some(ui) = settings_weak_spotify.upgrade() {
            ui.set_prioritise_spotify(next);
        }
        let _ = media_tx_spotify.send(MediaCommand::SetPrioritiseSpotify(next));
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
}

fn close_settings_and_resume_flyouts(st: &mut AppState) {
    hide_settings_window(st);
    let dl = Some(Instant::now() + SHARED_HIDE_DURATION);
    if st.volume_visible {
        st.volume_deadline = dl;
    }
    if !st.is_pinned && st.media_visible {
        st.media_deadline = dl;
    }
}
