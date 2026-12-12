use crate::audio::AudioCommand;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use std::thread;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
    VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

struct HookState {
    enabled: Arc<AtomicBool>,
    audio_tx: Sender<AudioCommand>,
    on_media_key: Box<dyn Fn() + Send + Sync>,
}

static HOOK_STATE: OnceLock<HookState> = OnceLock::new();

unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        if let Some(state) = HOOK_STATE.get() {
            let msg = wparam.0 as u32;
            let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if is_down || is_up {
                let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
                let vk = VIRTUAL_KEY(kb.vkCode as u16);
                if is_down
                    && matches!(
                        vk,
                        VK_MEDIA_PLAY_PAUSE
                            | VK_MEDIA_NEXT_TRACK
                            | VK_MEDIA_PREV_TRACK
                            | VK_MEDIA_STOP
                    )
                {
                    (state.on_media_key)();
                } else if state.enabled.load(Ordering::Relaxed)
                    && matches!(vk, VK_VOLUME_UP | VK_VOLUME_DOWN | VK_VOLUME_MUTE)
                {
                    if is_down {
                        match vk {
                            VK_VOLUME_UP => {
                                let _ = state.audio_tx.send(AudioCommand::StepVolume(0.02));
                            }
                            VK_VOLUME_DOWN => {
                                let _ = state.audio_tx.send(AudioCommand::StepVolume(-0.02));
                            }
                            VK_VOLUME_MUTE => {
                                let _ = state.audio_tx.send(AudioCommand::ToggleMute);
                            }
                            _ => {}
                        }
                    }
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub fn spawn_volume_key_hook<F>(
    enabled: Arc<AtomicBool>,
    audio_tx: Sender<AudioCommand>,
    on_media_key: F,
) where
    F: Fn() + Send + Sync + 'static,
{
    let _ = HOOK_STATE.set(HookState {
        enabled,
        audio_tx,
        on_media_key: Box::new(on_media_key),
    });

    thread::spawn(|| unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0) else {
            return;
        };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
}
