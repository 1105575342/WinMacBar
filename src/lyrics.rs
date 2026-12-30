use crate::config::cache_dir;
use crate::state::LyricLine;
use serde::Deserialize;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::Duration;

/// Parse standard LRC text (`[mm:ss.xx]lyric text`) into sorted `LyricLine`s.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();

        while rest.starts_with('[') {
            if let Some(close) = rest.find(']') {
                let tag = &rest[1..close];
                if let Some(ms) = parse_timestamp(tag) {
                    timestamps.push(ms);
                    rest = &rest[close + 1..];
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        let text = rest.trim().to_string();
        if !timestamps.is_empty() && !text.is_empty() {
            for ms in timestamps {
                lines.push(LyricLine {
                    time_ms: ms,
                    text: text.clone(),
                });
            }
        }
    }

    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_s.trim().parse().ok()?;
    let (sec_s, frac_s) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => match sec_part.split_once(':') {
            Some((s, f)) => (s, Some(f)),
            None => (sec_part, None),
        },
    };
    let secs: u64 = sec_s.trim().parse().ok()?;
    let ms: u64 = match frac_s {
        Some(f) => {
            let trimmed = f.trim();
            if trimmed.len() == 2 {
                trimmed.parse::<u64>().ok()? * 10
            } else if trimmed.len() == 3 {
                trimmed.parse::<u64>().ok()?
            } else if trimmed.len() == 1 {
                trimmed.parse::<u64>().ok()? * 100
            } else {
                trimmed.get(..3)?.parse::<u64>().ok()?
            }
        }
        None => 0,
    };
    Some(mins * 60_000 + secs * 1_000 + ms)
}

/// Collision-free cache filename incorporating title, artist, and duration bucket (M29).
fn cache_file_for(title: &str, artist: &str, duration_ms: u64) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    title.to_lowercase().hash(&mut hasher);
    artist.to_lowercase().hash(&mut hasher);
    (duration_ms / 5000).hash(&mut hasher);
    let h = hasher.finish();
    cache_dir().join(format!("{:016x}.lrc", h))
}

#[derive(Deserialize)]
struct LrcLibItem {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
}

pub fn fetch_lyrics_cached(title: &str, artist: &str, duration_ms: u64) -> Vec<LyricLine> {
    let clean_title = clean_track_name(title);
    let clean_artist = artist.trim();
    if clean_title.is_empty() {
        return Vec::new();
    }

    let cpath = cache_file_for(&clean_title, clean_artist, duration_ms);
    if let Ok(cached) = fs::read_to_string(&cpath) {
        let parsed = parse_lrc(&cached);
        if !parsed.is_empty() {
            return parsed;
        }
    }

    let raw_lrc = fetch_from_lrclib(&clean_title, clean_artist, duration_ms)
        .or_else(|| fetch_from_netease(&clean_title, clean_artist));

    if let Some(lrc) = raw_lrc {
        let parsed = parse_lrc(&lrc);
        if !parsed.is_empty() {
            let _ = fs::create_dir_all(cache_dir());
            let _ = fs::write(&cpath, &lrc);
            return parsed;
        }
    }

    Vec::new()
}

fn clean_track_name(title: &str) -> String {
    let s = title.trim();
    let s = s.strip_suffix(" - QQ音乐").unwrap_or(s);
    s.trim().to_string()
}

fn make_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(5))
        .user_agent("WinMacBar/1.0")
        .build()
}

fn fetch_from_lrclib(title: &str, artist: &str, duration_ms: u64) -> Option<String> {
    let agent = make_agent();
    let t = urlencoding::encode(title);
    let a = urlencoding::encode(artist);

    if !artist.is_empty() {
        let mut url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}",
            t, a
        );
        if duration_ms > 0 {
            url.push_str(&format!("&duration={}", duration_ms / 1000));
        }
        if let Ok(resp) = agent.get(&url).call() {
            if let Ok(item) = resp.into_json::<LrcLibItem>() {
                if let Some(synced) = item.synced_lyrics {
                    if !synced.trim().is_empty() {
                        return Some(synced);
                    }
                }
            }
        }
    }

    let q = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{} {}", title, artist)
    };
    let search_url = format!(
        "https://lrclib.net/api/search?q={}",
        urlencoding::encode(&q)
    );
    if let Ok(resp) = agent.get(&search_url).call() {
        if let Ok(items) = resp.into_json::<Vec<LrcLibItem>>() {
            for item in items {
                if let Some(synced) = item.synced_lyrics {
                    if !synced.trim().is_empty() {
                        return Some(synced);
                    }
                }
            }
        }
    }

    None
}

fn fetch_from_netease(title: &str, artist: &str) -> Option<String> {
    let agent = make_agent();
    let kw = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{} {}", title, artist)
    };
    let search_url = format!(
        "https://music.163.com/api/search/get/web?s={}&type=1&limit=3",
        urlencoding::encode(&kw)
    );
    let resp = agent
        .get(&search_url)
        .set("Referer", "https://music.163.com/")
        .call()
        .ok()?;
    let val: serde_json::Value = resp.into_json().ok()?;
    let song_id = val["result"]["songs"][0]["id"].as_u64()?;

    let lrc_url = format!(
        "https://music.163.com/api/song/lyric?id={}&lv=1&kv=1&tv=-1",
        song_id
    );
    let lrc_resp = agent
        .get(&lrc_url)
        .set("Referer", "https://music.163.com/")
        .call()
        .ok()?;
    let lrc_val: serde_json::Value = lrc_resp.into_json().ok()?;
    let lyric = lrc_val["lrc"]["lyric"].as_str()?;
    if lyric.contains('[') {
        Some(lyric.to_string())
    } else {
        None
    }
}
