#[cfg(windows)]
pub mod win {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible,
    };

    /// Detects exclusive D3D fullscreen games AND borderless-fullscreen games/videos
    /// specifically on the primary monitor where WinMacBar resides (M17).
    pub fn is_fullscreen_active(bar_hwnd: HWND, popup_hwnd: HWND) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() || fg == bar_hwnd || fg == popup_hwnd {
                return false;
            }
            if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
                return false;
            }

            // Ignore desktop shell windows
            let mut class_buf = [0u16; 64];
            let len = GetClassNameW(fg, &mut class_buf);
            if len > 0 {
                let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
                if matches!(
                    cls.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) {
                    return false;
                }
            }

            // Only react if the foreground window is on the same monitor as our top bar
            let primary = MonitorFromWindow(bar_hwnd, MONITOR_DEFAULTTOPRIMARY);
            let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
            if fg_mon != primary {
                return false;
            }

            // 1. Exclusive D3D/Vulkan fullscreen on this monitor
            if let Ok(state) = SHQueryUserNotificationState() {
                if state == QUNS_RUNNING_D3D_FULL_SCREEN {
                    return true;
                }
            }

            // 2. Visible extended frame bounds check (avoids invisible resize border false positives)
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(primary, &mut mi).as_bool() {
                return false;
            }
            let mon = mi.rcMonitor;

            let mut rc = RECT::default();
            let got_ext = DwmGetWindowAttribute(
                fg,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rc as *mut _ as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok();
            if !got_ext && GetWindowRect(fg, &mut rc).is_err() {
                return false;
            }

            // Covers full physical monitor rect (within 2px tolerance)
            rc.left <= mon.left + 2
                && rc.top <= mon.top + 2
                && rc.right >= mon.right - 2
                && rc.bottom >= mon.bottom - 2
        }
    }
}
