#[cfg(windows)]
pub mod win {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::UI::Controls::MARGINS;

    // DWMSBT_TRANSIENTWINDOW = 3 (Windows 11 22H2+ Acrylic backdrop)
    const DWMSBT_TRANSIENTWINDOW: u32 = 3;

    /// Applies Windows 11 Acrylic backdrop + dark mode.
    /// Returns `true` if Acrylic backdrop succeeded, `false` if caller should use opaque dark fallback (M01).
    pub fn apply_win11_acrylic(hwnd: HWND, rounded_corners: bool) -> bool {
        unsafe {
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

            let backdrop: u32 = DWMSBT_TRANSIENTWINDOW;
            let backdrop_ok = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok();

            if rounded_corners {
                let corner = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
            }

            ext_ok && backdrop_ok
        }
    }
}
