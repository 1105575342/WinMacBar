#[cfg(windows)]
pub mod win {
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Shell::{
        SHAppBarMessage, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
        ABM_WINDOWPOSCHANGED, APPBARDATA,
    };

    pub const WM_APPBAR_CALLBACK: u32 = 0x8000 + 101;
    pub const ABN_POSCHANGED: usize = 1;
    pub const ABN_FULLSCREENAPP: usize = 2;

    #[derive(Debug, Clone, Copy)]
    pub struct AppBarGeometry {
        pub x: i32,
        pub y: i32,
        pub w: i32,
        pub h: i32,
        pub dpi: u32,
        pub work_bottom: i32,
    }

    pub struct AppBarRegistration {
        hwnd: HWND,
        registered: bool,
    }

    impl AppBarRegistration {
        pub fn new(hwnd: HWND) -> Self {
            Self {
                hwnd,
                registered: false,
            }
        }

        /// Reset internal flag after Explorer restart (`TaskbarCreated`) so `ABM_NEW` runs again (M14).
        pub fn reset_after_explorer_restart(&mut self) {
            self.registered = false;
        }

        /// Negotiates top desktop work-area reservation without calling `SetWindowPos` inside
        /// any RefCell borrow (caller applies `SetWindowPos` separately — S01, M15, M16).
        pub fn negotiate_top(&mut self, logical_height: i32) -> AppBarGeometry {
            unsafe {
                let mut abd = APPBARDATA {
                    cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                    hWnd: self.hwnd,
                    uCallbackMessage: WM_APPBAR_CALLBACK,
                    ..Default::default()
                };

                if !self.registered {
                    let ok = SHAppBarMessage(ABM_NEW, &mut abd) != 0;
                    self.registered = ok;
                }

                let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = GetMonitorInfoW(monitor, &mut mi);
                let mon_rc = mi.rcMonitor;

                let dpi = GetDpiForWindow(self.hwnd);
                let dpi = if dpi == 0 { 96 } else { dpi };
                let clamped_lh = logical_height.clamp(24, 64);
                let phys_h = ((clamped_lh as f32) * (dpi as f32 / 96.0)).round() as i32;

                abd.uEdge = ABE_TOP;
                abd.rc = RECT {
                    left: mon_rc.left,
                    top: mon_rc.top,
                    right: mon_rc.right,
                    bottom: mon_rc.top + phys_h,
                };

                if self.registered {
                    SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                    abd.rc.bottom = abd.rc.top + phys_h;
                    SHAppBarMessage(ABM_SETPOS, &mut abd);
                }

                let x = abd.rc.left;
                let y = abd.rc.top;
                let w = (abd.rc.right - abd.rc.left).max(1);
                let h = (abd.rc.bottom - abd.rc.top).max(1);

                AppBarGeometry {
                    x,
                    y,
                    w,
                    h,
                    dpi,
                    work_bottom: mi.rcWork.bottom,
                }
            }
        }

        pub fn notify_activate(&self) {
            if self.registered {
                unsafe {
                    let mut abd = APPBARDATA {
                        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                        hWnd: self.hwnd,
                        ..Default::default()
                    };
                    SHAppBarMessage(ABM_ACTIVATE, &mut abd);
                }
            }
        }

        pub fn notify_window_pos_changed(&self) {
            if self.registered {
                unsafe {
                    let mut abd = APPBARDATA {
                        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                        hWnd: self.hwnd,
                        ..Default::default()
                    };
                    SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut abd);
                }
            }
        }

        pub fn unregister(&mut self) {
            if self.registered {
                unsafe {
                    let mut abd = APPBARDATA {
                        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                        hWnd: self.hwnd,
                        ..Default::default()
                    };
                    SHAppBarMessage(ABM_REMOVE, &mut abd);
                }
                self.registered = false;
            }
        }

        pub fn parse_callback(wparam: usize, lparam: LPARAM) -> Option<AppBarEvent> {
            match wparam {
                ABN_FULLSCREENAPP => Some(AppBarEvent::Fullscreen(lparam.0 != 0)),
                ABN_POSCHANGED => Some(AppBarEvent::PosChanged),
                _ => None,
            }
        }
    }

    pub enum AppBarEvent {
        Fullscreen(bool),
        PosChanged,
    }

    impl Drop for AppBarRegistration {
        fn drop(&mut self) {
            self.unregister();
        }
    }
}
