use crate::state::AppState;
use parking_lot::RwLock;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_ROW2,
        MIB_IF_TABLE2,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::{
        GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    fn ft_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    pub struct CpuSampler {
        prev_idle: u64,
        prev_kernel: u64,
        prev_user: u64,
    }

    impl CpuSampler {
        pub fn new() -> Self {
            let (i, k, u) = Self::read_times();
            Self {
                prev_idle: i,
                prev_kernel: k,
                prev_user: u,
            }
        }

        fn read_times() -> (u64, u64, u64) {
            unsafe {
                let mut idle = FILETIME::default();
                let mut kernel = FILETIME::default();
                let mut user = FILETIME::default();
                if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                    (ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user))
                } else {
                    (0, 0, 0)
                }
            }
        }

        pub fn sample(&mut self) -> f32 {
            let (i, k, u) = Self::read_times();
            let di = i.saturating_sub(self.prev_idle);
            let dk = k.saturating_sub(self.prev_kernel);
            let du = u.saturating_sub(self.prev_user);
            self.prev_idle = i;
            self.prev_kernel = k;
            self.prev_user = u;

            let total = dk.saturating_add(du);
            if total == 0 {
                return 0.0;
            }
            let busy = total.saturating_sub(di);
            ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
        }
    }

    pub fn read_memory_pct() -> u32 {
        unsafe {
            let mut status = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut status).is_ok() {
                status.dwMemoryLoad
            } else {
                0
            }
        }
    }

    pub fn read_battery() -> (bool, u8, bool) {
        unsafe {
            let mut sps = SYSTEM_POWER_STATUS::default();
            if GetSystemPowerStatus(&mut sps).is_ok() {
                // 128 = No system battery; 8 = Charging (L06)
                let has_battery = (sps.BatteryFlag & 128) == 0 && sps.BatteryLifePercent <= 100;
                let pct = sps.BatteryLifePercent.min(100);
                let charging = (sps.BatteryFlag & 8) != 0;
                (has_battery, pct, charging)
            } else {
                (false, 0, false)
            }
        }
    }

    /// Reads total bytes sent/received across active physical Ethernet/Wi-Fi adapters
    /// (filtering out loopback, virtual/filter/TUN interfaces to avoid double counting).
    pub fn read_network_bytes() -> (u64, u64, bool) {
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_err() || table.is_null() {
                return (0, 0, false);
            }
            let num = (*table).NumEntries as usize;
            let rows: &[MIB_IF_ROW2] =
                std::slice::from_raw_parts((*table).Table.as_ptr(), num);

            let mut total_out: u64 = 0;
            let mut total_in: u64 = 0;
            let mut connected = false;

            for row in rows {
                let is_hw = (row.InterfaceAndOperStatusFlags._bitfield & 0x01) != 0;
                let is_filter = (row.InterfaceAndOperStatusFlags._bitfield & 0x02) != 0;
                let is_up = row.OperStatus == IfOperStatusUp;
                let is_net_type = row.Type == IF_TYPE_ETHERNET_CSMACD
                    || row.Type == IF_TYPE_IEEE80211;

                if is_hw && !is_filter && is_up && is_net_type {
                    connected = true;
                    total_out = total_out.saturating_add(row.OutOctets);
                    total_in = total_in.saturating_add(row.InOctets);
                }
            }

            FreeMibTable(table as *const _);
            (total_out, total_in, connected)
        }
    }

    /// Returns `(hwnd_raw, app_name)`, skipping `OpenProcess` whenever foreground HWND hasn't changed (Top 5).
    pub fn read_active_app_cached(last_hwnd: isize) -> Option<(isize, String)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let raw = hwnd.0 as isize;
            if raw == last_hwnd {
                return None;
            }
            if hwnd.0.is_null() {
                return Some((0, "Desktop".to_string()));
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return Some((raw, "Desktop".to_string()));
            }
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return Some((raw, "Windows".to_string()));
            };
            let mut buf = [0u16; 260];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || size == 0 {
                return Some((raw, "Windows".to_string()));
            }
            let path = String::from_utf16_lossy(&buf[..size as usize]);
            let stem = std::path::Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Windows");
            Some((raw, prettify_app_name(stem)))
        }
    }

    fn prettify_app_name(stem: &str) -> String {
        match stem.to_ascii_lowercase().as_str() {
            "chrome" => "Chrome".to_string(),
            "msedge" => "Edge".to_string(),
            "firefox" => "Firefox".to_string(),
            "explorer" => "桌面".to_string(),
            "code" => "VS Code".to_string(),
            "wechat" | "weixin" => "微信".to_string(),
            "qq" => "QQ".to_string(),
            "qqmusic" => "QQ音乐".to_string(),
            "cloudmusic" => "网易云音乐".to_string(),
            "clash-verge" | "clash verge" => "Clash Verge".to_string(),
            "feishu" | "lark" => "飞书".to_string(),
            "windowsterminal" | "wt" => "Terminal".to_string(),
            "notepad" => "记事本".to_string(),
            "winmacbar" => "WinMacBar".to_string(),
            _ => {
                // Capitalize first letter
                let mut chars = stem.chars();
                match chars.next() {
                    Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                    None => "Windows".to_string(),
                }
            }
        }
    }
}

pub fn spawn_sysinfo_worker(state: Arc<RwLock<AppState>>) {
    thread::spawn(move || {
        #[cfg(windows)]
        {
            let mut cpu = win::CpuSampler::new();
            let (mut prev_out, mut prev_in, _) = win::read_network_bytes();
            let mut prev_t = Instant::now();
            let mut tick: u64 = 0;
            let mut last_fg_hwnd: isize = -1;

            loop {
                thread::sleep(Duration::from_millis(1000));
                tick += 1;

                let (want_app, want_cpu_mem, want_bat) = {
                    let st = state.read();
                    (
                        st.config.show_active_app,
                        st.config.show_cpu_mem,
                        st.config.show_battery,
                    )
                };

                let now = Instant::now();
                let dt = now.duration_since(prev_t).as_secs_f64().max(0.2);
                prev_t = now;

                let (cur_out, cur_in, connected) = win::read_network_bytes();
                let up_bps = ((cur_out.saturating_sub(prev_out)) as f64 / dt) as u64;
                let down_bps = ((cur_in.saturating_sub(prev_in)) as f64 / dt) as u64;
                prev_out = cur_out;
                prev_in = cur_in;

                let active_app_update = if want_app {
                    if let Some((h, name)) = win::read_active_app_cached(last_fg_hwnd) {
                        last_fg_hwnd = h;
                        Some(name)
                    } else {
                        None
                    }
                } else {
                    None
                };

                // Only sample CPU/RAM/Battery when enabled in config (Top 5)
                let slow_sample = tick % 2 == 1;
                let cpu_pct = if slow_sample && want_cpu_mem {
                    Some(cpu.sample())
                } else {
                    None
                };
                let mem_pct = if slow_sample && want_cpu_mem {
                    Some(win::read_memory_pct())
                } else {
                    None
                };
                let bat_info = if slow_sample && want_bat {
                    Some(win::read_battery())
                } else {
                    None
                };

                let mut st = state.write();
                st.system.net_up_bps = up_bps;
                st.system.net_down_bps = down_bps;
                st.system.net_connected = connected;
                if let Some(app) = active_app_update {
                    if app != "WinMacBar" {
                        st.system.active_app = app;
                    }
                }
                if let Some(c) = cpu_pct {
                    st.system.cpu_pct = c;
                }
                if let Some(pct) = mem_pct {
                    st.system.mem_pct = pct;
                }
                if let Some((has_bat, pct, charging)) = bat_info {
                    st.system.has_battery = has_bat;
                    st.system.battery_pct = pct;
                    st.system.battery_charging = charging;
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = state;
        }
    });
}
