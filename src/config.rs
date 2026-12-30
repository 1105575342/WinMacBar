use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpeedSource {
    Clash,
    System,
}

impl Default for SpeedSource {
    fn default() -> Self {
        Self::System
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Status bar height in logical pixels (96 DPI). Clamped to 24..=64. Default: 32.
    pub bar_height: i32,
    /// Background tint alpha (0..255) over Windows 11 Acrylic backdrop. Default: 145.
    pub bg_alpha: u8,
    /// Optional explicit Clash Verge / Mihomo controller:
    /// HTTP URL (e.g. "http://127.0.0.1:9097") OR Windows Named Pipe (e.g. "\\\\.\\pipe\\verge-mihomo").
    /// Leave empty for automatic discovery from Clash Verge Rev / Clash Verge config files.
    pub clash_url: String,
    /// Optional explicit Clash Verge / Mihomo HTTP API secret.
    pub clash_secret: String,
    /// Preferred proxy group name (e.g. "PROXY" or "节点选择"). Leave empty to auto-detect.
    pub clash_group: String,
    /// Whether network speed displays total system NIC traffic or Clash proxy traffic.
    pub speed_source: SpeedSource,
    /// Only show lyrics when QQ Music is running/playing (true by default).
    pub qq_music_only: bool,
    /// Show CPU and memory usage pills.
    pub show_cpu_mem: bool,
    /// Show active foreground application name on the left.
    pub show_active_app: bool,
    /// Show battery pill (auto-hides on desktops without a battery).
    pub show_battery: bool,
    /// Automatically hide when fullscreen or borderless-fullscreen apps/games are active.
    pub auto_hide_fullscreen: bool,
    /// Manual lyric timing offset in milliseconds (positive = earlier, negative = later).
    pub lyric_offset_ms: i64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bar_height: 32,
            bg_alpha: 145,
            clash_url: String::new(),
            clash_secret: String::new(),
            clash_group: String::new(),
            speed_source: SpeedSource::System,
            qq_music_only: true,
            show_cpu_mem: false,
            show_active_app: true,
            show_battery: false,
            auto_hide_fullscreen: true,
            lyric_offset_ms: 0,
        }
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("WinMacBar")
    } else {
        PathBuf::from(".")
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn cache_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("WinMacBar").join("lyrics_cache")
    } else {
        config_dir().join("lyrics_cache")
    }
}

impl AppConfig {
    fn sanitize(mut self) -> Self {
        self.bar_height = self.bar_height.clamp(24, 64);
        self.lyric_offset_ms = self.lyric_offset_ms.clamp(-30_000, 30_000);
        self
    }

    /// Loads config if present; NEVER overwrites an existing malformed config file (S04).
    /// Only creates a default config.json when the file does not exist.
    pub fn load_or_create() -> Self {
        let path = config_path();
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
                    return cfg.sanitize();
                }
            }
            // File exists but failed to read/parse: return defaults in memory without clobbering disk!
            return Self::default();
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Reloads config from disk; returns None if reading/parsing fails so caller keeps last valid config.
    pub fn try_reload() -> Option<Self> {
        let raw = fs::read_to_string(config_path()).ok()?;
        let cfg = serde_json::from_str::<AppConfig>(&raw).ok()?;
        Some(cfg.sanitize())
    }

    /// Ensures config.json exists on disk without overwriting an existing file.
    pub fn ensure_file_exists(&self) {
        if !config_path().exists() {
            let _ = self.save();
        }
    }

    /// Atomic save via temporary file + rename so partial writes never corrupt config.json.
    pub fn save(&self) -> std::io::Result<()> {
        let dir = config_dir();
        fs::create_dir_all(&dir)?;
        let raw = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let tmp = dir.join("config.json.tmp");
        fs::write(&tmp, raw)?;
        let target = config_path();
        if target.exists() {
            let _ = fs::remove_file(&target);
        }
        fs::rename(tmp, target)
    }
}
