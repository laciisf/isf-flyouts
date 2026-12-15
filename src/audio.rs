use std::sync::mpsc::{self, Sender};
use std::thread;
use windows::core::implement;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

#[derive(Debug, Clone, Copy)]
pub enum AudioCommand {
    SetVolume(f32),
    StepVolume(f32),
    ToggleMute,
}

#[derive(Debug, Clone, Copy)]
pub struct AudioState {
    pub volume: f32,
    pub is_muted: bool,
    pub user_triggered: bool,
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    on_change: Box<dyn Fn(AudioState) + Send + Sync>,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if !pnotify.is_null() {
            let data = unsafe { &*pnotify };
            (self.on_change)(AudioState {
                volume: data.fMasterVolume.clamp(0.0, 1.0),
                is_muted: data.bMuted.as_bool(),
                user_triggered: true,
            });
        }
        Ok(())
    }
}

fn bind_endpoint(
    callback: &IAudioEndpointVolumeCallback,
) -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        endpoint.RegisterControlChangeNotify(callback)?;
        Ok(endpoint)
    }
}

pub fn spawn_audio_worker<F>(on_update: F) -> Sender<AudioCommand>
where
    F: Fn(AudioState) + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::channel::<AudioCommand>();
    let on_update = std::sync::Arc::new(on_update);

    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }

        let cb_updater = on_update.clone();
        let callback: IAudioEndpointVolumeCallback = VolumeCallback {
            on_change: Box::new(move |state| {
                cb_updater(state);
            }),
        }
        .into();

        let mut endpoint = bind_endpoint(&callback).ok();

        if let Some(ref ep) = endpoint {
            unsafe {
                let vol = ep.GetMasterVolumeLevelScalar().unwrap_or(0.5);
                let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                on_update(AudioState {
                    volume: vol.clamp(0.0, 1.0),
                    is_muted: muted,
                    user_triggered: false,
                });
            }
        }

        let mut pending: Option<AudioCommand> = None;
        loop {
            let mut cmd = match pending.take() {
                Some(c) => c,
                None => match rx.recv() {
                    Ok(c) => c,
                    Err(_) => break,
                },
            };

            if matches!(cmd, AudioCommand::SetVolume(_)) {
                while let Ok(next) = rx.try_recv() {
                    if matches!(next, AudioCommand::SetVolume(_)) {
                        cmd = next;
                    } else {
                        pending = Some(next);
                        break;
                    }
                }
            }

            if endpoint.is_none() {
                endpoint = bind_endpoint(&callback).ok();
            }

            let Some(ref ep) = endpoint else {
                continue;
            };

            let res: windows::core::Result<()> = (|| unsafe {
                match cmd {
                    AudioCommand::SetVolume(v) => {
                        ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null())
                    }
                    AudioCommand::StepVolume(delta) => {
                        let cur = ep.GetMasterVolumeLevelScalar()?;
                        let next = (cur + delta).clamp(0.0, 1.0);
                        if delta > 0.0 && ep.GetMute()?.as_bool() {
                            let _ = ep.SetMute(false, std::ptr::null());
                        }
                        ep.SetMasterVolumeLevelScalar(next, std::ptr::null())
                    }
                    AudioCommand::ToggleMute => {
                        let muted = ep.GetMute()?.as_bool();
                        ep.SetMute(!muted, std::ptr::null())
                    }
                }
            })();

            if res.is_err() {
                unsafe {
                    let _ = ep.UnregisterControlChangeNotify(&callback);
                }
                endpoint = bind_endpoint(&callback).ok();
            }
        }
    });

    tx
}
