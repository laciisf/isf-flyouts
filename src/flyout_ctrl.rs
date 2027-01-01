use crate::state::{
    compute_progress, media_phys_size, settings_phys_size, volume_phys_size, volume_y_for_state,
    with_state, AppState, SETTINGS_LOGICAL_H, SETTINGS_LOGICAL_W, SHARED_HIDE_DURATION,
};
use crate::win_backdrop::{
    center_window_pos, clamp_to_nearest_monitor, configure_flyout_window, configure_settings_hwnd,
    cursor_monitor_work_area, get_cursor_pos, get_window_pos, get_window_rect, hide_flyout,
    move_and_size, move_settings_window, move_window, set_window_alpha, show_settings_hwnd,
    show_window_noactivate,
};
use crate::{MediaFlyout, SettingsWindow, VolumeFlyout};
use slint::{ComponentHandle, TimerMode};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

pub(crate) fn sync_progress_timer(state: &mut AppState, media_weak: slint::Weak<MediaFlyout>) {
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
                        if !st.media_visible
                            || !st.is_playing
                            || st.is_seeking
                            || st.seek_lock_until.is_some_and(|t| Instant::now() < t)
                        {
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

pub(crate) fn ensure_media_hwnd(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
) -> Option<HWND> {
    if state.media_hwnd.is_some() {
        return state.media_hwnd;
    }
    let ui = media_weak.upgrade()?;
    let _ = ui.show();
    let (hwnd, scale) = configure_flyout_window(
        ui.window(),
        384.0 * state.config.ui_scale,
        198.0 * state.config.ui_scale,
    )?;
    state.media_hwnd = Some(hwnd);
    state.scale = scale;
    if !state.has_custom_pos && !state.config.follow_cursor_monitor {
        state.anchor_x = (16.0 * scale).round() as i32;
        state.anchor_y = (16.0 * scale).round() as i32;
    }
    Some(hwnd)
}

pub(crate) fn ensure_volume_hwnd(
    state: &mut AppState,
    volume_weak: &slint::Weak<VolumeFlyout>,
) -> Option<HWND> {
    if state.volume_hwnd.is_some() {
        return state.volume_hwnd;
    }
    let ui = volume_weak.upgrade()?;
    let _ = ui.show();
    let (hwnd, scale) = configure_flyout_window(
        ui.window(),
        384.0 * state.config.ui_scale,
        50.0 * state.config.ui_scale,
    )?;
    state.volume_hwnd = Some(hwnd);
    state.scale = scale;
    if !state.has_custom_pos && !state.config.follow_cursor_monitor {
        state.anchor_x = (16.0 * scale).round() as i32;
        state.anchor_y = (16.0 * scale).round() as i32;
    }
    Some(hwnd)
}

pub(crate) fn ensure_settings_hwnd(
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

pub(crate) fn update_anchor_for_active_monitor(state: &mut AppState) {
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

pub(crate) fn ensure_anim_timer(state: &mut AppState) {
    if !(state.media_anim.active || state.volume_anim.active || state.settings_anim.active) {
        if state.anim_timer.running() {
            state.anim_timer.stop();
        }
        return;
    }
    if state.anim_timer.running() {
        return;
    }
    state
        .anim_timer
        .start(TimerMode::Repeated, Duration::from_millis(16), move || {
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
                            if st.volume_visible && !st.volume_anim.active && !dragging {
                                if let Some(vhwnd) = st.volume_hwnd {
                                    move_and_size(
                                        vhwnd,
                                        st.anchor_x,
                                        volume_y_for_state(st),
                                        vw,
                                        vh,
                                    );
                                }
                            }
                        }
                    }
                }
                if st.volume_anim.active {
                    let (alpha, y_off, finished) = st.volume_anim.step(now, scale);
                    let base_y = volume_y_for_state(st);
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
                if st.settings_anim.active {
                    let (alpha, y_off, finished) = st.settings_anim.step(now, scale);
                    let (sw, sh) = settings_phys_size(scale);
                    if let Some(hwnd) = st.settings_hwnd {
                        set_window_alpha(hwnd, alpha);
                        if !st.settings_dragging {
                            move_settings_window(
                                hwnd,
                                st.settings_pos.0,
                                st.settings_pos.1 + y_off,
                                sw,
                                sh,
                            );
                        }
                        if finished && alpha == 0 {
                            hide_flyout(hwnd);
                            move_settings_window(hwnd, st.settings_pos.0, st.settings_pos.1, sw, sh);
                        }
                    }
                }
                if !st.media_anim.active
                    && !st.volume_anim.active
                    && !st.settings_anim.active
                    && st.anim_timer.running()
                {
                    st.anim_timer.stop();
                }
            });
        });
}

pub(crate) fn show_media_flyout(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
    volume_weak: &slint::Weak<VolumeFlyout>,
) {
    let Some(media_hwnd) = ensure_media_hwnd(state, media_weak) else {
        return;
    };
    update_anchor_for_active_monitor(state);
    let (mw, mh) = media_phys_size(state.scale, state.config.ui_scale);
    let already_settled = state.media_visible && !state.media_anim.active;
    if already_settled {
        if get_window_rect(media_hwnd) != Some((state.anchor_x, state.anchor_y, mw, mh)) {
            move_and_size(media_hwnd, state.anchor_x, state.anchor_y, mw, mh);
        }
    } else {
        let start_y = state.anchor_y
            + if state.is_dragging {
                0
            } else {
                ((-12.0 * state.scale) * (1.0 - state.media_anim.current_alpha / 255.0)).round()
                    as i32
            };
        move_and_size(media_hwnd, state.anchor_x, start_y, mw, mh);
        if !state.media_visible {
            set_window_alpha(media_hwnd, state.media_anim.current_alpha.round() as u8);
            show_window_noactivate(media_hwnd);
        }
        state.media_anim.start_fade_in();
    }
    state.media_visible = true;
    state.media_deadline = if state.is_pinned {
        None
    } else {
        Some(Instant::now() + SHARED_HIDE_DURATION)
    };
    if state.volume_visible {
        if let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) {
            let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
            let vy = volume_y_for_state(state);
            if get_window_rect(volume_hwnd) != Some((state.anchor_x, vy, vw, vh)) {
                move_and_size(volume_hwnd, state.anchor_x, vy, vw, vh);
            }
        }
    }
    ensure_anim_timer(state);
    sync_progress_timer(state, media_weak.clone());
}

pub(crate) fn show_volume_flyout(state: &mut AppState, volume_weak: &slint::Weak<VolumeFlyout>) {
    let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) else {
        return;
    };
    update_anchor_for_active_monitor(state);
    let base_y = volume_y_for_state(state);
    let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
    let already_settled = state.volume_visible && !state.volume_anim.active;
    if already_settled {
        if get_window_rect(volume_hwnd) != Some((state.anchor_x, base_y, vw, vh)) {
            move_and_size(volume_hwnd, state.anchor_x, base_y, vw, vh);
        }
    } else {
        let start_y = base_y
            + if state.is_dragging {
                0
            } else {
                ((-12.0 * state.scale) * (1.0 - state.volume_anim.current_alpha / 255.0)).round()
                    as i32
            };
        move_and_size(volume_hwnd, state.anchor_x, start_y, vw, vh);
        if !state.volume_visible {
            set_window_alpha(volume_hwnd, state.volume_anim.current_alpha.round() as u8);
            show_window_noactivate(volume_hwnd);
        }
        state.volume_anim.start_fade_in();
    }
    state.volume_visible = true;
    state.volume_deadline = Some(Instant::now() + SHARED_HIDE_DURATION);
    ensure_anim_timer(state);
}

pub(crate) fn show_flyouts_for_media_event(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
    volume_weak: &slint::Weak<VolumeFlyout>,
) {
    if state.has_valid_track || state.media_visible {
        show_media_flyout(state, media_weak, volume_weak);
        if state.config.show_volume_on_media {
            show_volume_flyout(state, volume_weak);
        }
    }
}

pub(crate) fn hide_media_flyout(
    state: &mut AppState,
    media_weak: &slint::Weak<MediaFlyout>,
    volume_weak: &slint::Weak<VolumeFlyout>,
) {
    state.media_visible = false;
    state.media_deadline = None;
    state.media_anim.start_fade_out();
    if !state.media_anim.active && state.volume_visible {
        if let Some(volume_hwnd) = ensure_volume_hwnd(state, volume_weak) {
            let (vw, vh) = volume_phys_size(state.scale, state.config.ui_scale);
            move_and_size(volume_hwnd, state.anchor_x, volume_y_for_state(state), vw, vh);
        }
    }
    ensure_anim_timer(state);
    sync_progress_timer(state, media_weak.clone());
}

pub(crate) fn hide_volume_flyout(state: &mut AppState) {
    state.volume_visible = false;
    state.volume_deadline = None;
    state.volume_anim.start_fade_out();
    ensure_anim_timer(state);
}

pub(crate) fn show_settings_window(
    state: &mut AppState,
    settings_weak: &slint::Weak<SettingsWindow>,
) {
    if state.settings_hwnd.is_none() {
        if let Some(s_ui) = settings_weak.upgrade() {
            let _ = s_ui.show();
        }
        let _ = ensure_settings_hwnd(state, settings_weak);
    }
    let Some(hwnd) = state.settings_hwnd else {
        return;
    };
    let (sw, sh) = settings_phys_size(state.scale);
    if !state.settings_visible && !state.settings_anim.active {
        state.settings_pos = center_window_pos(SETTINGS_LOGICAL_W, SETTINGS_LOGICAL_H, state.scale);
    }
    let (x, y) = state.settings_pos;
    let y_off = if state.settings_dragging {
        0
    } else {
        ((-12.0 * state.scale) * (1.0 - state.settings_anim.current_alpha / 255.0)).round() as i32
    };
    set_window_alpha(hwnd, state.settings_anim.current_alpha.round() as u8);
    show_settings_hwnd(hwnd, x, y + y_off, sw, sh);
    state.settings_visible = true;
    state.settings_anim.start_fade_in();
    ensure_anim_timer(state);
}

pub(crate) fn hide_settings_window(state: &mut AppState) {
    if !state.settings_visible && !state.settings_anim.active {
        return;
    }
    state.settings_visible = false;
    state.settings_anim.start_fade_out();
    ensure_anim_timer(state);
}

pub(crate) fn begin_drag(state: &mut AppState) {
    if let Some(cursor) = get_cursor_pos() {
        state.is_dragging = true;
        state.drag_start_cursor = cursor;
        state.drag_start_anchor = (state.anchor_x, state.anchor_y);
    }
}

pub(crate) fn update_drag(state: &mut AppState) {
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

pub(crate) fn end_drag(state: &mut AppState) -> bool {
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

pub(crate) fn begin_settings_drag(state: &mut AppState) {
    if let (Some(cursor), Some(hwnd)) = (get_cursor_pos(), state.settings_hwnd) {
        if let Some(pos) = get_window_pos(hwnd) {
            state.settings_dragging = true;
            state.settings_drag_cursor = cursor;
            state.settings_drag_pos = pos;
        }
    }
}

pub(crate) fn update_settings_drag(state: &mut AppState) {
    if !state.settings_dragging {
        return;
    }
    if let (Some((cx, cy)), Some(hwnd)) = (get_cursor_pos(), state.settings_hwnd) {
        let dx = cx - state.settings_drag_cursor.0;
        let dy = cy - state.settings_drag_cursor.1;
        let x = state.settings_drag_pos.0 + dx;
        let y = state.settings_drag_pos.1 + dy;
        state.settings_pos = (x, y);
        move_window(hwnd, x, y);
    }
}

pub(crate) fn end_settings_drag(state: &mut AppState) {
    state.settings_dragging = false;
}
