#[cfg(windows)]
pub mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
        TrackPopupMenu, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
        TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN,
    };

    pub const WM_TRAY_ICON: u32 = 0x8000 + 102;
    const TRAY_ID: u32 = 1;

    pub const CMD_TOGGLE_AUTOSTART: u32 = 1001;
    pub const CMD_TOGGLE_VISIBLE: u32 = 1002;
    pub const CMD_TOGGLE_QQ_ONLY: u32 = 1003;
    pub const CMD_TOGGLE_SPEED_SRC: u32 = 1004;
    pub const CMD_OPEN_CONFIG: u32 = 1005;
    pub const CMD_RELOAD_CONFIG: u32 = 1006;
    pub const CMD_EXIT: u32 = 1099;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub struct TrayIcon {
        hwnd: HWND,
        added: bool,
    }

    impl TrayIcon {
        pub fn new(hwnd: HWND) -> Self {
            let mut tray = Self { hwnd, added: false };
            tray.add();
            tray
        }

        pub fn add(&mut self) {
            unsafe {
                let mut nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: TRAY_ID,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                    uCallbackMessage: WM_TRAY_ICON,
                    hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                    ..Default::default()
                };
                let tip = to_wide("WinMacBar - macOS 顶部状态栏");
                let n = tip.len().min(nid.szTip.len() - 1);
                nid.szTip[..n].copy_from_slice(&tip[..n]);

                if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                    self.added = true;
                }
            }
        }

        pub fn remove(&mut self) {
            if self.added {
                unsafe {
                    let nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: self.hwnd,
                        uID: TRAY_ID,
                        ..Default::default()
                    };
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                }
                self.added = false;
            }
        }
    }

    impl Drop for TrayIcon {
        fn drop(&mut self) {
            self.remove();
        }
    }

    pub struct MenuArgs {
        pub auto_start: bool,
        pub bar_visible: bool,
        pub qq_only: bool,
        pub speed_is_clash: bool,
        pub at_pos: Option<(i32, i32)>,
        pub align_top: bool,
    }

    /// Shows native Win32 context menu. MUST be called outside any `RUNTIME` RefCell borrow (S01, M10).
    pub fn show_context_menu(hwnd: HWND, args: &MenuArgs) -> u32 {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return 0;
            };

            let add_item = |id: u32, label: &str, checked: Option<bool>| {
                let w = to_wide(label);
                let mut flags = MF_STRING;
                if let Some(c) = checked {
                    flags |= if c { MF_CHECKED } else { MF_UNCHECKED };
                }
                let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
            };

            add_item(CMD_TOGGLE_AUTOSTART, "开机自启动", Some(args.auto_start));
            add_item(CMD_TOGGLE_VISIBLE, "显示顶部状态栏", Some(args.bar_visible));
            add_item(
                CMD_TOGGLE_QQ_ONLY,
                "仅 QQ 音乐运行时显示歌词",
                Some(args.qq_only),
            );
            add_item(
                CMD_TOGGLE_SPEED_SRC,
                if args.speed_is_clash {
                    "网速来源：Clash 代理流量"
                } else {
                    "网速来源：整机物理网卡"
                },
                None,
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(CMD_OPEN_CONFIG, "打开配置文件 (config.json)", None);
            add_item(CMD_RELOAD_CONFIG, "重新加载配置", None);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(CMD_EXIT, "退出 WinMacBar", None);

            let (x, y) = match args.at_pos {
                Some(p) => p,
                None => {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    (pt.x, pt.y)
                }
            };

            let align = if args.align_top {
                TPM_TOPALIGN
            } else {
                TPM_BOTTOMALIGN
            };

            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | align | TPM_RETURNCMD | TPM_RIGHTBUTTON,
                x,
                y,
                0,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as u32
        }
    }
}
