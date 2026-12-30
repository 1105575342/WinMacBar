#[cfg(windows)]
pub mod win {
    use std::ffi::c_void;
    use windows::core::s;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::Win32::UI::Controls::MARGINS;

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32, // AABBGGRR
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
    const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;

    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    /// Applies TRUE translucent frosted Acrylic blur behind a WS_POPUP window on Windows 11
    /// using `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` with ZERO dark frame border.
    /// Caller clears Direct2D with transparent `rgba(0,0,0,0)` so real blurred wallpaper shines through!
    pub fn apply_win11_acrylic(hwnd: HWND, rounded_corners: bool, tint_alpha: u8) -> bool {
        unsafe {
            // Extend glass frame into entire client area so D2D premultiplied alpha composites cleanly
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let ext_ok = DwmExtendFrameIntoClientArea(hwnd, &margins).is_ok();

            let dark: u32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );

            // Disable Windows 11's default 1px dark/gray window border (eliminates top/bottom black border!)
            let no_border: u32 = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &no_border as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );

            let corner = if rounded_corners {
                DWMWCP_ROUND
            } else {
                DWMWCP_DONOTROUND
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );

            // Apply real frosted Acrylic blur via user32!SetWindowCompositionAttribute
            // Format is AABBGGRR: subtle dark frosted glass tint (R=20, G=22, B=30)
            let a = tint_alpha.clamp(40, 210) as u32;
            let gradient_color = (a << 24) | (30 << 16) | (22 << 8) | 20;

            let mut accent_ok = false;
            if let Ok(user32) = GetModuleHandleA(s!("user32.dll")) {
                if let Some(proc) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
                    let func: SetWindowCompositionAttributeFn = std::mem::transmute(proc);
                    let mut policy = AccentPolicy {
                        accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                        accent_flags: 2, // Draw all borders transparently
                        gradient_color,
                        animation_id: 0,
                    };
                    let mut data = WindowCompositionAttribData {
                        attrib: WCA_ACCENT_POLICY,
                        pv_data: &mut policy as *mut _ as *mut c_void,
                        cb_data: std::mem::size_of::<AccentPolicy>(),
                    };
                    accent_ok = func(hwnd, &mut data) != 0;
                }
            }

            ext_ok && accent_ok
        }
    }
}
