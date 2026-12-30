use crate::config::{AppConfig, SpeedSource};
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct SystemMetrics {
    pub cpu_pct: f32,
    pub mem_pct: u32,
    pub net_up_bps: u64,
    pub net_down_bps: u64,
    pub net_connected: bool,
    pub has_battery: bool,
    pub battery_pct: u8,
    pub battery_charging: bool,
    pub active_app: String,
}

#[derive(Debug, Clone)]
pub struct AudioState {
    pub volume: f32, // 0.0..=1.0
    pub muted: bool,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            volume: 0.5,
            muted: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClashNode {
    pub name: String,
    pub delay_ms: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct ClashState {
    pub connected: bool,
    pub endpoint_desc: String,
    pub mode: String, // "rule", "global", "direct"
    pub mixed_port: u16,
    pub system_proxy_enabled: bool,
    pub tun_enabled: bool,
    pub proxy_guard_enabled: bool,
    pub active_group: String,
    pub available_groups: Vec<String>,
    pub current_node: String,
    pub nodes: Vec<ClashNode>,
    pub proxy_up_bps: u64,
    pub proxy_down_bps: u64,
    pub last_traffic_update: Option<Instant>,
    pub testing_delay: bool,
    pub status_hint: String,
}

impl ClashState {
    /// True when Clash is connected AND routing traffic (either System Proxy ON or TUN ON, and not Direct mode).
    pub fn is_proxy_active(&self) -> bool {
        self.connected && (self.system_proxy_enabled || self.tun_enabled) && self.mode != "direct"
    }
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct MediaState {
    pub visible: bool,
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    pub base_position_ms: u64,
    pub duration_ms: u64,
    pub last_sync: Instant,
    pub lyrics: Vec<LyricLine>,
    pub track_generation: u64,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            visible: false,
            app_id: String::new(),
            title: String::new(),
            artist: String::new(),
            is_playing: false,
            base_position_ms: 0,
            duration_ms: 0,
            last_sync: Instant::now(),
            lyrics: Vec::new(),
            track_generation: 0,
        }
    }
}

impl MediaState {
    pub fn interpolated_position_ms(&self) -> u64 {
        let elapsed = if self.is_playing {
            self.last_sync.elapsed().as_millis() as u64
        } else {
            0
        };
        let raw = self.base_position_ms.saturating_add(elapsed);
        if self.duration_ms > 0 {
            raw.min(self.duration_ms)
        } else {
            raw
        }
    }

    pub fn current_lyric(&self, offset_ms: i64) -> (String, f32) {
        if !self.visible {
            return (String::new(), 0.0);
        }
        let raw_pos = self.interpolated_position_ms();
        let pos_ms = if offset_ms >= 0 {
            raw_pos.saturating_add(offset_ms as u64)
        } else {
            raw_pos.saturating_sub((-offset_ms) as u64)
        };

        if self.lyrics.is_empty() {
            let fallback = if self.artist.is_empty() {
                self.title.clone()
            } else {
                format!("{} - {}", self.title, self.artist)
            };
            return (fallback, 0.0);
        }

        let next_idx = self.lyrics.partition_point(|l| l.time_ms <= pos_ms);
        let idx = next_idx.checked_sub(1);

        match idx {
            Some(i) => {
                let cur = &self.lyrics[i];
                let next_time = if i + 1 < self.lyrics.len() {
                    self.lyrics[i + 1].time_ms
                } else if self.duration_ms > cur.time_ms {
                    self.duration_ms
                } else {
                    cur.time_ms + 4500
                };
                let span = next_time.saturating_sub(cur.time_ms).max(800) as f32;
                let progress =
                    ((pos_ms.saturating_sub(cur.time_ms)) as f32 / span).clamp(0.0, 1.0);
                let text = if cur.text.trim().is_empty() {
                    format!("♪ {}", self.title)
                } else {
                    cur.text.clone()
                };
                (text, progress)
            }
            None => {
                let fallback = if self.artist.is_empty() {
                    format!("♪ {}", self.title)
                } else {
                    format!("♪ {} - {}", self.title, self.artist)
                };
                (fallback, 0.0)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoverZone {
    #[default]
    None,
    Logo,
    Lyrics,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    Clash,
    Wifi,
    ControlCenter,
    Clock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupKind {
    #[default]
    None,
    Clash,
    ControlCenter,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if self.right <= self.left || self.bottom <= self.top {
            return false;
        }
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[derive(Debug, Clone, Default)]
pub struct HitZones {
    pub logo: RectF,
    pub lyrics: RectF,
    pub media_prev: RectF,
    pub media_play_pause: RectF,
    pub media_next: RectF,
    pub clash: RectF,
    pub wifi: RectF,
    pub control_center: RectF,
    pub clock: RectF,
}

pub struct AppState {
    pub config: AppConfig,
    pub config_generation: u64,
    pub system: SystemMetrics,
    pub audio: AudioState,
    pub clash: ClashState,
    pub media: MediaState,
    pub hover: HoverZone,
    pub hit_zones: HitZones,
    pub shell_fullscreen: bool,
    pub poll_fullscreen: bool,
    pub bar_currently_hidden: bool,
    pub user_hidden: bool,
    pub active_popup: PopupKind,
    pub popup_max_rows: usize,
    pub node_scroll_offset: usize,
    pub auto_start_enabled: bool,
    pub acrylic_supported: bool,
}

impl AppState {
    pub fn new(config: AppConfig, auto_start_enabled: bool) -> Arc<RwLock<Self>> {
        Arc::new(RwLock::new(Self {
            config,
            config_generation: 1,
            system: SystemMetrics::default(),
            audio: AudioState::default(),
            clash: ClashState::default(),
            media: MediaState::default(),
            hover: HoverZone::None,
            hit_zones: HitZones::default(),
            shell_fullscreen: false,
            poll_fullscreen: false,
            bar_currently_hidden: false,
            user_hidden: false,
            active_popup: PopupKind::None,
            popup_max_rows: 8,
            node_scroll_offset: 0,
            auto_start_enabled,
            acrylic_supported: true,
        }))
    }

    pub fn should_bar_be_visible(&self) -> bool {
        if self.user_hidden {
            return false;
        }
        if self.config.auto_hide_fullscreen && (self.shell_fullscreen || self.poll_fullscreen) {
            return false;
        }
        true
    }

    pub fn effective_speed(&self) -> (u64, u64) {
        match self.config.speed_source {
            SpeedSource::Clash if self.clash.connected => {
                let fresh = self
                    .clash
                    .last_traffic_update
                    .map(|t| t.elapsed() < Duration::from_secs(5))
                    .unwrap_or(false);
                if fresh {
                    (self.clash.proxy_up_bps, self.clash.proxy_down_bps)
                } else {
                    (0, 0)
                }
            }
            _ => (self.system.net_up_bps, self.system.net_down_bps),
        }
    }
}

pub fn format_speed_compact(bps: u64) -> String {
    let kb = bps as f64 / 1024.0;
    if kb < 1000.0 {
        format!("{:.1}K/s", kb)
    } else {
        let mb = kb / 1024.0;
        if mb < 100.0 {
            format!("{:.1}M/s", mb)
        } else {
            format!("{:.0}M/s", mb)
        }
    }
}
