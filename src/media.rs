use crate::lyrics::fetch_lyrics_cached;
use crate::state::AppState;
use parking_lot::RwLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub enum MediaCommand {
    TogglePlayPause,
    NextTrack,
    PrevTrack,
}

#[derive(Clone)]
pub struct MediaController {
    tx: Sender<MediaCommand>,
}

impl MediaController {
    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.tx.send(cmd);
    }
}

pub fn spawn_media_worker(state: Arc<RwLock<AppState>>) -> MediaController {
    let (tx, rx) = mpsc::channel::<MediaCommand>();
    thread::spawn(move || {
        #[cfg(windows)]
        win_media_loop(state, rx);
        #[cfg(not(windows))]
        {
            let _ = (state, rx);
        }
    });
    MediaController { tx }
}

#[cfg(windows)]
fn win_media_loop(state: Arc<RwLock<AppState>>, rx: Receiver<MediaCommand>) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_track_key = String::new();
    let mut last_position_ms: u64 = 0;
    let mut last_playing = false;
    let mut currently_visible = false;

    loop {
        // Wake up instantaneously on Play/Pause/Next/Prev commands; back off to 2s when QQ Music is closed (Top 4)
        let wait_dur = if currently_visible {
            Duration::from_millis(600)
        } else {
            Duration::from_millis(2000)
        };
        let pending_cmd = match rx.recv_timeout(wait_dur) {
            Ok(cmd) => Some(cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let qq_only = state.read().config.qq_music_only;

        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }

        let session: Option<GlobalSystemMediaTransportControlsSession> =
            manager.as_ref().and_then(|mgr| pick_session(mgr, qq_only));

        if let Some(sess) = session {
            if let Some(cmd) = pending_cmd {
                match cmd {
                    MediaCommand::TogglePlayPause => {
                        let _ = sess.TryTogglePlayPauseAsync();
                    }
                    MediaCommand::NextTrack => {
                        let _ = sess.TrySkipNextAsync();
                    }
                    MediaCommand::PrevTrack => {
                        let _ = sess.TrySkipPreviousAsync();
                    }
                }
            }

            let app_id = sess
                .SourceAppUserModelId()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();

            let is_playing = sess
                .GetPlaybackInfo()
                .ok()
                .and_then(|info| info.PlaybackStatus().ok())
                .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                .unwrap_or(false);

            let (title, artist) = sess
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.get().ok())
                .map(|props| {
                    let t = props
                        .Title()
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    let a = props
                        .Artist()
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    (t, a)
                })
                .unwrap_or_default();

            let (pos_ms, dur_ms) = sess
                .GetTimelineProperties()
                .ok()
                .map(|tl| {
                    let pos = tl
                        .Position()
                        .map(|d| (d.Duration / 10_000).max(0) as u64)
                        .unwrap_or(0);
                    let end = tl
                        .EndTime()
                        .map(|d| (d.Duration / 10_000).max(0) as u64)
                        .unwrap_or(0);
                    (pos, end)
                })
                .unwrap_or((0, 0));

            if title.trim().is_empty() {
                currently_visible = false;
                let mut st = state.write();
                st.media.visible = false;
            } else {
                currently_visible = true;
                let track_key = format!("{}||{}||{}", title.trim(), artist.trim(), dur_ms / 1000);
                let track_changed = track_key != last_track_key;
                let mut spawned_gen: Option<u64> = None;

                {
                    let mut st = state.write();
                    st.media.visible = true;
                    st.media.app_id = app_id;
                    st.media.title = title.clone();
                    st.media.artist = artist.clone();
                    st.media.duration_ms = dur_ms;

                    if track_changed {
                        st.media.track_generation = st.media.track_generation.wrapping_add(1);
                        let gen = st.media.track_generation;
                        st.media.base_position_ms = pos_ms;
                        st.media.last_sync = Instant::now();
                        st.media.is_playing = is_playing;
                        st.media.lyrics.clear();
                        last_position_ms = pos_ms;
                        last_playing = is_playing;
                        spawned_gen = Some(gen);
                    } else {
                        // Proper pause/resume clock freezing so lyrics never jump after pause (M28)
                        if last_playing && !is_playing {
                            // Transition Playing -> Paused: freeze interpolated position
                            let frozen = st.media.interpolated_position_ms();
                            st.media.base_position_ms = frozen;
                            st.media.last_sync = Instant::now();
                            st.media.is_playing = false;
                        } else if !last_playing && is_playing {
                            // Transition Paused -> Playing: resume from frozen base
                            st.media.last_sync = Instant::now();
                            st.media.is_playing = true;
                        }

                        if pos_ms != last_position_ms {
                            st.media.base_position_ms = pos_ms;
                            st.media.last_sync = Instant::now();
                            last_position_ms = pos_ms;
                        }
                        last_playing = is_playing;
                    }
                }

                if let Some(gen) = spawned_gen {
                    last_track_key = track_key;
                    let st_clone = state.clone();
                    let t_clone = title.clone();
                    let a_clone = artist.clone();
                    thread::spawn(move || {
                        let lines = fetch_lyrics_cached(&t_clone, &a_clone, dur_ms);
                        let mut st = st_clone.write();
                        // Guard by monotonic track_generation so A->B->A never clobbers newer lyrics (M29)
                        if st.media.track_generation == gen {
                            st.media.lyrics = lines;
                        }
                    });
                }
            }
        } else {
            currently_visible = false;
            last_track_key.clear();
            last_playing = false;
            let mut st = state.write();
            if st.media.visible {
                st.media.visible = false;
                st.media.is_playing = false;
                st.media.lyrics.clear();
            }
        }
    }
}

#[cfg(windows)]
fn pick_session(
    mgr: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    qq_only: bool,
) -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus;

    let is_playing = |s: &windows::Media::Control::GlobalSystemMediaTransportControlsSession| {
        s.GetPlaybackInfo()
            .ok()
            .and_then(|i| i.PlaybackStatus().ok())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false)
    };

    let sessions = mgr.GetSessions().ok()?;
    let count = sessions.Size().ok()?;

    let mut qq_playing = None;
    let mut qq_any = None;
    let mut any_playing = None;

    for i in 0..count {
        if let Ok(s) = sessions.GetAt(i) {
            let playing = is_playing(&s);
            let is_qq = s
                .SourceAppUserModelId()
                .map(|id| {
                    let lower = id.to_string_lossy().to_ascii_lowercase();
                    lower.contains("qqmusic") || lower.contains("qq音乐")
                })
                .unwrap_or(false);

            if is_qq {
                if playing && qq_playing.is_none() {
                    qq_playing = Some(s);
                } else if qq_any.is_none() {
                    qq_any = Some(s);
                }
            } else if !qq_only && playing && any_playing.is_none() {
                any_playing = Some(s);
            }
        }
    }

    // Prefer playing QQ Music -> (if !qq_only, any playing session) -> paused QQ Music -> current session (M27)
    if qq_playing.is_some() {
        return qq_playing;
    }
    if !qq_only && any_playing.is_some() {
        return any_playing;
    }
    if qq_any.is_some() {
        return qq_any;
    }
    if qq_only {
        return None;
    }
    mgr.GetCurrentSession().ok()
}
