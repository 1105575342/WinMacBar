#[cfg(windows)]
pub mod win {
    use crate::config::SpeedSource;
    use crate::state::{format_speed_compact, AppState, HitZones, HoverZone, RectF};
    use chrono::{Datelike, Local, Timelike, Weekday};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
        D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
        D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
        D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
        D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
        DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
        DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    fn make_text_format(
        dwrite: &IDWriteFactory,
        family: &str,
        size: f32,
        weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
        align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    ) -> windows::core::Result<IDWriteTextFormat> {
        unsafe {
            let fam = to_wide(family);
            let loc = to_wide("zh-CN");
            let fmt = dwrite.CreateTextFormat(
                PCWSTR(fam.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(loc.as_ptr()),
            )?;
            let _ = fmt.SetTextAlignment(align);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trimming, None);
            Ok(fmt)
        }
    }

    pub struct D2DContext {
        pub factory: ID2D1Factory,
        pub dwrite: IDWriteFactory,
        pub fmt_app: IDWriteTextFormat,
        pub fmt_pill: IDWriteTextFormat,
        pub fmt_lyric: IDWriteTextFormat,
        pub fmt_speed: IDWriteTextFormat,
        pub fmt_clock: IDWriteTextFormat,
        pub fmt_popup_item: IDWriteTextFormat,
        pub fmt_popup_bold: IDWriteTextFormat,
        pub fmt_popup_small: IDWriteTextFormat,
        pub fmt_popup_right: IDWriteTextFormat,
        pub fmt_popup_center: IDWriteTextFormat,
    }

    impl D2DContext {
        pub fn new() -> windows::core::Result<Self> {
            unsafe {
                let factory: ID2D1Factory =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

                let font = "Microsoft YaHei UI";
                let fmt_app = make_text_format(
                    &dwrite,
                    font,
                    12.5,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let fmt_pill = make_text_format(
                    &dwrite,
                    font,
                    11.0,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?;
                let fmt_lyric = make_text_format(
                    &dwrite,
                    font,
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let fmt_speed = make_text_format(
                    &dwrite,
                    "Consolas",
                    9.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?;
                let fmt_clock = make_text_format(
                    &dwrite,
                    font,
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?;
                let fmt_popup_item = make_text_format(
                    &dwrite,
                    font,
                    12.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let fmt_popup_bold = make_text_format(
                    &dwrite,
                    font,
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let fmt_popup_small = make_text_format(
                    &dwrite,
                    font,
                    11.0,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?;
                let fmt_popup_right = make_text_format(
                    &dwrite,
                    "Consolas",
                    11.0,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?;
                let fmt_popup_center = make_text_format(
                    &dwrite,
                    font,
                    11.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?;

                Ok(Self {
                    factory,
                    dwrite,
                    fmt_app,
                    fmt_pill,
                    fmt_lyric,
                    fmt_speed,
                    fmt_clock,
                    fmt_popup_item,
                    fmt_popup_bold,
                    fmt_popup_small,
                    fmt_popup_right,
                    fmt_popup_center,
                })
            }
        }

        /// Creates a per-window HwndRenderTarget and explicitly syncs its DPI to `GetDpiForWindow` (M06).
        pub fn create_target(
            &self,
            hwnd: HWND,
            width: u32,
            height: u32,
        ) -> windows::core::Result<ID2D1HwndRenderTarget> {
            unsafe {
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                };
                let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: D2D_SIZE_U {
                        width: width.max(1),
                        height: height.max(1),
                    },
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                };
                let rt = self.factory.CreateHwndRenderTarget(&rt_props, &hwnd_props)?;
                rt.SetDpi(dpi, dpi);
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                Ok(rt)
            }
        }

        pub fn measure_text_width(&self, text: &str, fmt: &IDWriteTextFormat, max_w: f32) -> f32 {
            unsafe {
                let w: Vec<u16> = OsStr::new(text).encode_wide().collect();
                if w.is_empty() {
                    return 0.0;
                }
                if let Ok(layout) = self.dwrite.CreateTextLayout(&w, fmt, max_w, 40.0) {
                    let mut metrics = Default::default();
                    if layout.GetMetrics(&mut metrics).is_ok() {
                        return metrics.widthIncludingTrailingWhitespace;
                    }
                }
                (text.chars().count() as f32) * 8.0
            }
        }
    }

    struct BarBrushes {
        white: ID2D1SolidColorBrush,
        white_soft: ID2D1SolidColorBrush,
        pill_bg: ID2D1SolidColorBrush,
        hover_bg: ID2D1SolidColorBrush,
        emerald: ID2D1SolidColorBrush,
        accent_pink: ID2D1SolidColorBrush,
        hairline: ID2D1SolidColorBrush,
        fox_active: ID2D1SolidColorBrush,
        fox_inactive: ID2D1SolidColorBrush,
    }

    impl BarBrushes {
        unsafe fn create(rt: &ID2D1HwndRenderTarget) -> windows::core::Result<Self> {
            Ok(Self {
                white: rt.CreateSolidColorBrush(&rgba(248, 250, 252, 0.96), None)?,
                white_soft: rt.CreateSolidColorBrush(&rgba(226, 232, 240, 0.72), None)?,
                pill_bg: rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.10), None)?,
                hover_bg: rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.20), None)?,
                emerald: rt.CreateSolidColorBrush(&rgba(52, 211, 153, 1.0), None)?,
                accent_pink: rt.CreateSolidColorBrush(&rgba(244, 114, 182, 0.85), None)?,
                hairline: rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.12), None)?,
                fox_active: rt.CreateSolidColorBrush(&rgba(249, 115, 22, 1.0), None)?,
                fox_inactive: rt.CreateSolidColorBrush(&rgba(148, 163, 184, 0.72), None)?,
            })
        }
    }

    pub struct BarRenderer {
        rt: Option<ID2D1HwndRenderTarget>,
        brushes: Option<BarBrushes>,
        hwnd: HWND,
        width: u32,
        height: u32,
    }

    impl BarRenderer {
        pub fn new(hwnd: HWND, width: u32, height: u32) -> Self {
            Self {
                rt: None,
                brushes: None,
                hwnd,
                width: width.max(1),
                height: height.max(1),
            }
        }

        pub fn resize(&mut self, width: u32, height: u32, dpi: u32) {
            self.width = width.max(1);
            self.height = height.max(1);
            if let Some(ref rt) = self.rt {
                unsafe {
                    let d = dpi.max(96) as f32;
                    rt.SetDpi(d, d);
                    if rt
                        .Resize(&D2D_SIZE_U {
                            width: self.width,
                            height: self.height,
                        })
                        .is_err()
                    {
                        self.rt = None;
                        self.brushes = None;
                    }
                }
            }
        }

        pub fn render(&mut self, ctx: &D2DContext, state: &mut AppState) {
            if self.rt.is_none() {
                if let Ok(rt) = ctx.create_target(self.hwnd, self.width, self.height) {
                    let br = unsafe { BarBrushes::create(&rt).ok() };
                    if br.is_some() {
                        self.rt = Some(rt);
                        self.brushes = br;
                    }
                }
            }
            let (Some(ref rt), Some(ref br)) = (&self.rt, &self.brushes) else {
                return;
            };

            unsafe {
                let size = rt.GetSize();
                let w = size.width;
                let h = size.height;

                rt.BeginDraw();

                // Semi-transparent glass tint over Acrylic, or crisp opaque dark fallback if Acrylic unavailable (M01)
                let bg_a = if state.acrylic_supported {
                    (state.config.bg_alpha as f32 / 255.0).clamp(0.25, 0.94)
                } else {
                    0.96
                };
                rt.Clear(Some(&rgba(18, 20, 28, bg_a)));

                let white = br.white.clone();
                let white_soft = br.white_soft.clone();
                let pill_bg = br.pill_bg.clone();
                let hover_bg = br.hover_bg.clone();
                let emerald = br.emerald.clone();
                let accent_pink = br.accent_pink.clone();
                let hairline = br.hairline.clone();

                // Bottom hairline border
                rt.DrawLine(
                    D2D_POINT_2F { x: 0.0, y: h - 0.5 },
                    D2D_POINT_2F { x: w, y: h - 0.5 },
                    &hairline,
                    1.0,
                    None,
                );

                let mut zones = HitZones::default();
                let cy = h * 0.5;

                // ---------------- LEFT ZONE ----------------
                let mut lx = 10.0_f32;

                // 1. macOS-style corner logo button
                let logo_rect = D2D_RECT_F {
                    left: lx,
                    top: 4.0,
                    right: lx + 26.0,
                    bottom: h - 4.0,
                };
                if state.hover == HoverZone::Logo {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: logo_rect,
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &hover_bg,
                    );
                }
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: lx + 13.0,
                            y: cy,
                        },
                        radiusX: 5.5,
                        radiusY: 5.5,
                    },
                    &white,
                );
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: lx + 15.2,
                            y: cy - 2.0,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &pill_bg,
                );
                zones.logo = RectF {
                    left: logo_rect.left,
                    top: logo_rect.top,
                    right: logo_rect.right,
                    bottom: logo_rect.bottom,
                };
                lx += 34.0;

                // 2. Active foreground app name (hidden on ultra-narrow screens to prevent overlap — M09)
                if state.config.show_active_app && w >= 540.0 {
                    let app_name = if state.system.active_app.is_empty() {
                        "桌面"
                    } else {
                        state.system.active_app.as_str()
                    };
                    let max_app_w = if w < 720.0 { 90.0 } else { 140.0 };
                    let app_w = ctx
                        .measure_text_width(app_name, &ctx.fmt_app, max_app_w)
                        .min(max_app_w);
                    draw_text(
                        rt,
                        app_name,
                        &ctx.fmt_app,
                        D2D_RECT_F {
                            left: lx,
                            top: 0.0,
                            right: lx + app_w + 6.0,
                            bottom: h,
                        },
                        &white,
                    );
                    lx += app_w + 16.0;
                }

                // 3. CPU & Memory compact pills (hidden on narrow/high-DPI screens — M09)
                if state.config.show_cpu_mem && w >= 760.0 {
                    let cpu_txt = format!("CPU {:2.0}%", state.system.cpu_pct);
                    let cpu_w = 64.0_f32;
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: lx,
                                top: 5.0,
                                right: lx + cpu_w,
                                bottom: h - 5.0,
                            },
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &pill_bg,
                    );
                    draw_text(
                        rt,
                        &cpu_txt,
                        &ctx.fmt_pill,
                        D2D_RECT_F {
                            left: lx,
                            top: 0.0,
                            right: lx + cpu_w,
                            bottom: h,
                        },
                        &white_soft,
                    );
                    lx += cpu_w + 6.0;

                    let mem_txt = format!("RAM {}%", state.system.mem_pct);
                    let mem_w = 66.0_f32;
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: lx,
                                top: 5.0,
                                right: lx + mem_w,
                                bottom: h - 5.0,
                            },
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &pill_bg,
                    );
                    draw_text(
                        rt,
                        &mem_txt,
                        &ctx.fmt_pill,
                        D2D_RECT_F {
                            left: lx,
                            top: 0.0,
                            right: lx + mem_w,
                            bottom: h,
                        },
                        &white_soft,
                    );
                    lx += mem_w + 10.0;
                }

                // ---------------- RIGHT ZONE (laid out right-to-left) ----------------
                let mut rx = w - 12.0;

                // 1. Date & Time ("12月30日 周三 15:33")
                let clock_str = format_chinese_clock();
                let clock_w = ctx
                    .measure_text_width(&clock_str, &ctx.fmt_clock, 180.0)
                    .max(118.0);
                let clock_rect = D2D_RECT_F {
                    left: rx - clock_w - 8.0,
                    top: 3.0,
                    right: rx + 2.0,
                    bottom: h - 3.0,
                };
                if state.hover == HoverZone::Clock {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: clock_rect,
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &hover_bg,
                    );
                }
                draw_text(
                    rt,
                    &clock_str,
                    &ctx.fmt_clock,
                    D2D_RECT_F {
                        left: rx - clock_w - 4.0,
                        top: 0.0,
                        right: rx - 2.0,
                        bottom: h,
                    },
                    &white,
                );
                zones.clock = RectF {
                    left: clock_rect.left,
                    top: clock_rect.top,
                    right: clock_rect.right,
                    bottom: clock_rect.bottom,
                };
                rx -= clock_w + 16.0;

                // 2. Control Center icon (between Wi-Fi and Clock — opens Win11 Quick Settings Win+A)
                if rx - 28.0 > lx {
                    let cc_rect = D2D_RECT_F {
                        left: rx - 24.0,
                        top: 3.0,
                        right: rx + 2.0,
                        bottom: h - 3.0,
                    };
                    if state.hover == HoverZone::ControlCenter {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: cc_rect,
                                radiusX: 6.0,
                                radiusY: 6.0,
                            },
                            &hover_bg,
                        );
                    }
                    draw_control_center_icon(rt, rx - 11.0, cy, &white);
                    zones.control_center = RectF {
                        left: cc_rect.left,
                        top: cc_rect.top,
                        right: cc_rect.right,
                        bottom: cc_rect.bottom,
                    };
                    rx -= 30.0;
                }

                // 3. Battery pill (only on laptops with battery)
                if state.config.show_battery && state.system.has_battery && rx - 52.0 > lx {
                    let bat_w = 42.0_f32;
                    let bat_rect = D2D_RECT_F {
                        left: rx - bat_w,
                        top: 6.0,
                        right: rx,
                        bottom: h - 6.0,
                    };
                    let fill_brush = if state.system.battery_charging {
                        &emerald
                    } else if state.system.battery_pct <= 20 {
                        &accent_pink
                    } else {
                        &pill_bg
                    };
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: bat_rect,
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        fill_brush,
                    );
                    let bat_txt = if state.system.battery_charging {
                        format!("{}⚡", state.system.battery_pct)
                    } else {
                        format!("{}%", state.system.battery_pct)
                    };
                    draw_text(
                        rt,
                        &bat_txt,
                        &ctx.fmt_pill,
                        D2D_RECT_F {
                            left: bat_rect.left,
                            top: 0.0,
                            right: bat_rect.right,
                            bottom: h,
                        },
                        &white,
                    );
                    rx -= bat_w + 10.0;
                }

                // 3. Wi-Fi / Network vector icon (clickable -> opens Win11 network flyout)
                if rx - 28.0 > lx {
                    let wifi_rect = D2D_RECT_F {
                        left: rx - 24.0,
                        top: 3.0,
                        right: rx + 2.0,
                        bottom: h - 3.0,
                    };
                    if state.hover == HoverZone::Wifi {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: wifi_rect,
                                radiusX: 6.0,
                                radiusY: 6.0,
                            },
                            &hover_bg,
                        );
                    }
                    let wifi_cx = rx - 11.0;
                    let wifi_brush = if state.system.net_connected {
                        &white
                    } else {
                        &white_soft
                    };
                    draw_wifi_icon(rt, wifi_cx, cy + 4.0, wifi_brush);
                    zones.wifi = RectF {
                        left: wifi_rect.left,
                        top: wifi_rect.top,
                        right: wifi_rect.right,
                        bottom: wifi_rect.bottom,
                    };
                    rx -= 30.0;
                }

                // 4. Clash Verge Capsule + Real-time Dual-Line Speed
                let (up_bps, down_bps) = state.effective_speed();
                let up_txt = format!("{}↑", format_speed_compact(up_bps));
                let down_txt = format!("{}↓", format_speed_compact(down_bps));

                if state.clash.connected && rx - 106.0 > lx {
                    let cap_w = 96.0_f32;
                    let cap_rect = D2D_RECT_F {
                        left: rx - cap_w,
                        top: 3.0,
                        right: rx,
                        bottom: h - 3.0,
                    };
                    let bg = if state.clash_popup_open || state.hover == HoverZone::Clash {
                        &hover_bg
                    } else {
                        &pill_bg
                    };
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: cap_rect,
                            radiusX: 10.0,
                            radiusY: 10.0,
                        },
                        bg,
                    );

                    let icon_cx = cap_rect.left + 14.0;
                    let fox_active = state.clash.is_proxy_active();
                    draw_clash_fox_icon(
                        &ctx.factory,
                        rt,
                        icon_cx,
                        cy,
                        if fox_active { &br.fox_active } else { &br.fox_inactive },
                        if fox_active { &white } else { &white_soft },
                    );

                    draw_text(
                        rt,
                        &up_txt,
                        &ctx.fmt_speed,
                        D2D_RECT_F {
                            left: cap_rect.left + 24.0,
                            top: 2.0,
                            right: cap_rect.right - 8.0,
                            bottom: cy + 1.0,
                        },
                        &white,
                    );
                    draw_text(
                        rt,
                        &down_txt,
                        &ctx.fmt_speed,
                        D2D_RECT_F {
                            left: cap_rect.left + 24.0,
                            top: cy - 1.0,
                            right: cap_rect.right - 8.0,
                            bottom: h - 2.0,
                        },
                        &white_soft,
                    );

                    zones.clash = RectF {
                        left: cap_rect.left,
                        top: cap_rect.top,
                        right: cap_rect.right,
                        bottom: cap_rect.bottom,
                    };
                    rx -= cap_w + 10.0;
                } else if !state.clash.connected && rx - 80.0 > lx {
                    let spd_w = 68.0_f32;
                    draw_text(
                        rt,
                        &up_txt,
                        &ctx.fmt_speed,
                        D2D_RECT_F {
                            left: rx - spd_w,
                            top: 2.0,
                            right: rx,
                            bottom: cy + 1.0,
                        },
                        &white_soft,
                    );
                    draw_text(
                        rt,
                        &down_txt,
                        &ctx.fmt_speed,
                        D2D_RECT_F {
                            left: rx - spd_w,
                            top: cy - 1.0,
                            right: rx,
                            bottom: h - 2.0,
                        },
                        &white_soft,
                    );
                    rx -= spd_w + 12.0;
                }

                // ---------------- QQ MUSIC LYRICS / HOVER CONTROLS ZONE (ONLY WHEN VISIBLE) ----------------
                if state.media.visible {
                    let avail_w = (rx - lx - 16.0).clamp(0.0, 380.0);
                    if avail_w > 96.0 {
                        let is_media_hover = matches!(
                            state.hover,
                            HoverZone::Lyrics
                                | HoverZone::MediaPrev
                                | HoverZone::MediaPlayPause
                                | HoverZone::MediaNext
                        );
                        let (lyric_text, progress) =
                            state.media.current_lyric(state.config.lyric_offset_ms);
                        // Lock constant control bar width during hover so Prev/Play/Next buttons NEVER shift when lyrics change (P1-05)
                        let pill_w = if is_media_hover {
                            124.0_f32.min(avail_w)
                        } else {
                            let text_w = ctx
                                .measure_text_width(&lyric_text, &ctx.fmt_lyric, avail_w - 36.0)
                                .min(avail_w - 36.0);
                            (text_w + 34.0).max(114.0).min(avail_w)
                        };
                        let pill_right = rx - 6.0;
                        let pill_left = (pill_right - pill_w).max(lx + 8.0);
                        let pill_rect = D2D_RECT_F {
                            left: pill_left,
                            top: 3.0,
                            right: pill_right,
                            bottom: h - 3.0,
                        };

                        if is_media_hover {
                            // Hover mode: show crisp Prev / Play-Pause / Next controls like macOS!
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: pill_rect,
                                    radiusX: 10.0,
                                    radiusY: 10.0,
                                },
                                &pill_bg,
                            );

                            let btn_w = 28.0_f32;
                            let total_ctrl_w = btn_w * 3.0 + 4.0;
                            let start_x = ((pill_left + pill_right - 22.0) * 0.5
                                - total_ctrl_w * 0.5)
                                .max(pill_left + 4.0);

                            let r_prev = RectF {
                                left: start_x,
                                top: pill_rect.top + 1.0,
                                right: start_x + btn_w,
                                bottom: pill_rect.bottom - 1.0,
                            };
                            let r_play = RectF {
                                left: start_x + btn_w + 2.0,
                                top: pill_rect.top + 1.0,
                                right: start_x + btn_w * 2.0 + 2.0,
                                bottom: pill_rect.bottom - 1.0,
                            };
                            let r_next = RectF {
                                left: start_x + btn_w * 2.0 + 4.0,
                                top: pill_rect.top + 1.0,
                                right: start_x + btn_w * 3.0 + 4.0,
                                bottom: pill_rect.bottom - 1.0,
                            };

                            if state.hover == HoverZone::MediaPrev {
                                fill_rrect(rt, r_prev, 6.0, &hover_bg);
                            }
                            if state.hover == HoverZone::MediaPlayPause {
                                fill_rrect(rt, r_play, 6.0, &hover_bg);
                            }
                            if state.hover == HoverZone::MediaNext {
                                fill_rrect(rt, r_next, 6.0, &hover_bg);
                            }

                            draw_prev_icon(rt, (r_prev.left + r_prev.right) * 0.5, cy, &white);
                            draw_play_pause_icon(
                                rt,
                                (r_play.left + r_play.right) * 0.5,
                                cy,
                                state.media.is_playing,
                                &white,
                            );
                            draw_next_icon(rt, (r_next.left + r_next.right) * 0.5, cy, &white);

                            zones.media_prev = r_prev;
                            zones.media_play_pause = r_play;
                            zones.media_next = r_next;
                        } else {
                            // Normal mode: emerald karaoke scrolling lyrics
                            let text_rect = D2D_RECT_F {
                                left: pill_left + 8.0,
                                top: 0.0,
                                right: pill_right - 24.0,
                                bottom: h,
                            };
                            draw_text(rt, &lyric_text, &ctx.fmt_lyric, text_rect, &white_soft);

                            if progress > 0.01 {
                                let clip_right = text_rect.left
                                    + (text_rect.right - text_rect.left) * progress;
                                rt.PushAxisAlignedClip(
                                    &D2D_RECT_F {
                                        left: text_rect.left,
                                        top: text_rect.top,
                                        right: clip_right,
                                        bottom: text_rect.bottom,
                                    },
                                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                );
                                draw_text(rt, &lyric_text, &ctx.fmt_lyric, text_rect, &emerald);
                                rt.PopAxisAlignedClip();
                            }
                        }

                        // QQ Music note badge on the right
                        let note_cx = pill_right - 12.0;
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: note_cx, y: cy },
                                radiusX: 7.5,
                                radiusY: 7.5,
                            },
                            if state.media.is_playing {
                                &emerald
                            } else {
                                &pill_bg
                            },
                        );
                        draw_text(
                            rt,
                            "♪",
                            &ctx.fmt_pill,
                            D2D_RECT_F {
                                left: note_cx - 7.0,
                                top: 0.0,
                                right: note_cx + 7.0,
                                bottom: h,
                            },
                            &white,
                        );

                        zones.lyrics = RectF {
                            left: pill_rect.left,
                            top: pill_rect.top,
                            right: pill_rect.right,
                            bottom: pill_rect.bottom,
                        };
                    }
                }

                // Commit HitZones only after EndDraw succeeds (M03)
                if rt.EndDraw(None, None).is_ok() {
                    state.hit_zones = zones;
                } else {
                    self.rt = None;
                    self.brushes = None;
                }
            }
        }
    }

    #[derive(Debug, Clone)]
    pub enum PopupAction {
        OpenClashVerge,
        ToggleSystemProxy,
        SwitchMode(String),
        SwitchNode { group: String, node: String },
        TestDelays,
        ToggleSpeedSource,
        Refresh,
    }

    #[derive(Debug, Clone)]
    pub struct PopupHit {
        pub rect: RectF,
        pub action: PopupAction,
    }

    pub struct PopupRenderer {
        rt: Option<ID2D1HwndRenderTarget>,
        hwnd: HWND,
        width: u32,
        height: u32,
        pub hits: Vec<PopupHit>,
    }

    impl PopupRenderer {
        pub fn new(hwnd: HWND, width: u32, height: u32) -> Self {
            Self {
                rt: None,
                hwnd,
                width: width.max(1),
                height: height.max(1),
                hits: Vec::new(),
            }
        }

        pub fn resize(&mut self, width: u32, height: u32, dpi: u32) {
            self.width = width.max(1);
            self.height = height.max(1);
            if let Some(ref rt) = self.rt {
                unsafe {
                    let d = dpi.max(96) as f32;
                    rt.SetDpi(d, d);
                    if rt
                        .Resize(&D2D_SIZE_U {
                            width: self.width,
                            height: self.height,
                        })
                        .is_err()
                    {
                        self.rt = None;
                    }
                }
            }
        }

        pub fn render(&mut self, ctx: &D2DContext, state: &AppState, hover_pt: Option<(f32, f32)>) {
            if self.rt.is_none() {
                self.rt = ctx.create_target(self.hwnd, self.width, self.height).ok();
            }
            let Some(ref rt) = self.rt else {
                return;
            };

            let mut next_hits = Vec::new();

            unsafe {
                let size = rt.GetSize();
                let w = size.width;
                let h = size.height;

                rt.BeginDraw();
                let pop_a = if state.acrylic_supported { 0.86 } else { 0.97 };
                rt.Clear(Some(&rgba(24, 26, 34, pop_a)));

                let brushes = (
                    rt.CreateSolidColorBrush(&rgba(248, 250, 252, 0.96), None),
                    rt.CreateSolidColorBrush(&rgba(148, 163, 184, 0.90), None),
                    rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.14), None),
                    rt.CreateSolidColorBrush(&rgba(59, 130, 246, 0.72), None),
                    rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.08), None),
                    rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.10), None),
                    rt.CreateSolidColorBrush(&rgba(52, 211, 153, 1.0), None),
                    rt.CreateSolidColorBrush(&rgba(251, 191, 36, 1.0), None),
                );
                let (
                    Ok(white),
                    Ok(muted),
                    Ok(hover_bg),
                    Ok(active_bg),
                    Ok(pill_bg),
                    Ok(divider),
                    Ok(emerald),
                    Ok(amber),
                ) = brushes
                else {
                    let _ = rt.EndDraw(None, None);
                    self.rt = None;
                    return;
                };

                rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 0.5,
                            top: 0.5,
                            right: w - 0.5,
                            bottom: h - 0.5,
                        },
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    &divider,
                    1.0,
                    None,
                );

                let pad = 10.0_f32;
                let mut y = 8.0_f32;

                let is_hovered = |r: RectF| -> bool {
                    hover_pt.map(|(hx, hy)| r.contains(hx, hy)).unwrap_or(false)
                };

                // Row 1: 打开 Clash Verge
                let r_open = RectF {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 28.0,
                };
                if is_hovered(r_open) {
                    fill_rrect(rt, r_open, 6.0, &hover_bg);
                }
                draw_text(
                    rt,
                    "打开 Clash Verge",
                    &ctx.fmt_popup_bold,
                    D2D_RECT_F {
                        left: r_open.left + 8.0,
                        top: r_open.top,
                        right: r_open.right - 8.0,
                        bottom: r_open.bottom,
                    },
                    &white,
                );
                next_hits.push(PopupHit {
                    rect: r_open,
                    action: PopupAction::OpenClashVerge,
                });
                y += 30.0;

                // Row 2: Connected status (dot color reflects active proxy state)
                let proxy_active = state.clash.is_proxy_active();
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: pad + 12.0,
                            y: y + 12.0,
                        },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    if proxy_active { &emerald } else { &muted },
                );
                let conn_txt = if proxy_active {
                    format!("已连接: {}", state.clash.current_node)
                } else if !state.clash.system_proxy_enabled {
                    format!("代理已关 · {}", state.clash.current_node)
                } else {
                    format!("直连中 · {}", state.clash.current_node)
                };
                draw_text(
                    rt,
                    &conn_txt,
                    &ctx.fmt_popup_small,
                    D2D_RECT_F {
                        left: pad + 22.0,
                        top: y,
                        right: w - pad - 6.0,
                        bottom: y + 24.0,
                    },
                    if proxy_active { &white } else { &muted },
                );
                y += 26.0;

                // Row 2.5: System Proxy Toggle Switch
                let r_sysproxy = RectF {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 28.0,
                };
                if is_hovered(r_sysproxy) {
                    fill_rrect(rt, r_sysproxy, 6.0, &hover_bg);
                }
                let sp_label = if state.clash.system_proxy_enabled {
                    "系统代理：已开启"
                } else {
                    "系统代理：已关闭"
                };
                draw_text(
                    rt,
                    sp_label,
                    &ctx.fmt_popup_bold,
                    D2D_RECT_F {
                        left: r_sysproxy.left + 8.0,
                        top: r_sysproxy.top,
                        right: r_sysproxy.right - 46.0,
                        bottom: r_sysproxy.bottom,
                    },
                    if state.clash.system_proxy_enabled {
                        &white
                    } else {
                        &muted
                    },
                );
                // macOS-style pill toggle switch on the right
                let sw_w = 32.0_f32;
                let sw_h = 17.0_f32;
                let sw_left = r_sysproxy.right - sw_w - 8.0;
                let sw_top = r_sysproxy.top + (28.0 - sw_h) * 0.5;
                fill_rrect(
                    rt,
                    RectF {
                        left: sw_left,
                        top: sw_top,
                        right: sw_left + sw_w,
                        bottom: sw_top + sw_h,
                    },
                    sw_h * 0.5,
                    if state.clash.system_proxy_enabled {
                        &emerald
                    } else {
                        &pill_bg
                    },
                );
                let knob_cx = if state.clash.system_proxy_enabled {
                    sw_left + sw_w - sw_h * 0.5
                } else {
                    sw_left + sw_h * 0.5
                };
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: knob_cx,
                            y: sw_top + sw_h * 0.5,
                        },
                        radiusX: 6.5,
                        radiusY: 6.5,
                    },
                    &white,
                );
                next_hits.push(PopupHit {
                    rect: r_sysproxy,
                    action: PopupAction::ToggleSystemProxy,
                });
                y += 30.0;

                draw_divider(rt, pad, w - pad, y, &divider);
                y += 8.0;

                // Row 3: Routing Mode Segmented Control
                let seg_w = ((w - pad * 2.0 - 8.0) / 3.0).max(40.0);
                let modes = [
                    ("rule", "规则模式"),
                    ("global", "全局代理"),
                    ("direct", "直连模式"),
                ];
                for (idx, (key, label)) in modes.iter().enumerate() {
                    let left = pad + (idx as f32) * (seg_w + 4.0);
                    let r = RectF {
                        left,
                        top: y,
                        right: left + seg_w,
                        bottom: y + 26.0,
                    };
                    let active = state.clash.mode == *key;
                    let brush = if active {
                        &active_bg
                    } else if is_hovered(r) {
                        &hover_bg
                    } else {
                        &pill_bg
                    };
                    fill_rrect(rt, r, 6.0, brush);
                    draw_text(
                        rt,
                        label,
                        &ctx.fmt_popup_center,
                        D2D_RECT_F {
                            left: r.left,
                            top: r.top,
                            right: r.right,
                            bottom: r.bottom,
                        },
                        &white,
                    );
                    next_hits.push(PopupHit {
                        rect: r,
                        action: PopupAction::SwitchMode((*key).to_string()),
                    });
                }
                y += 34.0;

                draw_divider(rt, pad, w - pad, y, &divider);
                y += 6.0;

                // Node List Header
                let max_visible = state.popup_max_rows.max(1);
                let total_nodes = state.clash.nodes.len();
                let header_txt = if total_nodes > max_visible {
                    format!("服务器节点 · {} (滚轮翻页)", state.clash.active_group)
                } else {
                    format!("服务器节点 · {}", state.clash.active_group)
                };
                draw_text(
                    rt,
                    &header_txt,
                    &ctx.fmt_popup_small,
                    D2D_RECT_F {
                        left: pad + 6.0,
                        top: y,
                        right: w - pad - 6.0,
                        bottom: y + 20.0,
                    },
                    &muted,
                );
                y += 22.0;

                // Scrollable dynamic-row node list (M08)
                let max_off = total_nodes.saturating_sub(max_visible);
                let offset = state.node_scroll_offset.min(max_off);
                let visible_slice =
                    &state.clash.nodes[offset..total_nodes.min(offset + max_visible)];
                let group_snapshot = state.clash.active_group.clone();

                for node in visible_slice {
                    let r = RectF {
                        left: pad,
                        top: y,
                        right: w - pad,
                        bottom: y + 26.0,
                    };
                    let is_current = state.clash.current_node == node.name
                        || state
                            .clash
                            .current_node
                            .starts_with(&format!("{} ·", node.name));
                    if is_hovered(r) {
                        fill_rrect(rt, r, 6.0, &hover_bg);
                    } else if is_current {
                        fill_rrect(rt, r, 6.0, &pill_bg);
                    }

                    let prefix = if is_current { "✓ " } else { "   " };
                    let label = format!("{}{}", prefix, node.name);
                    draw_text(
                        rt,
                        &label,
                        if is_current {
                            &ctx.fmt_popup_bold
                        } else {
                            &ctx.fmt_popup_item
                        },
                        D2D_RECT_F {
                            left: r.left + 6.0,
                            top: r.top,
                            right: r.right - 56.0,
                            bottom: r.bottom,
                        },
                        if is_current { &emerald } else { &white },
                    );

                    if let Some(ms) = node.delay_ms {
                        let d_txt = format!("{}ms", ms);
                        let d_brush = if ms < 150 { &emerald } else { &amber };
                        draw_text(
                            rt,
                            &d_txt,
                            &ctx.fmt_popup_right,
                            D2D_RECT_F {
                                left: r.right - 54.0,
                                top: r.top,
                                right: r.right - 8.0,
                                bottom: r.bottom,
                            },
                            d_brush,
                        );
                    }

                    next_hits.push(PopupHit {
                        rect: r,
                        action: PopupAction::SwitchNode {
                            group: group_snapshot.clone(),
                            node: node.name.clone(),
                        },
                    });
                    y += 27.0;
                }

                if visible_slice.is_empty() {
                    draw_text(
                        rt,
                        "暂无可选节点",
                        &ctx.fmt_popup_small,
                        D2D_RECT_F {
                            left: pad + 8.0,
                            top: y,
                            right: w - pad,
                            bottom: y + 24.0,
                        },
                        &muted,
                    );
                    y += 26.0;
                }

                y += 4.0;
                draw_divider(rt, pad, w - pad, y, &divider);
                y += 6.0;

                // Bottom actions
                let test_label = if state.clash.testing_delay {
                    "连通性测试 (测速中...)"
                } else {
                    "连通性测试"
                };
                let r_test = RectF {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 26.0,
                };
                if is_hovered(r_test) {
                    fill_rrect(rt, r_test, 6.0, &hover_bg);
                }
                draw_text(
                    rt,
                    test_label,
                    &ctx.fmt_popup_item,
                    D2D_RECT_F {
                        left: r_test.left + 8.0,
                        top: r_test.top,
                        right: r_test.right - 80.0,
                        bottom: r_test.bottom,
                    },
                    &white,
                );
                if !state.clash.status_hint.is_empty() {
                    draw_text(
                        rt,
                        &state.clash.status_hint,
                        &ctx.fmt_popup_right,
                        D2D_RECT_F {
                            left: r_test.right - 90.0,
                            top: r_test.top,
                            right: r_test.right - 8.0,
                            bottom: r_test.bottom,
                        },
                        &emerald,
                    );
                }
                next_hits.push(PopupHit {
                    rect: r_test,
                    action: PopupAction::TestDelays,
                });
                y += 27.0;

                let speed_label = match state.config.speed_source {
                    SpeedSource::Clash => "切换速度视图 (当前: 代理流量)",
                    SpeedSource::System => "切换速度视图 (当前: 整机网卡)",
                };
                let r_spd = RectF {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 26.0,
                };
                if is_hovered(r_spd) {
                    fill_rrect(rt, r_spd, 6.0, &hover_bg);
                }
                draw_text(
                    rt,
                    speed_label,
                    &ctx.fmt_popup_item,
                    D2D_RECT_F {
                        left: r_spd.left + 8.0,
                        top: r_spd.top,
                        right: r_spd.right - 8.0,
                        bottom: r_spd.bottom,
                    },
                    &white,
                );
                next_hits.push(PopupHit {
                    rect: r_spd,
                    action: PopupAction::ToggleSpeedSource,
                });
                y += 27.0;

                let r_ref = RectF {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 26.0,
                };
                if is_hovered(r_ref) {
                    fill_rrect(rt, r_ref, 6.0, &hover_bg);
                }
                draw_text(
                    rt,
                    "刷新状态与节点",
                    &ctx.fmt_popup_item,
                    D2D_RECT_F {
                        left: r_ref.left + 8.0,
                        top: r_ref.top,
                        right: r_ref.right - 8.0,
                        bottom: r_ref.bottom,
                    },
                    &muted,
                );
                next_hits.push(PopupHit {
                    rect: r_ref,
                    action: PopupAction::Refresh,
                });

                if rt.EndDraw(None, None).is_ok() {
                    self.hits = next_hits;
                } else {
                    self.rt = None;
                }
            }
        }
    }

    unsafe fn fill_rrect(
        rt: &ID2D1HwndRenderTarget,
        r: RectF,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                },
                radiusX: radius,
                radiusY: radius,
            },
            brush,
        );
    }

    unsafe fn draw_divider(
        rt: &ID2D1HwndRenderTarget,
        left: f32,
        right: f32,
        y: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        rt.DrawLine(
            D2D_POINT_2F { x: left, y },
            D2D_POINT_2F { x: right, y },
            brush,
            1.0,
            None,
        );
    }

    unsafe fn draw_text(
        rt: &ID2D1HwndRenderTarget,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
        let w: Vec<u16> = OsStr::new(text).encode_wide().collect();
        if w.is_empty() {
            return;
        }
        if let Ok(brush_base) = brush.cast::<ID2D1Brush>() {
            rt.DrawText(
                &w,
                fmt,
                &rect,
                &brush_base,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    unsafe fn draw_prev_icon(
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        // Vertical bar on left + left-pointing triangle outline (matching macOS style)
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 5.0, y: cy - 5.0 },
            D2D_POINT_2F { x: cx - 5.0, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx + 4.5, y: cy - 5.0 },
            D2D_POINT_2F { x: cx - 3.5, y: cy },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 3.5, y: cy },
            D2D_POINT_2F { x: cx + 4.5, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx + 4.5, y: cy - 5.0 },
            D2D_POINT_2F { x: cx + 4.5, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
    }

    unsafe fn draw_next_icon(
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        // Right-pointing triangle outline + vertical bar on right
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 4.5, y: cy - 5.0 },
            D2D_POINT_2F { x: cx + 3.5, y: cy },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx + 3.5, y: cy },
            D2D_POINT_2F { x: cx - 4.5, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx - 4.5, y: cy - 5.0 },
            D2D_POINT_2F { x: cx - 4.5, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
        rt.DrawLine(
            D2D_POINT_2F { x: cx + 5.0, y: cy - 5.0 },
            D2D_POINT_2F { x: cx + 5.0, y: cy + 5.0 },
            brush,
            1.6,
            None,
        );
    }

    unsafe fn draw_play_pause_icon(
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        is_playing: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        if is_playing {
            rt.DrawLine(
                D2D_POINT_2F { x: cx - 3.0, y: cy - 5.5 },
                D2D_POINT_2F { x: cx - 3.0, y: cy + 5.5 },
                brush,
                2.0,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx + 3.0, y: cy - 5.5 },
                D2D_POINT_2F { x: cx + 3.0, y: cy + 5.5 },
                brush,
                2.0,
                None,
            );
        } else {
            rt.DrawLine(
                D2D_POINT_2F { x: cx - 3.5, y: cy - 5.5 },
                D2D_POINT_2F { x: cx + 5.0, y: cy },
                brush,
                1.7,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx + 5.0, y: cy },
                D2D_POINT_2F { x: cx - 3.5, y: cy + 5.5 },
                brush,
                1.7,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx - 3.5, y: cy - 5.5 },
                D2D_POINT_2F { x: cx - 3.5, y: cy + 5.5 },
                brush,
                1.7,
                None,
            );
        }
    }

    /// Draws a crisp geometric Clash Fox head icon using Direct2D PathGeometry.
    unsafe fn draw_clash_fox_icon(
        factory: &ID2D1Factory,
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        fox_brush: &ID2D1SolidColorBrush,
        accent_brush: &ID2D1SolidColorBrush,
    ) {
        if let Ok(geom) = factory.CreatePathGeometry() {
            if let Ok(sink) = geom.Open() {
                // Stylized fox head with pointed ears & chin
                sink.BeginFigure(
                    D2D_POINT_2F { x: cx - 6.2, y: cy - 6.8 }, // Left ear tip
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLines(&[
                    D2D_POINT_2F { x: cx - 2.4, y: cy - 3.6 }, // Left ear inner
                    D2D_POINT_2F { x: cx + 2.4, y: cy - 3.6 }, // Right ear inner
                    D2D_POINT_2F { x: cx + 6.2, y: cy - 6.8 }, // Right ear tip
                    D2D_POINT_2F { x: cx + 7.2, y: cy + 0.6 }, // Right cheek
                    D2D_POINT_2F { x: cx, y: cy + 7.2 },       // Chin / nose tip
                    D2D_POINT_2F { x: cx - 7.2, y: cy + 0.6 }, // Left cheek
                ]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&geom, fox_brush, None);
                }
            }
        }
        // Bright inner fox eyes & nose dot for crisp readability at 16px
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx - 2.5, y: cy + 0.3 },
                radiusX: 1.1,
                radiusY: 1.1,
            },
            accent_brush,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx + 2.5, y: cy + 0.3 },
                radiusX: 1.1,
                radiusY: 1.1,
            },
            accent_brush,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy + 4.4 },
                radiusX: 1.2,
                radiusY: 1.0,
            },
            accent_brush,
        );
    }

    unsafe fn draw_control_center_icon(
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        // Two stacked macOS-style toggle pill switches
        let w = 13.0_f32;
        let h_pill = 5.4_f32;
        let r = h_pill * 0.5;
        let top_y = cy - 6.0;
        let bot_y = cy + 0.8;

        // Top switch (knob on right)
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - w * 0.5,
                    top: top_y,
                    right: cx + w * 0.5,
                    bottom: top_y + h_pill,
                },
                radiusX: r,
                radiusY: r,
            },
            brush,
            1.2,
            None,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: cx + w * 0.5 - r,
                    y: top_y + r,
                },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            brush,
        );

        // Bottom switch (knob on left)
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - w * 0.5,
                    top: bot_y,
                    right: cx + w * 0.5,
                    bottom: bot_y + h_pill,
                },
                radiusX: r,
                radiusY: r,
            },
            brush,
            1.2,
            None,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: cx - w * 0.5 + r,
                    y: bot_y + r,
                },
                radiusX: 1.8,
                radiusY: 1.8,
            },
            brush,
        );
    }

    unsafe fn draw_wifi_icon(
        rt: &ID2D1HwndRenderTarget,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: 1.6,
                radiusY: 1.6,
            },
            brush,
        );
        for (i, r) in [4.5_f32, 7.8_f32].iter().enumerate() {
            let y_top = cy - *r;
            let dx = *r * 0.78;
            let y_side = cy - *r * 0.55;
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - dx,
                    y: y_side,
                },
                D2D_POINT_2F { x: cx, y: y_top },
                brush,
                1.4 - (i as f32) * 0.1,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: y_top },
                D2D_POINT_2F {
                    x: cx + dx,
                    y: y_side,
                },
                brush,
                1.4 - (i as f32) * 0.1,
                None,
            );
        }
    }

    fn format_chinese_clock() -> String {
        let now = Local::now();
        let wk = match now.weekday() {
            Weekday::Mon => "周一",
            Weekday::Tue => "周二",
            Weekday::Wed => "周三",
            Weekday::Thu => "周四",
            Weekday::Fri => "周五",
            Weekday::Sat => "周六",
            Weekday::Sun => "周日",
        };
        format!(
            "{}月{}日 {} {:02}:{:02}",
            now.month(),
            now.day(),
            wk,
            now.hour(),
            now.minute()
        )
    }
}
