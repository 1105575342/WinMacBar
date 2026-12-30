#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, KEY_WRITE, REG_DWORD,
        REG_NOTIFY_CHANGE_LAST_SET, REG_SZ,
    };

    const INET_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn is_enabled() -> bool {
        unsafe {
            let subkey = to_wide(INET_KEY);
            let val_name = to_wide("ProxyEnable");
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }
            let mut dword: u32 = 0;
            let mut len = std::mem::size_of::<u32>() as u32;
            let ok = RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                None,
                Some(&mut dword as *mut u32 as *mut u8),
                Some(&mut len),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            ok && dword != 0
        }
    }

    pub fn set_enabled(enable: bool, mixed_port: u16) -> bool {
        unsafe {
            let subkey = to_wide(INET_KEY);
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_READ | KEY_WRITE,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }

            // If enabling and ProxyServer is empty, populate it from Clash mixed-port (default 7897)
            if enable {
                let srv_name = to_wide("ProxyServer");
                let mut existing_len: u32 = 0;
                let has_srv = RegQueryValueExW(
                    hkey,
                    PCWSTR(srv_name.as_ptr()),
                    None,
                    None,
                    None,
                    Some(&mut existing_len),
                )
                .is_ok()
                    && existing_len > 4;

                if !has_srv {
                    let port = if mixed_port > 0 { mixed_port } else { 7897 };
                    let addr = format!("127.0.0.1:{}", port);
                    let wide = to_wide(&addr);
                    let bytes = std::slice::from_raw_parts(
                        wide.as_ptr() as *const u8,
                        wide.len() * 2,
                    );
                    let _ = RegSetValueExW(
                        hkey,
                        PCWSTR(srv_name.as_ptr()),
                        0,
                        REG_SZ,
                        Some(bytes),
                    );
                }
            }

            let val_name = to_wide("ProxyEnable");
            let dword: u32 = if enable { 1 } else { 0 };
            let bytes = std::slice::from_raw_parts(&dword as *const u32 as *const u8, 4);
            let ok = RegSetValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                0,
                REG_DWORD,
                Some(bytes),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);

            if ok {
                // Broadcast system proxy change so Chrome/Edge/WinINet apps apply it immediately
                let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
                let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
            }
            ok
        }
    }

    /// Zero-CPU kernel event trigger: blocks inside Windows kernel until `Internet Settings`
    /// changes (e.g. Clash Verge or Windows Settings toggles System Proxy), then updates state immediately.
    pub fn watch_changes(on_change: impl Fn(bool) + Send + 'static) {
        std::thread::spawn(move || unsafe {
            let subkey = to_wide(INET_KEY);
            loop {
                let mut hkey = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey.as_ptr()),
                    0,
                    KEY_NOTIFY | KEY_READ,
                    &mut hkey,
                )
                .is_err()
                {
                    std::thread::sleep(std::time::Duration::from_secs(10));
                    continue;
                }

                // Initial sync
                on_change(is_enabled());

                // Sleep at 0% CPU until registry value changes
                while RegNotifyChangeKeyValue(
                    hkey,
                    false,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    None,
                    false,
                )
                .is_ok()
                {
                    on_change(is_enabled());
                }

                let _ = RegCloseKey(hkey);
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn is_enabled() -> bool {
        false
    }
    pub fn set_enabled(_enable: bool, _mixed_port: u16) -> bool {
        false
    }
    pub fn watch_changes(_on_change: impl Fn(bool) + Send + 'static) {}
}

pub use imp::{is_enabled, set_enabled, watch_changes};
