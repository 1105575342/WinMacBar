use crate::state::{AppState, ClashNode};
use crate::sysproxy;
use parking_lot::RwLock;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum ClashCommand {
    RefreshNow,
    SwitchMode(String),
    SwitchNode { group: String, node: String },
    SetSystemProxy(bool),
    TestAllDelays,
}

#[derive(Clone)]
pub struct ClashController {
    tx: Sender<ClashCommand>,
}

impl ClashController {
    pub fn send(&self, cmd: ClashCommand) {
        let _ = self.tx.send(cmd);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClashEndpoint {
    NamedPipe { path: String },
    Http { url: String, secret: String },
}

impl ClashEndpoint {
    fn desc(&self) -> String {
        match self {
            Self::NamedPipe { path } => path.clone(),
            Self::Http { url, .. } => url.clone(),
        }
    }
}

pub fn spawn_clash_worker(state: Arc<RwLock<AppState>>) -> ClashController {
    let (tx, rx) = mpsc::channel::<ClashCommand>();
    let active_ep = Arc::new(RwLock::new(None::<(u64, ClashEndpoint)>));

    let state_meta = state.clone();
    let ep_meta = active_ep.clone();
    thread::spawn(move || meta_loop(state_meta, rx, ep_meta));

    let state_traffic = state;
    let ep_traffic = active_ep;
    thread::spawn(move || traffic_loop(state_traffic, ep_traffic));

    ClashController { tx }
}

fn discover_endpoints(cfg_url: &str, cfg_secret: &str) -> Vec<ClashEndpoint> {
    let mut list: Vec<ClashEndpoint> = Vec::new();
    let mut push_unique = |ep: ClashEndpoint| {
        if !list.contains(&ep) {
            list.push(ep);
        }
    };

    // 1. Explicit user config (supports both \\.\pipe\... and http://...)
    let u = cfg_url.trim();
    if !u.is_empty() {
        if u.starts_with(r"\\.\pipe\") || u.starts_with("//./pipe/") {
            push_unique(ClashEndpoint::NamedPipe {
                path: u.replace('/', r"\"),
            });
        } else {
            let norm = normalize_url(u);
            if !norm.is_empty() {
                push_unique(ClashEndpoint::Http {
                    url: norm,
                    secret: cfg_secret.trim().to_string(),
                });
            }
        }
    }

    // 2. Discover from Clash Verge Rev & Clash Verge config directories (S02, M18)
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata);
        let dirs = [
            base.join("io.github.clash-verge-rev.clash-verge-rev"),
            base.join("clash-verge"),
            base.join("clash"),
        ];
        for d in dirs {
            // Runtime generated config `clash-verge.yaml` is highest priority
            for fname in ["clash-verge.yaml", "config.yaml", "verge.yaml"] {
                let p = d.join(fname);
                if let Ok(content) = fs::read_to_string(&p) {
                    if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
                        // Named Pipe first (Clash Verge Rev v2.x default!)
                        if let Some(pipe) = yaml
                            .get("external-controller-pipe")
                            .and_then(|v| v.as_str())
                        {
                            let pipe = pipe.trim();
                            if !pipe.is_empty() {
                                push_unique(ClashEndpoint::NamedPipe {
                                    path: pipe.to_string(),
                                });
                            }
                        }

                        // HTTP controller if enabled & non-empty
                        let ctrl = yaml
                            .get("external-controller")
                            .or_else(|| yaml.get("clash_core_external_controller"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if !ctrl.is_empty() {
                            let secret = yaml_scalar_to_string(yaml.get("secret"));
                            let norm = normalize_url(ctrl);
                            if !norm.is_empty() {
                                push_unique(ClashEndpoint::Http { url: norm, secret });
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. Well-known Clash Verge Rev Named Pipe default (S02)
    push_unique(ClashEndpoint::NamedPipe {
        path: r"\\.\pipe\verge-mihomo".to_string(),
    });

    // 4. Local HTTP defaults WITHOUT leaking user's custom secret (M19)
    for default_url in ["http://127.0.0.1:9097", "http://127.0.0.1:9090"] {
        push_unique(ClashEndpoint::Http {
            url: default_url.to_string(),
            secret: String::new(),
        });
    }

    list
}

fn yaml_scalar_to_string(v: Option<&serde_yaml::Value>) -> String {
    match v {
        Some(serde_yaml::Value::String(s)) => s.clone(),
        Some(serde_yaml::Value::Number(n)) => n.to_string(),
        Some(serde_yaml::Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn normalize_url(raw: &str) -> String {
    let mut s = raw.trim().trim_end_matches('/').to_string();
    if s.is_empty() {
        return s;
    }
    if s.starts_with(':') {
        s = format!("127.0.0.1{}", s);
    }
    if s.starts_with("0.0.0.0:") {
        s = s.replacen("0.0.0.0:", "127.0.0.1:", 1);
    }
    if !s.starts_with("http://") && !s.starts_with("https://") {
        s = format!("http://{}", s);
    }
    s
}

fn agent_fast() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(800))
        .timeout_read(Duration::from_secs(3))
        .build()
}

/// Unified HTTP request over either HTTP/TCP (`ureq`) or Windows Named Pipe (`\\.\pipe\...`).
fn request_json(
    agent: &ureq::Agent,
    ep: &ClashEndpoint,
    method: &str,
    path_and_query: &str,
    body: Option<&Value>,
) -> Option<(u16, Option<Value>)> {
    match ep {
        ClashEndpoint::Http { url, secret } => {
            let full = format!("{}{}", url, path_and_query);
            let mut req = match method {
                "GET" => agent.get(&full),
                "PUT" => agent.put(&full),
                "PATCH" => agent.patch(&full),
                _ => return None,
            };
            if !secret.is_empty() {
                req = req.set("Authorization", &format!("Bearer {}", secret));
            }
            let resp = match body {
                Some(b) => req.send_json(b.clone()),
                None => req.call(),
            };
            match resp {
                Ok(r) => {
                    let status = r.status();
                    let val = r.into_json::<Value>().ok();
                    Some((status, val))
                }
                Err(_) => None,
            }
        }
        ClashEndpoint::NamedPipe { path } => pipe_http_json(path, method, path_and_query, body),
    }
}

/// Non-blocking Windows Named Pipe readiness check with configurable poll step (Top 2).
#[cfg(windows)]
fn pipe_wait_readable(file: &std::fs::File, deadline: Instant, step: Duration) -> Result<usize, ()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::PeekNamedPipe;

    let handle = HANDLE(file.as_raw_handle() as _);
    loop {
        let mut avail: u32 = 0;
        let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut avail), None).is_ok() };
        if !ok {
            return Err(());
        }
        if avail > 0 {
            return Ok(avail as usize);
        }
        if Instant::now() >= deadline {
            return Err(());
        }
        thread::sleep(step);
    }
}

#[cfg(not(windows))]
fn pipe_wait_readable(_file: &std::fs::File, _deadline: Instant, _step: Duration) -> Result<usize, ()> {
    Err(())
}

/// Lightweight HTTP/1.1 client over Windows Named Pipe with 3s timeout & 2MB cap (S02, P0-01).
fn pipe_http_json(
    pipe_path: &str,
    method: &str,
    path_and_query: &str,
    body: Option<&Value>,
) -> Option<(u16, Option<Value>)> {
    let mut file = OpenOptions::new().read(true).write(true).open(pipe_path).ok()?;
    let body_bytes = body
        .and_then(|v| serde_json::to_vec(v).ok())
        .unwrap_or_default();

    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n",
        method, path_and_query
    );
    if !body_bytes.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body_bytes.len()
        ));
    }
    req.push_str("\r\n");

    file.write_all(req.as_bytes()).ok()?;
    if !body_bytes.is_empty() {
        file.write_all(&body_bytes).ok()?;
    }
    file.flush().ok()?;

    const MAX_RESP_BYTES: usize = 2 * 1024 * 1024;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];

    while raw.len() < MAX_RESP_BYTES {
        match pipe_wait_readable(&file, deadline, Duration::from_millis(15)) {
            Ok(avail) => {
                let to_read = avail.min(buf.len()).min(MAX_RESP_BYTES - raw.len());
                match file.read(&mut buf[..to_read]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
            }
            Err(_) => break,
        }
    }

    parse_http_response(&raw)
}

fn parse_http_response(raw: &[u8]) -> Option<(u16, Option<Value>)> {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header_str = std::str::from_utf8(&raw[..sep]).ok()?;
    let status_line = header_str.lines().next()?;
    let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    let body_slice = &raw[sep + 4..];

    let is_chunked = header_str
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let decoded = if is_chunked {
        decode_chunked(body_slice)
    } else {
        body_slice.to_vec()
    };

    let json = if decoded.is_empty() {
        None
    } else {
        serde_json::from_slice::<Value>(&decoded).ok()
    };
    Some((status, json))
}

fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = data.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let len_str = std::str::from_utf8(&data[..pos]).unwrap_or("").trim();
        let len_hex = len_str.split(';').next().unwrap_or("");
        let Ok(len) = usize::from_str_radix(len_hex, 16) else {
            break;
        };
        data = &data[pos + 2..];
        if len == 0 || data.len() < len {
            break;
        }
        out.extend_from_slice(&data[..len]);
        data = if data.len() >= len + 2 {
            &data[len + 2..]
        } else {
            &[]
        };
    }
    out
}

/// Validates that the endpoint is genuinely a Mihomo / Clash controller (M19).
fn check_mihomo_alive(agent: &ureq::Agent, ep: &ClashEndpoint) -> bool {
    if let Some((status, Some(val))) = request_json(agent, ep, "GET", "/version", None) {
        return (200..300).contains(&status) && val.get("version").and_then(|v| v.as_str()).is_some();
    }
    false
}

fn find_alive(agent: &ureq::Agent, cfg_url: &str, cfg_secret: &str) -> Option<ClashEndpoint> {
    for ep in discover_endpoints(cfg_url, cfg_secret) {
        if check_mihomo_alive(agent, &ep) {
            return Some(ep);
        }
    }
    None
}

fn meta_loop(
    state: Arc<RwLock<AppState>>,
    rx: Receiver<ClashCommand>,
    active_ep_shared: Arc<RwLock<Option<(u64, ClashEndpoint)>>>,
) {
    let agent = agent_fast();
    let mut active_endpoint: Option<ClashEndpoint> = None;
    let mut last_cfg_gen: u64 = 0;
    let mut ep_gen: u64 = 0;

    loop {
        // Adaptive poll: 2s only while Clash popup is open; 15s ultra-low-overhead heartbeat when closed!
        let poll_interval = if state.read().clash_popup_open {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(15)
        };
        let pending_cmd = match rx.recv_timeout(poll_interval) {
            Ok(cmd) => Some(cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        let (cfg_gen, cfg_url, cfg_secret, pref_group) = {
            let st = state.read();
            (
                st.config_generation,
                st.config.clash_url.clone(),
                st.config.clash_secret.clone(),
                st.config.clash_group.clone(),
            )
        };

        // Config reloaded -> force endpoint rediscovery (M20)
        if cfg_gen != last_cfg_gen {
            last_cfg_gen = cfg_gen;
            active_endpoint = None;
        }

        // Execute user command first if endpoint is active
        if let (Some(cmd), Some(ep)) = (pending_cmd, active_endpoint.as_ref()) {
            handle_command(&agent, ep, &state, cmd);
        }

        let endpoint = if let Some(ep) = active_endpoint.clone() {
            if check_mihomo_alive(&agent, &ep) {
                Some(ep)
            } else {
                active_endpoint = None;
                find_alive(&agent, &cfg_url, &cfg_secret)
            }
        } else {
            find_alive(&agent, &cfg_url, &cfg_secret)
        };

        if let Some(ep) = endpoint {
            if active_endpoint.as_ref() != Some(&ep) {
                ep_gen += 1;
                active_endpoint = Some(ep.clone());
                *active_ep_shared.write() = Some((ep_gen, ep.clone()));
            }
            poll_clash_state(&agent, &ep, &pref_group, &state);
        } else {
            if active_endpoint.is_some() {
                active_endpoint = None;
                *active_ep_shared.write() = None;
            }
            let mut st = state.write();
            if st.clash.connected {
                st.clash.connected = false;
                st.clash.proxy_up_bps = 0;
                st.clash.proxy_down_bps = 0;
                st.clash.last_traffic_update = None;
            }
        }
    }
}

fn poll_clash_state(
    agent: &ureq::Agent,
    ep: &ClashEndpoint,
    preferred_group: &str,
    state: &Arc<RwLock<AppState>>,
) {
    // 1. /configs for routing mode & mixed-port (preserve previous mode if call fails — M23)
    let prev_mode = state.read().clash.mode.clone();
    let cfg_val = request_json(agent, ep, "GET", "/configs", None)
        .and_then(|(s, v)| if (200..300).contains(&s) { v } else { None });
    let mode = cfg_val
        .as_ref()
        .and_then(|v| v["mode"].as_str().map(|s| s.to_lowercase()))
        .unwrap_or_else(|| {
            if prev_mode.is_empty() {
                "rule".to_string()
            } else {
                prev_mode
            }
        });
    let mixed_port = cfg_val
        .as_ref()
        .and_then(|v| v["mixed-port"].as_u64().or_else(|| v["port"].as_u64()))
        .filter(|&p| p > 0 && p <= 65535)
        .map(|p| p as u16)
        .unwrap_or(7897);

    // 2. /proxies for active group & nodes
    let Some((status, Some(proxies_json))) = request_json(agent, ep, "GET", "/proxies", None)
    else {
        return;
    };
    if !(200..300).contains(&status) {
        return;
    }
    let Some(map) = proxies_json.get("proxies").and_then(|v| v.as_object()) else {
        return;
    };

    let group_name = pick_selector_group(map, preferred_group, &mode);
    let mut current_node = String::new();
    let mut nodes: Vec<ClashNode> = Vec::new();

    if let Some(gname) = &group_name {
        if let Some(gval) = map.get(gname) {
            current_node = gval["now"].as_str().unwrap_or("").to_string();
            let mut resolved = current_node.clone();
            for _ in 0..3 {
                if let Some(inner) = map.get(&resolved) {
                    if let Some(next) = inner["now"].as_str() {
                        resolved = next.to_string();
                        continue;
                    }
                }
                break;
            }
            if !resolved.is_empty() && resolved != current_node {
                current_node = format!("{} · {}", current_node, resolved);
            }

            if let Some(all) = gval["all"].as_array() {
                for item in all {
                    if let Some(name) = item.as_str() {
                        let delay_ms = extract_node_delay(map, name);
                        nodes.push(ClashNode {
                            name: name.to_string(),
                            delay_ms,
                        });
                    }
                }
            }
        }
    }

    let mut st = state.write();
    st.clash.connected = true;
    st.clash.endpoint_desc = ep.desc();
    st.clash.mode = mode;
    st.clash.mixed_port = mixed_port;
    st.clash.active_group = group_name.unwrap_or_else(|| "PROXY".to_string());
    st.clash.current_node = if current_node.is_empty() {
        "未选择".to_string()
    } else {
        current_node
    };
    st.clash.nodes = nodes;
}

/// Picks the best Selector proxy group without erroneously picking GLOBAL in rule mode (M22).
fn pick_selector_group(
    map: &serde_json::Map<String, Value>,
    preferred: &str,
    mode: &str,
) -> Option<String> {
    if mode == "global" && map.contains_key("GLOBAL") {
        return Some("GLOBAL".to_string());
    }

    let is_selector = |k: &str| -> bool {
        map.get(k)
            .and_then(|v| v["type"].as_str())
            .map(|t| t == "Selector")
            .unwrap_or(false)
    };

    if !preferred.trim().is_empty() && is_selector(preferred.trim()) {
        return Some(preferred.trim().to_string());
    }

    let priority = [
        "节点选择",
        "PROXY",
        "Proxy",
        "🚀 节点选择",
        "🔰 节点选择",
        "手动切换",
        "✈️ 节点选择",
        "Select",
    ];
    for name in priority {
        if is_selector(name) {
            return Some(name.to_string());
        }
    }

    // Pick non-GLOBAL Selector with the largest node list
    let mut best: Option<(String, usize)> = None;
    for (k, v) in map {
        if v["type"].as_str() == Some("Selector") && k != "GLOBAL" {
            let count = v["all"].as_array().map(|a| a.len()).unwrap_or(0);
            if best.as_ref().map(|b| count > b.1).unwrap_or(true) {
                best = Some((k.clone(), count));
            }
        }
    }
    best.map(|b| b.0).or_else(|| {
        if map.contains_key("GLOBAL") {
            Some("GLOBAL".to_string())
        } else {
            None
        }
    })
}

fn extract_node_delay(map: &serde_json::Map<String, Value>, name: &str) -> Option<u32> {
    map.get(name)?["history"]
        .as_array()?
        .last()?["delay"]
        .as_u64()
        .filter(|&d| d > 0)
        .map(|d| d as u32)
}

fn handle_command(
    agent: &ureq::Agent,
    ep: &ClashEndpoint,
    state: &Arc<RwLock<AppState>>,
    cmd: ClashCommand,
) {
    match cmd {
        ClashCommand::RefreshNow => {}
        ClashCommand::SwitchMode(mode) => {
            let body = serde_json::json!({ "mode": mode });
            let ok = request_json(agent, ep, "PATCH", "/configs", Some(&body))
                .map(|(s, _)| (200..300).contains(&s))
                .unwrap_or(false);
            let mut st = state.write();
            st.clash.status_hint = if ok {
                String::new()
            } else {
                "切换模式失败".to_string()
            };
        }
        ClashCommand::SwitchNode { group, node } => {
            let enc_group = urlencoding::encode(&group);
            let path = format!("/proxies/{}", enc_group);
            let body = serde_json::json!({ "name": node });
            let ok = request_json(agent, ep, "PUT", &path, Some(&body))
                .map(|(s, _)| (200..300).contains(&s))
                .unwrap_or(false);
            let mut st = state.write();
            st.clash.status_hint = if ok {
                String::new()
            } else {
                "切换节点失败".to_string()
            };
        }
        ClashCommand::SetSystemProxy(target) => {
            let port = state.read().clash.mixed_port;
            if sysproxy::set_enabled(target, port) {
                let verified = sysproxy::is_enabled();
                let mut st = state.write();
                st.clash.system_proxy_enabled = verified;
                st.clash.status_hint = if verified {
                    "系统代理已开启".to_string()
                } else {
                    "系统代理已关闭".to_string()
                };
            }
        }
        ClashCommand::TestAllDelays => {
            // Run delay test in its own background thread so mode/node commands are NEVER blocked (M24)
            let already_testing = {
                let mut st = state.write();
                if st.clash.testing_delay {
                    true
                } else {
                    st.clash.testing_delay = true;
                    st.clash.status_hint = "测速中...".to_string();
                    false
                }
            };
            if already_testing {
                return;
            }

            let nodes: Vec<String> = state
                .read()
                .clash
                .nodes
                .iter()
                .take(24)
                .map(|n| n.name.clone())
                .collect();
            let ep_clone = ep.clone();
            let st_clone = state.clone();

            thread::spawn(move || {
                let test_agent = agent_fast();
                let mut results: HashMap<String, Option<u32>> = HashMap::new();
                for n in nodes {
                    let d = test_single_delay(&test_agent, &ep_clone, &n);
                    results.insert(n, d);
                }
                let mut st = st_clone.write();
                for node in &mut st.clash.nodes {
                    if let Some(d) = results.get(&node.name) {
                        node.delay_ms = *d;
                    }
                }
                st.clash.testing_delay = false;
                st.clash.status_hint = "测速完成".to_string();
            });
        }
    }
}

fn test_single_delay(agent: &ureq::Agent, ep: &ClashEndpoint, name: &str) -> Option<u32> {
    let enc = urlencoding::encode(name);
    let path = format!(
        "/proxies/{}/delay?timeout=3000&url=http://www.gstatic.com/generate_204",
        enc
    );
    let (status, Some(val)) = request_json(agent, ep, "GET", &path, None)? else {
        return None;
    };
    if !(200..300).contains(&status) {
        return None;
    }
    val["delay"].as_u64().filter(|&d| d > 0).map(|d| d as u32)
}

/// Streams real-time proxy upload/download speed from Mihomo `/traffic` over HTTP or Named Pipe (S02, M21).
fn traffic_loop(
    state: Arc<RwLock<AppState>>,
    active_ep_shared: Arc<RwLock<Option<(u64, ClashEndpoint)>>>,
) {
    let stream_agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(5))
        .build();

    loop {
        let ep_opt = active_ep_shared.read().clone();
        let Some((my_gen, ep)) = ep_opt else {
            thread::sleep(Duration::from_secs(2));
            continue;
        };

        match ep {
            ClashEndpoint::Http { ref url, ref secret } => {
                let mut req = stream_agent.get(&format!("{}/traffic", url));
                if !secret.is_empty() {
                    req = req.set("Authorization", &format!("Bearer {}", secret));
                }
                if let Ok(resp) = req.call() {
                    let reader = BufReader::new(resp.into_reader());
                    read_traffic_lines(reader, my_gen, &state, &active_ep_shared);
                }
            }
            ClashEndpoint::NamedPipe { ref path } => {
                if let Ok(mut file) = OpenOptions::new().read(true).write(true).open(path) {
                    let req = "GET /traffic HTTP/1.1\r\nHost: localhost\r\n\r\n";
                    if file.write_all(req.as_bytes()).is_ok() && file.flush().is_ok() {
                        read_pipe_traffic_stream(&mut file, my_gen, &state, &active_ep_shared);
                    }
                }
            }
        }

        // Stream disconnected -> clear stale traffic speed (M21)
        {
            let mut st = state.write();
            st.clash.proxy_up_bps = 0;
            st.clash.proxy_down_bps = 0;
            st.clash.last_traffic_update = None;
        }
        thread::sleep(Duration::from_secs(2));
    }
}

/// Reads streaming `/traffic` JSON lines over Named Pipe with per-chunk 5s timeout & endpoint cancel check (P0-01).
fn read_pipe_traffic_stream(
    file: &mut std::fs::File,
    my_gen: u64,
    state: &Arc<RwLock<AppState>>,
    active_ep_shared: &Arc<RwLock<Option<(u64, ClashEndpoint)>>>,
) {
    let mut acc = Vec::new();
    let mut headers_done = false;
    let mut buf = [0u8; 4096];

    loop {
        let still_same = active_ep_shared
            .read()
            .as_ref()
            .map(|(g, _)| *g == my_gen)
            .unwrap_or(false);
        if !still_same {
            break;
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        // Streaming /traffic emits ~1 line/sec; 150ms step cuts idle PeekNamedPipe syscalls by ~85% (Top 2)
        let Ok(avail) = pipe_wait_readable(file, deadline, Duration::from_millis(150)) else {
            break;
        };
        let to_read = avail.min(buf.len());
        match file.read(&mut buf[..to_read]) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                acc.extend_from_slice(&buf[..n]);
                if acc.len() > 64 * 1024 {
                    acc.clear();
                    break;
                }
            }
        }

        if !headers_done {
            if let Some(pos) = acc.windows(4).position(|w| w == b"\r\n\r\n") {
                acc.drain(..pos + 4);
                headers_done = true;
            } else {
                continue;
            }
        }

        while let Some(nl) = acc.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = acc.drain(..=nl).collect();
            if let Ok(txt) = std::str::from_utf8(&line_bytes) {
                let trimmed = txt.trim();
                if trimmed.starts_with('{') {
                    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                        let up = val["up"].as_u64().unwrap_or(0);
                        let down = val["down"].as_u64().unwrap_or(0);
                        let mut st = state.write();
                        st.clash.proxy_up_bps = up;
                        st.clash.proxy_down_bps = down;
                        st.clash.last_traffic_update = Some(Instant::now());
                    }
                }
            }
        }
    }
}

fn read_traffic_lines<R: Read>(
    reader: BufReader<R>,
    my_gen: u64,
    state: &Arc<RwLock<AppState>>,
    active_ep_shared: &Arc<RwLock<Option<(u64, ClashEndpoint)>>>,
) {
    for line in reader.lines() {
        // Abort old stream immediately if endpoint changed (M20)
        let still_same = active_ep_shared
            .read()
            .as_ref()
            .map(|(g, _)| *g == my_gen)
            .unwrap_or(false);
        if !still_same {
            break;
        }

        match line {
            Ok(txt) => {
                let trimmed = txt.trim();
                if !trimmed.starts_with('{') {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    let up = val["up"].as_u64().unwrap_or(0);
                    let down = val["down"].as_u64().unwrap_or(0);
                    let mut st = state.write();
                    st.clash.proxy_up_bps = up;
                    st.clash.proxy_down_bps = down;
                    st.clash.last_traffic_update = Some(Instant::now());
                }
            }
            Err(_) => break,
        }
    }
}
