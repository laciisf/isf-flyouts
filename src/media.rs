use image::imageops::FilterType;
use std::sync::mpsc::{self, Sender};
use std::thread;
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Media::Control::{
    CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus, MediaPropertiesChangedEventArgs,
    PlaybackInfoChangedEventArgs, SessionsChangedEventArgs, TimelinePropertiesChangedEventArgs,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaRefreshReason {
    Initial,
    SessionChanged,
    MediaProperties,
    PlaybackInfo,
    Timeline,
}

#[derive(Debug, Clone)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    Seek(f64),
    SwitchSession,
    SetPrioritiseSpotify(bool),
    Refresh(MediaRefreshReason),
}

#[derive(Debug, Clone)]
pub enum ArtUpdate {
    Keep,
    Clear,
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        accent_rgb: (u8, u8, u8),
    },
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub has_session: bool,
    pub session_count: usize,
    pub session_index: usize,
    pub source_app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub start_ticks: i64,
    pub end_ticks: i64,
    pub position_ticks: i64,
    pub last_updated_utc_ticks: i64,
    pub art: ArtUpdate,
    pub reason: MediaRefreshReason,
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn extract_accent_rgb(rgba: &[u8]) -> (u8, u8, u8) {
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut total_w = 0.0f32;
    for chunk in rgba.chunks_exact(4).step_by(4) {
        let r = chunk[0] as f32;
        let g = chunk[1] as f32;
        let b = chunk[2] as f32;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 0.0 { (max_c - min_c) / max_c } else { 0.0 };
        let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        let weight = (0.1 + sat * 2.5) * if luma < 0.12 || luma > 0.92 { 0.2 } else { 1.0 };
        sum_r += r * weight;
        sum_g += g * weight;
        sum_b += b * weight;
        total_w += weight;
    }
    if total_w <= 0.0 {
        return (74, 111, 165);
    }
    let avg_r = sum_r / total_w;
    let avg_g = sum_g / total_w;
    let avg_b = sum_b / total_w;
    let mid = (avg_r + avg_g + avg_b) / 3.0;
    let boost = 1.25f32;
    (
        (mid + (avg_r - mid) * boost).clamp(40.0, 245.0) as u8,
        (mid + (avg_g - mid) * boost).clamp(40.0, 245.0) as u8,
        (mid + (avg_b - mid) * boost).clamp(40.0, 245.0) as u8,
    )
}

fn decode_thumbnail(
    thumb_ref: &IRandomAccessStreamReference,
    last_hash: &mut Option<u64>,
) -> ArtUpdate {
    let Ok(op) = thumb_ref.OpenReadAsync() else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    let Ok(stream) = op.get() else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    let Ok(size) = stream.Size() else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    if size == 0 || size > 16 * 1024 * 1024 {
        *last_hash = None;
        return ArtUpdate::Clear;
    }

    let Ok(input_stream) = stream.GetInputStreamAt(0) else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    let Ok(reader) = DataReader::CreateDataReader(&input_stream) else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    let Ok(load_op) = reader.LoadAsync(size as u32) else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };
    if load_op.get().is_err() {
        *last_hash = None;
        return ArtUpdate::Clear;
    }

    let mut buf = vec![0u8; size as usize];
    if reader.ReadBytes(&mut buf).is_err() {
        *last_hash = None;
        return ArtUpdate::Clear;
    }

    let hash = fnv1a_hash(&buf);
    if *last_hash == Some(hash) {
        return ArtUpdate::Keep;
    }

    let Ok(img) = image::load_from_memory(&buf) else {
        *last_hash = None;
        return ArtUpdate::Clear;
    };

    let resized = img.resize_to_fill(160, 160, FilterType::Triangle);
    let rgba = resized.into_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    let accent_rgb = extract_accent_rgb(&raw);
    *last_hash = Some(hash);
    ArtUpdate::Image {
        width,
        height,
        rgba: raw,
        accent_rgb,
    }
}

struct SessionSub {
    session: GlobalSystemMediaTransportControlsSession,
    media_token: EventRegistrationToken,
    playback_token: EventRegistrationToken,
    timeline_token: EventRegistrationToken,
}

impl SessionSub {
    fn new(session: GlobalSystemMediaTransportControlsSession, tx: Sender<MediaCommand>) -> Self {
        let tx_m = tx.clone();
        let media_token = session
            .MediaPropertiesChanged(&TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                MediaPropertiesChangedEventArgs,
            >::new(move |_, _| {
                let _ = tx_m.send(MediaCommand::Refresh(MediaRefreshReason::MediaProperties));
                Ok(())
            }))
            .unwrap_or_default();

        let tx_p = tx.clone();
        let playback_token = session
            .PlaybackInfoChanged(&TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                PlaybackInfoChangedEventArgs,
            >::new(move |_, _| {
                let _ = tx_p.send(MediaCommand::Refresh(MediaRefreshReason::PlaybackInfo));
                Ok(())
            }))
            .unwrap_or_default();

        let timeline_token = session
            .TimelinePropertiesChanged(&TypedEventHandler::<
                GlobalSystemMediaTransportControlsSession,
                TimelinePropertiesChangedEventArgs,
            >::new(move |_, _| {
                let _ = tx.send(MediaCommand::Refresh(MediaRefreshReason::Timeline));
                Ok(())
            }))
            .unwrap_or_default();

        Self {
            session,
            media_token,
            playback_token,
            timeline_token,
        }
    }
}

impl Drop for SessionSub {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.media_token);
        let _ = self.session.RemovePlaybackInfoChanged(self.playback_token);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.timeline_token);
    }
}

fn sessions_list(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Vec<GlobalSystemMediaTransportControlsSession> {
    let Ok(vec_view) = manager.GetSessions() else {
        return Vec::new();
    };
    let count = vec_view.Size().unwrap_or(0);
    let mut list = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(s) = vec_view.GetAt(i) {
            list.push(s);
        }
    }
    list
}

fn find_session_info(
    sessions: &[GlobalSystemMediaTransportControlsSession],
    current: Option<&GlobalSystemMediaTransportControlsSession>,
) -> (usize, usize) {
    let count = sessions.len();
    if count == 0 {
        return (0, 0);
    }
    if let Some(cur) = current {
        if let Some(pos) = sessions.iter().position(|s| s == cur) {
            return (count, pos + 1);
        }
    }
    (count, 1)
}

fn read_snapshot(
    session: Option<&GlobalSystemMediaTransportControlsSession>,
    session_count: usize,
    session_index: usize,
    last_art_hash: &mut Option<u64>,
    reason: MediaRefreshReason,
) -> MediaSnapshot {
    let Some(session) = session else {
        *last_art_hash = None;
        return MediaSnapshot {
            has_session: false,
            session_count: 0,
            session_index: 0,
            source_app_id: String::new(),
            title: String::from("No Media Playing"),
            artist: String::new(),
            album: String::new(),
            is_playing: false,
            start_ticks: 0,
            end_ticks: 0,
            position_ticks: 0,
            last_updated_utc_ticks: 0,
            art: ArtUpdate::Clear,
            reason,
        };
    };

    let source_app_id = session
        .SourceAppUserModelId()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let (title, artist, album, art) = match session.TryGetMediaPropertiesAsync() {
        Ok(op) => match op.get() {
            Ok(props) => {
                let t = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
                let a = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
                let al = props
                    .AlbumTitle()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let art = match props.Thumbnail() {
                    Ok(thumb_ref) => decode_thumbnail(&thumb_ref, last_art_hash),
                    Err(_) => {
                        *last_art_hash = None;
                        ArtUpdate::Clear
                    }
                };
                (
                    if t.is_empty() {
                        String::from("Unknown Track")
                    } else {
                        t
                    },
                    a,
                    al,
                    art,
                )
            }
            Err(_) => (
                String::from("Unknown Track"),
                String::new(),
                String::new(),
                ArtUpdate::Keep,
            ),
        },
        Err(_) => (
            String::from("Unknown Track"),
            String::new(),
            String::new(),
            ArtUpdate::Keep,
        ),
    };

    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(|status| status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let (start_ticks, end_ticks, position_ticks, last_updated_utc_ticks) =
        match session.GetTimelineProperties() {
            Ok(tl) => {
                let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
                let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
                let pos = tl.Position().map(|t| t.Duration).unwrap_or(0);
                let updated = tl.LastUpdatedTime().map(|dt| dt.UniversalTime).unwrap_or(0);
                (start, end, pos, updated)
            }
            Err(_) => (0, 0, 0, 0),
        };

    MediaSnapshot {
        has_session: true,
        session_count,
        session_index,
        source_app_id,
        title,
        artist,
        album,
        is_playing,
        start_ticks,
        end_ticks,
        position_ticks,
        last_updated_utc_ticks,
        art,
        reason,
    }
}

fn is_spotify_session(s: &GlobalSystemMediaTransportControlsSession) -> bool {
    s.SourceAppUserModelId()
        .map(|id| id.to_string_lossy().to_lowercase().contains("spotify"))
        .unwrap_or(false)
}

pub fn spawn_media_worker<F>(initial_prioritise_spotify: bool, on_snapshot: F) -> Sender<MediaCommand>
where
    F: Fn(MediaSnapshot) + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::channel::<MediaCommand>();
    let tx_clone = tx.clone();

    thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }

        let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
            Ok(op) => match op.get() {
                Ok(m) => m,
                Err(_) => return,
            },
            Err(_) => return,
        };

        let tx_mgr = tx_clone.clone();
        let _mgr_token = manager.CurrentSessionChanged(&TypedEventHandler::<
            GlobalSystemMediaTransportControlsSessionManager,
            CurrentSessionChangedEventArgs,
        >::new(move |_, _| {
            let _ = tx_mgr.send(MediaCommand::Refresh(MediaRefreshReason::SessionChanged));
            Ok(())
        }));

        let tx_sessions = tx_clone.clone();
        let _sessions_token = manager.SessionsChanged(&TypedEventHandler::<
            GlobalSystemMediaTransportControlsSessionManager,
            SessionsChangedEventArgs,
        >::new(move |_, _| {
            let _ = tx_sessions.send(MediaCommand::Refresh(MediaRefreshReason::SessionChanged));
            Ok(())
        }));

        let mut prioritise_spotify = initial_prioritise_spotify;
        let mut last_art_hash: Option<u64> = None;
        let mut current_sub: Option<SessionSub> = None;

        let refresh_and_emit = |manager: &GlobalSystemMediaTransportControlsSessionManager,
                                current_sub: &mut Option<SessionSub>,
                                last_art_hash: &mut Option<u64>,
                                prioritise_spotify: bool,
                                reason: MediaRefreshReason| {
            let sessions = sessions_list(manager);
            let spotify = if prioritise_spotify {
                sessions.iter().find(|s| is_spotify_session(s)).cloned()
            } else {
                None
            };
            let (scount, sidx) = if let Some(sp) = spotify {
                let same = current_sub.as_ref().is_some_and(|sub| sub.session == sp);
                if !same {
                    *current_sub = Some(SessionSub::new(sp, tx_clone.clone()));
                    *last_art_hash = None;
                }
                (1, 1)
            } else {
                let still_alive = current_sub
                    .as_ref()
                    .map(|sub| sessions.iter().any(|s| s == &sub.session))
                    .unwrap_or(false);
                if !still_alive {
                    let fallback = manager.GetCurrentSession().ok();
                    *current_sub = fallback.map(|s| SessionSub::new(s, tx_clone.clone()));
                    *last_art_hash = None;
                }
                find_session_info(&sessions, current_sub.as_ref().map(|s| &s.session))
            };
            let snap = read_snapshot(
                current_sub.as_ref().map(|s| &s.session),
                scount,
                sidx,
                last_art_hash,
                reason,
            );
            on_snapshot(snap);
        };

        refresh_and_emit(
            &manager,
            &mut current_sub,
            &mut last_art_hash,
            prioritise_spotify,
            MediaRefreshReason::Initial,
        );

        while let Ok(cmd) = rx.recv() {
            match cmd {
                MediaCommand::SwitchSession => {
                    let sessions = sessions_list(&manager);
                    if prioritise_spotify && sessions.iter().any(is_spotify_session) {
                        continue;
                    }
                    if sessions.len() > 1 {
                        let cur_idx = current_sub
                            .as_ref()
                            .and_then(|sub| sessions.iter().position(|s| s == &sub.session))
                            .unwrap_or(0);
                        let next_idx = (cur_idx + 1) % sessions.len();
                        current_sub =
                            Some(SessionSub::new(sessions[next_idx].clone(), tx_clone.clone()));
                        last_art_hash = None;
                        let snap = read_snapshot(
                            current_sub.as_ref().map(|s| &s.session),
                            sessions.len(),
                            next_idx + 1,
                            &mut last_art_hash,
                            MediaRefreshReason::MediaProperties,
                        );
                        on_snapshot(snap);
                    }
                }
                MediaCommand::SetPrioritiseSpotify(flag) => {
                    prioritise_spotify = flag;
                    last_art_hash = None;
                    refresh_and_emit(
                        &manager,
                        &mut current_sub,
                        &mut last_art_hash,
                        prioritise_spotify,
                        MediaRefreshReason::SessionChanged,
                    );
                }
                MediaCommand::Refresh(reason) => {
                    refresh_and_emit(
                        &manager,
                        &mut current_sub,
                        &mut last_art_hash,
                        prioritise_spotify,
                        reason,
                    );
                }
                MediaCommand::PlayPause => {
                    if let Some(ref sub) = current_sub {
                        if let Ok(op) = sub.session.TryTogglePlayPauseAsync() {
                            let _ = op.get();
                        }
                    }
                }
                MediaCommand::Next => {
                    if let Some(ref sub) = current_sub {
                        if let Ok(op) = sub.session.TrySkipNextAsync() {
                            let _ = op.get();
                        }
                    }
                }
                MediaCommand::Previous => {
                    if let Some(ref sub) = current_sub {
                        if let Ok(op) = sub.session.TrySkipPreviousAsync() {
                            let _ = op.get();
                        }
                    }
                }
                MediaCommand::Seek(ratio) => {
                    if let Some(ref sub) = current_sub {
                        if let Ok(tl) = sub.session.GetTimelineProperties() {
                            let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
                            let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
                            if end > start {
                                let target =
                                    start + ((end - start) as f64 * ratio.clamp(0.0, 1.0)) as i64;
                                if let Ok(op) = sub.session.TryChangePlaybackPositionAsync(target) {
                                    let _ = op.get();
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    tx
}
