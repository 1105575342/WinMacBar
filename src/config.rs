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

pub const CURRENT_CONFIG_VERSION: u32 = 2;

fn default_legacy_version() -> u32 {
    0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Internal schema version for seamless automatic migration on overwrite upgrades.
    #[serde(default = "default_legacy_version")]
    pub config_version: u32,
    /// Status bar height in logical pixels (96 DPI). Clamped to 22..=48. Default: 26.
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
    /// Internal guard: false when an existing malformed config.json was detected so we NEVER overwrite it (P0-02).
    #[serde(skip, default = "default_true")]
    pub loaded_clean: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CURRENT_CONFIG_VERSION,
            bar_height: 26,
            bg_alpha: 96,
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
            loaded_clean: true,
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
        self.bar_height = self.bar_height.clamp(22, 48);
        self.lyric_offset_ms = self.lyric_offset_ms.clamp(-30_000, 30_000);
        self
    }

    /// Loads config if present; NEVER overwrites an existing malformed config file (S04).
    /// Only creates a default config.json when the file does not exist.
    pub fn load_or_create() -> Self {
        let path = config_path();
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                    cfg.loaded_clean = true;
                    // Seamless upgrade migration from v1.0.x -> v1.1.x defaults while preserving custom settings
                    if cfg.config_version < CURRENT_CONFIG_VERSION {
                        if cfg.bar_height == 32 {
                            cfg.bar_height = 26;
                        }
                        if cfg.bg_alpha == 145 {
                            cfg.bg_alpha = 96;
                        }
                        cfg.config_version = CURRENT_CONFIG_VERSION;
                        cfg = cfg.sanitize();
                        let _ = cfg.save();
                        return cfg;
                    }
                    return cfg.sanitize();
                }
            }
            let mut cfg = Self::default();
            cfg.loaded_clean = false;
            return cfg;
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Reloads config from disk; returns None if reading/parsing fails so caller keeps last valid config.
    pub fn try_reload() -> Option<Self> {
        let raw = fs::read_to_string(config_path()).ok()?;
        let mut cfg = serde_json::from_str::<AppConfig>(&raw).ok()?;
        cfg.loaded_clean = true;
        Some(cfg.sanitize())
    }

    /// Ensures config.json exists on disk without overwriting an existing file.
    pub fn ensure_file_exists(&self) {
        if !config_path().exists() {
            let _ = self.save();
        }
    }

    /// Atomic save via temporary file + Windows MoveFileExW(MOVEFILE_REPLACE_EXISTING) (P0-02).
    pub fn save(&self) -> std::io::Result<()> {
        if !self.loaded_clean {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Refusing to overwrite malformed config.json",
            ));
        }
        let target = config_path();
        // Also verify current on-disk file isn't malformed if user edited it while running (P0-02)
        if target.exists() {
            if let Ok(existing) = fs::read_to_string(&target) {
                if serde_json::from_str::<serde_json::Value>(&existing).is_err() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Refusing to overwrite externally malformed config.json",
                    ));
                }
            }
        }
        let dir = config_dir();
        fs::create_dir_all(&dir)?;
        let raw = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let tmp = dir.join("config.json.tmp");
        fs::write(&tmp, raw)?;
        atomic_replace_file(&tmp, &target)
    }
}

#[cfg(windows)]
fn atomic_replace_file(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let to_wide = |p: &std::path::Path| -> Vec<u16> {
        OsStr::new(p.as_os_str())
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let s = to_wide(src);
    let d = to_wide(dst);
    unsafe {
        MoveFileExW(
            PCWSTR(s.as_ptr()),
            PCWSTR(d.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
}

#[cfg(not(windows))]
fn atomic_replace_file(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}
