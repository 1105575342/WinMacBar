#![cfg_attr(windows, windows_subsystem = "windows")]

mod appbar;
mod autostart;
mod clash;
mod config;
mod dwm;
mod fullscreen;
mod lyrics;
mod media;
mod render;
mod state;
mod sysinfo;
mod sysproxy;
mod tray;

#[cfg(windows)]
fn main() {
    win_main::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WinMacBar is designed for Windows 11 x64.");
}

#[cfg(windows)]
mod win_main {
    use crate::appbar::win::{AppBarEvent, AppBarGeometry, AppBarRegistration, WM_APPBAR_CALLBACK};
    use crate::autostart;
    use crate::clash::{spawn_clash_worker, ClashCommand, ClashController};
    use crate::config::{config_path, AppConfig, SpeedSource};
    use crate::dwm::win::apply_win11_acrylic;
    use crate::fullscreen::win::is_fullscreen_active;
    use crate::media::{spawn_media_worker, MediaCommand, MediaController};
    use crate::render::win::{BarRenderer, D2DContext, PopupAction, PopupRenderer};
    use crate::state::{AppState, HoverZone};
    use crate::sysinfo::spawn_sysinfo_worker;
    use crate::tray::win::{
        show_context_menu, MenuArgs, TrayIcon, CMD_EXIT, CMD_OPEN_CONFIG, CMD_RELOAD_CONFIG,
        CMD_TOGGLE_AUTOSTART, CMD_TOGGLE_QQ_ONLY, CMD_TOGGLE_SPEED_SRC, CMD_TOGGLE_VISIBLE,
        WM_TRAY_ICON,
    };
    use parking_lot::RwLock;
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::Arc;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
        WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, TrackMouseEvent, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_A, VK_CONTROL, VK_LWIN,
        VK_MENU, VK_N, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        IsWindowVisible, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW,
        RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
        TranslateMessage, CS_HREDRAW, CS_VREDRAW, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, MSG,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
        SW_SHOWNORMAL, WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
        WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_WINDOWPOSCHANGED, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const WM_MOUSELEAVE: u32 = 0x02A3;
    const VK_ESCAPE: usize = 0x1B;
    const TIMER_RENDER: usize = 1;
    const TIMER_FULLSCREEN: usize = 2;

    struct SingleInstanceGuard(HANDLE);
    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct UiRuntime {
        state: Arc<RwLock<AppState>>,
        clash_ctrl: ClashController,
        media_ctrl: MediaController,
        d2d: D2DContext,
        bar_hwnd: HWND,
        popup_hwnd: HWND,
        bar_renderer: BarRenderer,
        popup_renderer: PopupRenderer,
        appbar: AppBarRegistration,
        tray: TrayIcon,
        taskbar_created_msg: u32,
        geo: AppBarGeometry,
        popup_hover: Option<(f32, f32)>,
        fast_timer: bool,
        tracking_bar_leave: bool,
        tracking_popup_leave: bool,
    }

    thread_local! {
        static RUNTIME: RefCell<Option<UiRuntime>> = const { RefCell::new(None) };
    }

    /// Runs a short closure with mutable access to `UiRuntime`, safely returning `None`
    /// if a synchronous Win32 re-entrant callback occurs (S01).
    fn with_rt<R>(f: impl FnOnce(&mut UiRuntime) -> R) -> Option<R> {
        RUNTIME.with(|cell| {
            let mut opt = cell.try_borrow_mut().ok()?;
            let rt = opt.as_mut()?;
            Some(f(rt))
        })
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn get_xy(lparam: LPARAM) -> (i32, i32) {
        let x = (lparam.0 & 0xFFFF) as i16 as i32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
        (x, y)
    }

    pub fn run() {
        unsafe {
            // Per-session single-instance guard (L03)
            let mutex_name = to_wide("Local\\WinMacBarSingleInstanceMutex");
            let Ok(h_mutex) = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) else {
                return;
            };
            let _guard = SingleInstanceGuard(h_mutex);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return;
            }

            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

            let cfg = AppConfig::load_or_create();
            let auto_start_enabled = autostart::is_enabled();
            let state = AppState::new(cfg.clone(), auto_start_enabled);

            spawn_sysinfo_worker(state.clone());
            let clash_ctrl = spawn_clash_worker(state.clone());
            let media_ctrl = spawn_media_worker(state.clone());
            // Zero-CPU kernel event trigger for Windows System Proxy changes
            let st_proxy = state.clone();
            crate::sysproxy::watch_changes(move |enabled| {
                st_proxy.write().clash.system_proxy_enabled = enabled;
            });

            let Ok(hmod) = GetModuleHandleW(None) else {
                return;
            };
            let hinstance: HINSTANCE = hmod.into();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

            let bar_class = to_wide("WinMacBarTopClass");
            let popup_class = to_wide("WinMacBarPopupClass");

            let wc_bar = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(bar_wnd_proc),
                hInstance: hinstance,
                hCursor: cursor,
                lpszClassName: PCWSTR(bar_class.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&wc_bar) == 0 {
                return;
            }

            let wc_popup = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(popup_wnd_proc),
                hInstance: hinstance,
                hCursor: cursor,
                lpszClassName: PCWSTR(popup_class.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&wc_popup) == 0 {
                return;
            }

            let title = to_wide("WinMacBar");
            let Ok(bar_hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(bar_class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                1920,
                32,
                None,
                None,
                hinstance,
                None,
            ) else {
                return;
            };

            let popup_title = to_wide("WinMacBar Clash Menu");
            let Ok(popup_hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(popup_class.as_ptr()),
                PCWSTR(popup_title.as_ptr()),
                WS_POPUP,
                0,
                36,
                304,
                360,
                None,
                None,
                hinstance,
                None,
            ) else {
                let _ = DestroyWindow(bar_hwnd);
                return;
            };

            let acrylic_ok = apply_win11_acrylic(bar_hwnd, false);
            let _ = apply_win11_acrylic(popup_hwnd, true);
            state.write().acrylic_supported = acrylic_ok;

            let mut appbar = AppBarRegistration::new(bar_hwnd);
            let geo = appbar.negotiate_top(cfg.bar_height);

            let Ok(d2d) = D2DContext::new() else {
                appbar.unregister();
                let _ = DestroyWindow(popup_hwnd);
                let _ = DestroyWindow(bar_hwnd);
                return;
            };

            let bar_renderer = BarRenderer::new(bar_hwnd, geo.w as u32, geo.h as u32);
            let popup_renderer = PopupRenderer::new(popup_hwnd, 304, 360);
            let tray = TrayIcon::new(bar_hwnd);

            let tb_msg_name = to_wide("TaskbarCreated");
            let taskbar_created_msg = RegisterWindowMessageW(PCWSTR(tb_msg_name.as_ptr()));

            RUNTIME.with(|cell| {
                *cell.borrow_mut() = Some(UiRuntime {
                    state,
                    clash_ctrl,
                    media_ctrl,
                    d2d,
                    bar_hwnd,
                    popup_hwnd,
                    bar_renderer,
                    popup_renderer,
                    appbar,
                    tray,
                    taskbar_created_msg,
                    geo,
                    popup_hover: None,
                    fast_timer: false,
                    tracking_bar_leave: false,
                    tracking_popup_leave: false,
                });
            });

            // Position and show OUTSIDE any RefCell borrow (S01)
            let _ = SetWindowPos(
                bar_hwnd,
                HWND_TOPMOST,
                geo.x,
                geo.y,
                geo.w,
                geo.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(bar_hwnd, SW_SHOWNOACTIVATE);
            SetTimer(bar_hwnd, TIMER_RENDER, 1000, None);
            SetTimer(bar_hwnd, TIMER_FULLSCREEN, 500, None);

            // Standard Win32 message loop checking > 0 (handles -1 error properly — M04)
            let mut msg = MSG::default();
            loop {
                let ret = GetMessageW(&mut msg, None, 0, 0).0;
                if ret <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Cleanly unregister AppBar & TrayIcon on normal exit (S05)
            RUNTIME.with(|cell| {
                *cell.borrow_mut() = None;
            });
            let _ = DestroyWindow(popup_hwnd);
            let _ = DestroyWindow(bar_hwnd);
        }
    }

    // ----------------- Re-entrancy-safe UI Actions (ALL Win32 calls outside RefCell borrow — S01) -----------------

    fn sync_bar_visibility_and_position(renegotiate: bool, reset_appbar: bool) {
        let plan = with_rt(|rt| {
            let user_hidden = rt.state.read().user_hidden;
            if reset_appbar {
                rt.appbar.reset_after_explorer_restart();
                // Clear stale shell_fullscreen BEFORE computing should_show (P0-03)
                rt.state.write().shell_fullscreen = false;
            }
            if user_hidden {
                rt.appbar.unregister();
                rt.state.write().shell_fullscreen = false;
            } else if renegotiate {
                let h = rt.state.read().config.bar_height;
                rt.geo = rt.appbar.negotiate_top(h);
                rt.bar_renderer
                    .resize(rt.geo.w as u32, rt.geo.h as u32, rt.geo.dpi);
            }
            let should_show = rt.state.read().should_bar_be_visible();
            let prev_hidden = rt.state.read().bar_currently_hidden;
            rt.state.write().bar_currently_hidden = !should_show;
            (
                rt.bar_hwnd,
                rt.popup_hwnd,
                rt.geo,
                should_show,
                prev_hidden,
            )
        });

        let Some((bar_hwnd, popup_hwnd, geo, should_show, prev_hidden)) = plan else {
            return;
        };

        unsafe {
            if !should_show {
                // Hide popup and drop bar Z-order to bottom + hide (M11)
                let _ = with_rt(|rt| rt.state.write().clash_popup_open = false);
                let _ = ShowWindow(popup_hwnd, SW_HIDE);
                let _ = SetWindowPos(
                    bar_hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                let _ = ShowWindow(bar_hwnd, SW_HIDE);
            } else if renegotiate || prev_hidden {
                let _ = SetWindowPos(
                    bar_hwnd,
                    HWND_TOPMOST,
                    geo.x,
                    geo.y,
                    geo.w,
                    geo.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = InvalidateRect(bar_hwnd, None, false);
            }
        }
    }

    fn toggle_clash_popup_safe() {
        // Phase 1: short borrow to compute geometry & toggle state (S01, S03, M08)
        let plan = with_rt(|rt| {
            let mut st = rt.state.write();
            if !st.clash.connected {
                st.clash_popup_open = false;
                return (rt.bar_hwnd, rt.popup_hwnd, None, None);
            }
            st.clash_popup_open = !st.clash_popup_open;
            if !st.clash_popup_open {
                return (rt.bar_hwnd, rt.popup_hwnd, None, None);
            }
            st.node_scroll_offset = 0;

            let dpi = rt.geo.dpi.max(96);
            let scale = dpi as f32 / 96.0;
            let margin = (8.0 * scale).round() as i32;

            // Clamp width safely so clamp(min_x, max_x) can NEVER panic (S03)
            let desired_w = (304.0 * scale).round() as i32;
            let max_w = (rt.geo.w - margin * 2).max(160);
            let phys_w = desired_w.min(max_w);

            // Dynamically fit visible node rows inside screen work area height (M08)
            let y = rt.geo.y + rt.geo.h + (4.0 * scale).round() as i32;
            let avail_h_phys = (rt.geo.work_bottom - y - margin).max(180);
            let avail_h_dip = (avail_h_phys as f32 / scale).floor() as i32;
            let max_rows_fit = ((avail_h_dip - 260) / 27).clamp(1, 8) as usize;
            st.popup_max_rows = max_rows_fit;

            let node_rows = st.clash.nodes.len().clamp(1, max_rows_fit) as i32;
            let logical_h = 258 + node_rows * 27;
            let phys_h = ((logical_h as f32) * scale).round().min(avail_h_phys as f32) as i32;

            let clash_right = st.hit_zones.clash.right;
            let anchor_x = rt.geo.x + ((clash_right * scale).round() as i32) - phys_w;
            let min_x = rt.geo.x + margin;
            let max_x = (rt.geo.x + rt.geo.w - phys_w - margin).max(min_x);
            let x = anchor_x.clamp(min_x, max_x);

            rt.popup_renderer.resize(phys_w as u32, phys_h as u32, dpi);
            (
                rt.bar_hwnd,
                rt.popup_hwnd,
                Some((x, y, phys_w, phys_h)),
                Some(rt.clash_ctrl.clone()),
            )
        });

        // Phase 2: Win32 window ops OUTSIDE RefCell borrow!
        let Some((bar_hwnd, popup_hwnd, open_rect, clash_ctrl)) = plan else {
            return;
        };
        unsafe {
            if let Some((x, y, w, h)) = open_rect {
                let _ = SetWindowPos(
                    popup_hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_SHOWWINDOW,
                );
                let _ = SetForegroundWindow(popup_hwnd);
                let _ = InvalidateRect(popup_hwnd, None, false);
                if let Some(ctrl) = clash_ctrl {
                    ctrl.send(ClashCommand::RefreshNow);
                }
            } else {
                let _ = ShowWindow(popup_hwnd, SW_HIDE);
            }
            let _ = InvalidateRect(bar_hwnd, None, false);
        }
    }

    fn hide_clash_popup_safe() {
        let info = with_rt(|rt| {
            let was_open = rt.state.read().clash_popup_open;
            rt.state.write().clash_popup_open = false;
            (rt.bar_hwnd, rt.popup_hwnd, was_open, rt.clash_ctrl.clone())
        });
        if let Some((bar_hwnd, popup_hwnd, was_open, clash_ctrl)) = info {
            if was_open {
                let enabled = crate::sysproxy::is_enabled();
                let _ = with_rt(|rt| rt.state.write().clash.system_proxy_enabled = enabled);
                clash_ctrl.send(ClashCommand::RefreshNow);
            }
            unsafe {
                if IsWindowVisible(popup_hwnd).as_bool() {
                    let _ = ShowWindow(popup_hwnd, SW_HIDE);
                    let _ = InvalidateRect(bar_hwnd, None, false);
                }
            }
        }
    }

    fn show_and_handle_context_menu_safe(at_pos: Option<(i32, i32)>, align_top: bool) {
        // Phase 1: extract menu args in a short borrow
        let info = with_rt(|rt| {
            let st = rt.state.read();
            (
                rt.bar_hwnd,
                MenuArgs {
                    auto_start: st.auto_start_enabled,
                    bar_visible: !st.user_hidden,
                    qq_only: st.config.qq_music_only,
                    speed_is_clash: st.config.speed_source == SpeedSource::Clash,
                    at_pos,
                    align_top,
                },
            )
        });
        let Some((hwnd, args)) = info else {
            return;
        };

        // Phase 2: TrackPopupMenu runs completely OUTSIDE any RefCell borrow (S01!)
        let cmd = show_context_menu(hwnd, &args);
        if cmd == 0 {
            return;
        }

        // Phase 3: dispatch command cleanly
        match cmd {
            CMD_TOGGLE_AUTOSTART => {
                let next = with_rt(|rt| !rt.state.read().auto_start_enabled).unwrap_or(false);
                if autostart::set_enabled(next) {
                    let verified = autostart::is_enabled();
                    let _ = with_rt(|rt| rt.state.write().auto_start_enabled = verified);
                }
            }
            CMD_TOGGLE_VISIBLE => {
                let _ = with_rt(|rt| {
                    let mut st = rt.state.write();
                    st.user_hidden = !st.user_hidden;
                });
                sync_bar_visibility_and_position(true, false);
            }
            CMD_TOGGLE_QQ_ONLY => {
                let _ = with_rt(|rt| {
                    let mut st = rt.state.write();
                    st.config.qq_music_only = !st.config.qq_music_only;
                    let _ = st.config.save();
                });
            }
            CMD_TOGGLE_SPEED_SRC => {
                let _ = with_rt(|rt| {
                    let mut st = rt.state.write();
                    st.config.speed_source = match st.config.speed_source {
                        SpeedSource::Clash => SpeedSource::System,
                        SpeedSource::System => SpeedSource::Clash,
                    };
                    let _ = st.config.save();
                });
            }
            CMD_OPEN_CONFIG => {
                // Only create file if missing — NEVER overwrite existing user config (S04)
                let _ = with_rt(|rt| rt.state.read().config.ensure_file_exists());
                let p = config_path();
                let verb = to_wide("open");
                let file = to_wide(&p.to_string_lossy());
                unsafe {
                    ShellExecuteW(
                        None,
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(file.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            CMD_RELOAD_CONFIG => {
                // Keep previous valid config if JSON has syntax errors (S04)
                if let Some(new_cfg) = AppConfig::try_reload() {
                    let clash_ctrl = with_rt(|rt| {
                        let mut st = rt.state.write();
                        st.config = new_cfg;
                        st.config_generation = st.config_generation.wrapping_add(1);
                        rt.clash_ctrl.clone()
                    });
                    if let Some(ctrl) = clash_ctrl {
                        ctrl.send(ClashCommand::RefreshNow);
                    }
                    sync_bar_visibility_and_position(true, false);
                }
            }
            CMD_EXIT => unsafe {
                PostQuitMessage(0);
            },
            _ => {}
        }
    }

    fn open_win11_network_flyout() {
        let verb = to_wide("open");
        let uri = to_wide("ms-availablenetworks:");
        unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(uri.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    fn send_win_chord(vk: VIRTUAL_KEY) {
        unsafe {
            // Skip synthetic chord if user is physically holding any modifier key (P1-04)
            let modifiers = [VK_LWIN, VK_RWIN, VK_CONTROL, VK_SHIFT, VK_MENU];
            for m in modifiers {
                if (GetAsyncKeyState(m.0 as i32) as u16 & 0x8000) != 0 {
                    return;
                }
            }

            let make_key = |code: VIRTUAL_KEY, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: code,
                        dwFlags: if up {
                            KEYEVENTF_KEYUP
                        } else {
                            Default::default()
                        },
                        ..Default::default()
                    },
                },
            };
            let inputs = [
                make_key(VK_LWIN, false),
                make_key(vk, false),
                make_key(vk, true),
                make_key(VK_LWIN, true),
            ];
            let sz = std::mem::size_of::<INPUT>() as i32;
            let sent = SendInput(&inputs, sz);
            // Compensate key-up if partial injection occurred so Win key never sticks (P1-04)
            if sent > 0 && sent < 4 {
                let mut fix = Vec::new();
                if sent >= 2 && sent < 3 {
                    fix.push(make_key(vk, true));
                }
                fix.push(make_key(VK_LWIN, true));
                let _ = SendInput(&fix, sz);
            }
        }
    }

    fn open_win11_control_center() {
        // Trigger native Windows 11 Quick Settings / Control Center via Win+A
        send_win_chord(VK_A);
    }

    fn open_win11_calendar_flyout() {
        // Trigger native Windows 11 Notification Center & Calendar via Win+N
        send_win_chord(VK_N);
    }

    fn launch_clash_verge() {
        let candidates = [
            std::env::var("LOCALAPPDATA")
                .map(|d| format!(r"{}\Programs\Clash Verge\clash-verge.exe", d))
                .ok(),
            Some(r"C:\Program Files\Clash Verge\clash-verge.exe".to_string()),
        ];
        for cand in candidates.into_iter().flatten() {
            if std::path::Path::new(&cand).exists() {
                let verb = to_wide("open");
                let file = to_wide(&cand);
                unsafe {
                    ShellExecuteW(
                        None,
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(file.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
                return;
            }
        }
    }

    // ----------------- Bar Window Procedure -----------------

    unsafe extern "system" fn bar_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let tb_msg = with_rt(|rt| rt.taskbar_created_msg).unwrap_or(0);
        if tb_msg != 0 && msg == tb_msg {
            let _ = with_rt(|rt| rt.tray.add());
            sync_bar_visibility_and_position(true, true);
            return LRESULT(0);
        }

        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = with_rt(|rt| {
                    let mut st = rt.state.write();
                    rt.bar_renderer.render(&rt.d2d, &mut st);
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                let dpi = GetDpiForWindow(hwnd).max(96);
                let _ = with_rt(|rt| rt.bar_renderer.resize(w, h, dpi));
                LRESULT(0)
            }
            WM_ACTIVATE => {
                let _ = with_rt(|rt| rt.appbar.notify_activate());
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_WINDOWPOSCHANGED => {
                let _ = with_rt(|rt| rt.appbar.notify_window_pos_changed());
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                sync_bar_visibility_and_position(true, false);
                LRESULT(0)
            }
            WM_APPBAR_CALLBACK => {
                if let Some(ev) = AppBarRegistration::parse_callback(wparam.0, lparam) {
                    match ev {
                        AppBarEvent::Fullscreen(is_fs) => {
                            let _ = with_rt(|rt| rt.state.write().shell_fullscreen = is_fs);
                            sync_bar_visibility_and_position(false, false);
                        }
                        AppBarEvent::PosChanged => {
                            sync_bar_visibility_and_position(true, false);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_RENDER {
                    let info = with_rt(|rt| {
                        let st = rt.state.read();
                        let need_fast = !st.bar_currently_hidden
                            && st.media.visible
                            && st.media.is_playing
                            && !st.media.lyrics.is_empty();
                        let timer_changed = need_fast != rt.fast_timer;
                        if timer_changed {
                            rt.fast_timer = need_fast;
                        }
                        (
                            timer_changed,
                            need_fast,
                            !st.bar_currently_hidden,
                            st.clash.connected,
                            st.clash_popup_open,
                            rt.popup_hwnd,
                        )
                    });
                    if let Some((
                        timer_changed,
                        need_fast,
                        visible,
                        clash_conn,
                        popup_open,
                        popup_hwnd,
                    )) = info
                    {
                        if timer_changed {
                            let _ = KillTimer(hwnd, TIMER_RENDER);
                            // 65ms (~15 FPS) only while QQ Music lyrics are actively playing; 1000ms (1 FPS) otherwise (Top 1)
                            SetTimer(hwnd, TIMER_RENDER, if need_fast { 65 } else { 1000 }, None);
                        }
                        // Auto-close orphaned popup if Clash disconnected (M25)
                        if !clash_conn && IsWindowVisible(popup_hwnd).as_bool() {
                            hide_clash_popup_safe();
                        }
                        if visible {
                            let _ = InvalidateRect(hwnd, None, false);
                            // Only repaint popup on slow cadence (never at 15 FPS just because lyrics are playing — Top 1)
                            if popup_open && clash_conn && !need_fast {
                                let _ = InvalidateRect(popup_hwnd, None, false);
                            }
                        }
                    }
                } else if wparam.0 == TIMER_FULLSCREEN {
                    let check_args = with_rt(|rt| {
                        let st = rt.state.read();
                        (
                            st.config.auto_hide_fullscreen && !st.user_hidden,
                            rt.bar_hwnd,
                            rt.popup_hwnd,
                        )
                    });
                    if let Some((should_check, bar_hwnd, popup_hwnd)) = check_args {
                        if should_check {
                            let fs = is_fullscreen_active(bar_hwnd, popup_hwnd);
                            let changed = with_rt(|rt| {
                                let mut st = rt.state.write();
                                let prev_poll = st.poll_fullscreen;
                                let prev_shell = st.shell_fullscreen;
                                st.poll_fullscreen = fs;
                                // Self-heal stale shell_fullscreen if polling confirms primary monitor is NOT fullscreen (P0-03)
                                if !fs && prev_shell {
                                    st.shell_fullscreen = false;
                                }
                                prev_poll != fs || (prev_shell != st.shell_fullscreen)
                            })
                            .unwrap_or(false);
                            if changed {
                                sync_bar_visibility_and_position(false, false);
                            }
                        }
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (px, py) = get_xy(lparam);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let lx = px as f32 * 96.0 / dpi;
                let ly = py as f32 * 96.0 / dpi;

                let (need_track, changed) = with_rt(|rt| {
                    let nt = !rt.tracking_bar_leave;
                    rt.tracking_bar_leave = true;
                    let new_hover = {
                        let st = rt.state.read();
                        if st.hit_zones.logo.contains(lx, ly) {
                            HoverZone::Logo
                        } else if st.hit_zones.media_prev.contains(lx, ly) {
                            HoverZone::MediaPrev
                        } else if st.hit_zones.media_play_pause.contains(lx, ly) {
                            HoverZone::MediaPlayPause
                        } else if st.hit_zones.media_next.contains(lx, ly) {
                            HoverZone::MediaNext
                        } else if st.hit_zones.lyrics.contains(lx, ly) {
                            HoverZone::Lyrics
                        } else if st.hit_zones.clash.contains(lx, ly) {
                            HoverZone::Clash
                        } else if st.hit_zones.wifi.contains(lx, ly) {
                            HoverZone::Wifi
                        } else if st.hit_zones.control_center.contains(lx, ly) {
                            HoverZone::ControlCenter
                        } else if st.hit_zones.clock.contains(lx, ly) {
                            HoverZone::Clock
                        } else {
                            HoverZone::None
                        }
                    };
                    let ch = rt.state.read().hover != new_hover;
                    if ch {
                        rt.state.write().hover = new_hover;
                    }
                    (nt, ch)
                })
                .unwrap_or((false, false));

                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                if changed {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let changed = with_rt(|rt| {
                    rt.tracking_bar_leave = false;
                    let ch = rt.state.read().hover != HoverZone::None;
                    if ch {
                        rt.state.write().hover = HoverZone::None;
                    }
                    ch
                })
                .unwrap_or(false);
                if changed {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (px, py) = get_xy(lparam);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let lx = px as f32 * 96.0 / dpi;
                let ly = py as f32 * 96.0 / dpi;

                let hit = with_rt(|rt| {
                    let zones = rt.state.read().hit_zones.clone();
                    let scale = rt.geo.dpi.max(96) as f32 / 96.0;
                    let menu_pos = (
                        rt.geo.x + (8.0 * scale).round() as i32,
                        rt.geo.y + rt.geo.h + (2.0 * scale).round() as i32,
                    );
                    (zones, menu_pos, rt.media_ctrl.clone())
                });

                if let Some((zones, menu_pos, media_ctrl)) = hit {
                    if zones.clash.contains(lx, ly) {
                        toggle_clash_popup_safe();
                    } else if zones.media_prev.contains(lx, ly) {
                        media_ctrl.send(MediaCommand::PrevTrack);
                    } else if zones.media_next.contains(lx, ly) {
                        media_ctrl.send(MediaCommand::NextTrack);
                    } else if zones.media_play_pause.contains(lx, ly) {
                        media_ctrl.send(MediaCommand::TogglePlayPause);
                    } else if zones.lyrics.contains(lx, ly) {
                        // In hover control mode, ignore clicks on gaps between buttons to avoid mis-clicks (P1-05)
                    } else if zones.wifi.contains(lx, ly) {
                        hide_clash_popup_safe();
                        open_win11_network_flyout();
                    } else if zones.control_center.contains(lx, ly) {
                        hide_clash_popup_safe();
                        open_win11_control_center();
                    } else if zones.clock.contains(lx, ly) {
                        hide_clash_popup_safe();
                        open_win11_calendar_flyout();
                    } else if zones.logo.contains(lx, ly) {
                        hide_clash_popup_safe();
                        show_and_handle_context_menu_safe(Some(menu_pos), true);
                    } else {
                        hide_clash_popup_safe();
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (px, py) = get_xy(lparam);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let lx = px as f32 * 96.0 / dpi;
                let ly = py as f32 * 96.0 / dpi;

                let hit = with_rt(|rt| {
                    (
                        rt.state.read().hit_zones.lyrics.contains(lx, ly),
                        rt.media_ctrl.clone(),
                    )
                });
                if let Some((on_lyrics, media_ctrl)) = hit {
                    if on_lyrics {
                        media_ctrl.send(MediaCommand::NextTrack);
                    } else {
                        show_and_handle_context_menu_safe(None, true);
                    }
                }
                LRESULT(0)
            }
            WM_TRAY_ICON => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                    show_and_handle_context_menu_safe(None, false);
                }
                LRESULT(0)
            }
            // Graceful shutdown handler (called by installer/uninstaller WM_CLOSE — S05)
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    // ----------------- Clash Popup Window Procedure -----------------

    unsafe extern "system" fn popup_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = with_rt(|rt| {
                    let st = rt.state.read();
                    rt.popup_renderer.render(&rt.d2d, &st, rt.popup_hover);
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                let dpi = GetDpiForWindow(hwnd).max(96);
                let _ = with_rt(|rt| rt.popup_renderer.resize(w, h, dpi));
                LRESULT(0)
            }
            WM_DPICHANGED => {
                // Close cleanly on DPI switch; next click recalculates exact geometry (M07)
                hide_clash_popup_safe();
                LRESULT(0)
            }
            // Alt+F4 or Esc hides popup instead of destroying its HWND (M05)
            WM_CLOSE => {
                hide_clash_popup_safe();
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wparam.0 == VK_ESCAPE {
                    hide_clash_popup_safe();
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) == 0 {
                    hide_clash_popup_safe();
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (px, py) = get_xy(lparam);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let need_track = with_rt(|rt| {
                    let nt = !rt.tracking_popup_leave;
                    rt.tracking_popup_leave = true;
                    rt.popup_hover = Some((px as f32 * 96.0 / dpi, py as f32 * 96.0 / dpi));
                    nt
                })
                .unwrap_or(false);
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let _ = with_rt(|rt| {
                    rt.tracking_popup_leave = false;
                    rt.popup_hover = None;
                });
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let _ = with_rt(|rt| {
                    let mut st = rt.state.write();
                    let max_rows = st.popup_max_rows.max(1);
                    let max_off = st.clash.nodes.len().saturating_sub(max_rows);
                    if delta < 0 {
                        st.node_scroll_offset = (st.node_scroll_offset + 2).min(max_off);
                    } else {
                        st.node_scroll_offset = st.node_scroll_offset.saturating_sub(2);
                    }
                });
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (px, py) = get_xy(lparam);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let lx = px as f32 * 96.0 / dpi;
                let ly = py as f32 * 96.0 / dpi;

                let clicked = with_rt(|rt| {
                    let act = rt
                        .popup_renderer
                        .hits
                        .iter()
                        .find(|h| h.rect.contains(lx, ly))
                        .map(|h| h.action.clone());
                    (act, rt.bar_hwnd, rt.clash_ctrl.clone())
                });

                if let Some((Some(action), bar_hwnd, clash_ctrl)) = clicked {
                    match action {
                        PopupAction::OpenClashVerge => {
                            hide_clash_popup_safe();
                            launch_clash_verge();
                        }
                        PopupAction::ToggleSystemProxy => {
                            let target = with_rt(|rt| {
                                let mut st = rt.state.write();
                                let next = !st.clash.system_proxy_enabled;
                                st.clash.system_proxy_enabled = next;
                                next
                            });
                            if let Some(next) = target {
                                clash_ctrl.send(ClashCommand::SetSystemProxy(next));
                            }
                        }
                        PopupAction::SwitchMode(mode) => {
                            let _ = with_rt(|rt| rt.state.write().clash.mode = mode.clone());
                            clash_ctrl.send(ClashCommand::SwitchMode(mode));
                        }
                        PopupAction::SwitchNode { group, node } => {
                            let _ = with_rt(|rt| {
                                rt.state.write().clash.current_node = node.clone();
                            });
                            clash_ctrl.send(ClashCommand::SwitchNode { group, node });
                        }
                        PopupAction::TestDelays => {
                            clash_ctrl.send(ClashCommand::TestAllDelays);
                        }
                        PopupAction::ToggleSpeedSource => {
                            let _ = with_rt(|rt| {
                                let mut st = rt.state.write();
                                st.config.speed_source = match st.config.speed_source {
                                    SpeedSource::Clash => SpeedSource::System,
                                    SpeedSource::System => SpeedSource::Clash,
                                };
                                let _ = st.config.save();
                            });
                        }
                        PopupAction::Refresh => {
                            clash_ctrl.send(ClashCommand::RefreshNow);
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    let _ = InvalidateRect(bar_hwnd, None, false);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
