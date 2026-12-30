//! 纯 Win32 实时 DPS 曲线浮窗（类 PyEveLiveDPS，零额外 D3D11 SwapChain，空闲零重绘）。
//!
//! - 单一分层窗口（`WS_POPUP | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`），不抢焦点、不进任务栏；
//! - 软件预乘 RGBA 曲线光栅化（单帧 < 0.2ms）+ DirectWrite/ClearType 风格 `Microsoft YaHei UI` 顶部数字栏；
//! - 右键拖动移动与右下角 14px 缩放（带防闪回 `recent_commit`），右键短点弹出切换角色/窗口/跨度/开关菜单。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use exbuddy_core::{MonitorInfo, PixelRect, layout};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, DT_END_ELLIPSIS, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, GetDC, HBRUSH, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW,
    IDC_SIZENWSE, LoadCursorW, MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MSG, PostMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WM_APP, WM_CAPTURECHANGED, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const DPS_CLASS: &str = "EXBuddy.DpsGraph";
const WM_SYNC_DPS: u32 = WM_APP + 0x61;

const MENU_ALL_CHARS: usize = 3000;
const MENU_CHAR_BASE: usize = 3100;
const MENU_WIN_5: usize = 3201;
const MENU_WIN_10: usize = 3202;
const MENU_WIN_20: usize = 3203;
const MENU_WIN_30: usize = 3204;
const MENU_WIN_60: usize = 3205;
const MENU_SPAN_60: usize = 3301;
const MENU_SPAN_180: usize = 3302;
const MENU_SPAN_300: usize = 3303;
const MENU_TOGGLE_COMPACT: usize = 3401;
const MENU_TOGGLE_REPAIRS: usize = 3402;
const MENU_TOGGLE_CAP: usize = 3403;
const MENU_TOGGLE_LOCK: usize = 3404;
const MENU_RESET: usize = 3405;
const MENU_HIDE: usize = 3406;

/// 曲线上的单个每秒速率点。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DpsGraphPoint {
    /// 输出 DPS。
    pub out_dps: f32,
    /// 承受 DPS。
    pub in_dps: f32,
    /// 受到维修 HPS。
    pub rep_in: f32,
    /// 输出维修 HPS。
    pub rep_out: f32,
    /// 电容正流入 GJ/s。
    pub cap_in: f32,
    /// 电容流出/受压 GJ/s。
    pub cap_out: f32,
}

/// 推给原生 DPS 浮窗线程的完整快照。
#[derive(Debug, Clone, PartialEq)]
pub struct DpsGraphPayload {
    /// 是否显示浮窗。
    pub visible: bool,
    /// 窗口位置与尺寸（物理像素）。
    pub rect: PixelRect,
    /// 是否置顶。
    pub always_on_top: bool,
    /// 是否锁定拖拽与缩放。
    pub lock_position: bool,
    /// 紧凑模式。
    pub compact_mode: bool,
    /// 背景不透明度（0.35～1.0）。
    pub opacity: f32,
    /// 显示远程维修曲线。
    pub show_repairs: bool,
    /// 显示吸电/毁电曲线。
    pub show_cap: bool,
    /// 当前视图标签（`"全部角色"` 或角色名）。
    pub character_label: String,
    /// 可切换的角色清单。
    pub available_characters: Vec<String>,
    /// 平滑窗口秒数。
    pub avg_window_secs: u32,
    /// 曲线时间跨度秒数。
    pub graph_span_secs: u32,
    /// 当前输出 DPS。
    pub out_dps: f32,
    /// 当前承受 DPS。
    pub in_dps: f32,
    /// 当前受到维修 HPS。
    pub rep_in_hps: f32,
    /// 当前输出维修 HPS。
    pub rep_out_hps: f32,
    /// 当前电容正流入 GJ/s。
    pub cap_in_gjs: f32,
    /// 当前电容流出/受压 GJ/s。
    pub cap_out_gjs: f32,
    /// 最大输出单发 α。
    pub out_max_hit: i64,
    /// 最大承伤单发 α。
    pub in_max_hit: i64,
    /// 峰值输出 DPS。
    pub peak_out_dps: f32,
    /// 峰值承受 DPS。
    pub peak_in_dps: f32,
    /// 曲线序列（旧 → 新）。
    pub series: Vec<DpsGraphPoint>,
    /// 显示器列表（用于离屏夹取）。
    pub monitors: Vec<MonitorInfo>,
    /// 可相互磁吸的其他窗口矩形（例如 3 个角色缩略图）。
    pub snap_peers: Vec<PixelRect>,
    /// 磁吸间距（像素，默认 0）。
    pub snap_gap_px: i32,
}

/// 浮窗回传给主协调器的交互事件。
#[derive(Debug, Clone)]
pub enum DpsGraphEvent {
    /// 拖拽移动或缩放后提交的新矩形。
    RectChanged(PixelRect),
    /// 切换角色筛选。
    SetCharacterFilter(Option<String>),
    /// 切换平滑窗口秒数。
    SetAvgWindow(u32),
    /// 切换曲线时间跨度秒数。
    SetGraphSpan(u32),
    /// 切换紧凑模式。
    ToggleCompact,
    /// 切换维修曲线。
    ToggleRepairs,
    /// 切换电容曲线。
    ToggleCap,
    /// 切换位置锁定。
    ToggleLock,
    /// 清空统计。
    ResetStats,
    /// 隐藏浮窗。
    HideRequested,
}

/// 独立 DPS 曲线浮窗服务句柄。
pub struct DpsGraphServiceHandle {
    thread_id: u32,
    hwnd: isize,
    ctrl_tx: Sender<DpsGraphPayload>,
    join: Option<JoinHandle<()>>,
}

impl DpsGraphServiceHandle {
    /// 启动 DPS 曲线浮窗线程。
    pub fn start() -> Result<(Self, Receiver<DpsGraphEvent>), String> {
        let (ctrl_tx, ctrl_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, isize), String>>();

        let join = thread::Builder::new()
            .name("exbuddy-dps-graph".to_owned())
            .spawn(move || run_thread(ctrl_rx, evt_tx, ready_tx))
            .map_err(|e| format!("启动 DPS 曲线浮窗线程失败: {e}"))?;

        let (thread_id, hwnd) = ready_rx
            .recv()
            .map_err(|_| "DPS 曲线浮窗线程提前退出".to_owned())??;
        Ok((
            Self {
                thread_id,
                hwnd,
                ctrl_tx,
                join: Some(join),
            },
            evt_rx,
        ))
    }

    /// 返回 DPS 曲线浮窗自身窗口句柄（用于右键菜单弹出时维持可见）。
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// 推送最新快照。
    pub fn sync_state(&self, payload: DpsGraphPayload) {
        let _ = self.ctrl_tx.send(payload);
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_SYNC_DPS, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for DpsGraphServiceHandle {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    ResizeBottomRight,
}

struct DragState {
    kind: DragKind,
    start_cursor: POINT,
    start_rect: PixelRect,
    moved: bool,
}

struct GraphState {
    hwnd: HWND,
    payload: DpsGraphPayload,
    drag: Option<DragState>,
    recent_commit: Option<(PixelRect, Instant)>,
    evt_tx: Sender<DpsGraphEvent>,
}

thread_local! {
    static STATE: RefCell<Option<GraphState>> = const { RefCell::new(None) };
}

fn default_payload() -> DpsGraphPayload {
    DpsGraphPayload {
        visible: false,
        rect: PixelRect::new(20, 220, 380, 175),
        always_on_top: true,
        lock_position: false,
        compact_mode: false,
        opacity: 0.90,
        show_repairs: false,
        show_cap: false,
        character_label: "全部角色".to_owned(),
        available_characters: Vec::new(),
        avg_window_secs: 10,
        graph_span_secs: 60,
        out_dps: 0.0,
        in_dps: 0.0,
        rep_in_hps: 0.0,
        rep_out_hps: 0.0,
        cap_in_gjs: 0.0,
        cap_out_gjs: 0.0,
        out_max_hit: 0,
        in_max_hit: 0,
        peak_out_dps: 0.0,
        peak_in_dps: 0.0,
        series: Vec::new(),
        monitors: Vec::new(),
        snap_peers: Vec::new(),
        snap_gap_px: 0,
    }
}

fn fmt_rate(v: f32) -> String {
    if v >= 1_000_000.0 {
        format!("{:.1}M", v / 1_000_000.0)
    } else if v >= 10_000.0 {
        format!("{:.1}k", v / 1_000.0)
    } else {
        format!("{:.0}", v.round())
    }
}

fn rgb_to_colorref(rgb: u32) -> COLORREF {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    COLORREF((b << 16) | (g << 8) | r)
}

struct Canvas<'a> {
    buf: &'a mut [u32],
    w: i32,
    h: i32,
}

#[derive(Clone, Copy)]
struct PlotArea {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[inline]
fn blend_pixel(cv: &mut Canvas<'_>, x: i32, y: i32, rgb: u32, alpha: f32) {
    if x < 0 || y < 0 || x >= cv.w || y >= cv.h || alpha <= 0.0 {
        return;
    }
    let idx = (y * cv.w + x) as usize;
    let dst = cv.buf[idx];
    let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
    let dr = ((dst >> 16) & 0xFF) as f32;
    let dg = ((dst >> 8) & 0xFF) as f32;
    let db = (dst & 0xFF) as f32;

    let sa = alpha.clamp(0.0, 1.0);
    let sr = ((rgb >> 16) & 0xFF) as f32;
    let sg = ((rgb >> 8) & 0xFF) as f32;
    let sb = (rgb & 0xFF) as f32;

    let out_a = sa + da * (1.0 - sa);
    let out_r = (sr * sa + dr * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let out_g = (sg * sa + dg * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let out_b = (sb * sa + db * (1.0 - sa)).clamp(0.0, 255.0) as u32;
    let oa_u = (out_a.clamp(0.0, 1.0) * 255.0) as u32;
    cv.buf[idx] = (oa_u << 24) | (out_r << 16) | (out_g << 8) | out_b;
}

fn draw_line_thick(
    cv: &mut Canvas<'_>,
    p0: (f32, f32),
    p1: (f32, f32),
    rgb: u32,
    alpha: f32,
) {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let ix = (p0.0 + dx * t).round() as i32;
        let iy = (p0.1 + dy * t).round() as i32;
        blend_pixel(cv, ix, iy, rgb, alpha);
        blend_pixel(cv, ix, iy + 1, rgb, alpha * 0.45);
    }
}

fn draw_series(
    cv: &mut Canvas<'_>,
    plot: PlotArea,
    values: &[f32],
    max_val: f32,
    rgb: u32,
    fill_alpha: f32,
) {
    let n = values.len();
    if n < 2 || plot.w <= 4 || plot.h <= 4 || max_val <= 0.0 {
        return;
    }
    let bottom = plot.y + plot.h - 1;
    // 半透明面积填充
    if fill_alpha > 0.0 {
        for px in 0..plot.w {
            let t = px as f32 / (plot.w - 1).max(1) as f32;
            let fidx = t * (n - 1) as f32;
            let i0 = fidx.floor() as usize;
            let i1 = (i0 + 1).min(n - 1);
            let frac = fidx - i0 as f32;
            let val = values[i0] * (1.0 - frac) + values[i1] * frac;
            if val <= 0.0 {
                continue;
            }
            let frac_y = (val / max_val).clamp(0.0, 1.0);
            let top = bottom - (frac_y * (plot.h - 2) as f32).round() as i32;
            for py in top..=bottom {
                blend_pixel(cv, plot.x + px, py, rgb, fill_alpha);
            }
        }
    }
    // 顶部折线
    let mut prev: Option<(f32, f32)> = None;
    for (i, &val) in values.iter().enumerate() {
        let fx = plot.x as f32 + (i as f32 / (n - 1).max(1) as f32) * (plot.w - 1) as f32;
        let fy = bottom as f32 - (val / max_val).clamp(0.0, 1.0) * (plot.h - 2) as f32;
        if let Some(p0) = prev {
            draw_line_thick(cv, p0, (fx, fy), rgb, 0.96);
        }
        prev = Some((fx, fy));
    }
}

fn render_graph(state: &GraphState) {
    let p = &state.payload;
    if !p.visible {
        unsafe {
            let _ = ShowWindow(state.hwnd, SW_HIDE);
        }
        return;
    }
    let rect = p.rect;
    let w = rect.width.clamp(220, 960) as i32;
    let h = rect.height.clamp(54, 480) as i32;

    let insert_after = if p.always_on_top {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };

    unsafe {
        let _ = SetWindowPos(
            state.hwnd,
            Some(insert_after),
            rect.x,
            rect.y,
            w,
            h,
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(state.hwnd, SW_SHOWNOACTIVATE);

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return;
        }
        let old_bmp = SelectObject(mem_dc, dib.into());
        let slice = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize);

        // 1. 黑曜背景 (#0b0807)
        let bg_a = (p.opacity.clamp(0.35, 1.0) * 255.0) as u32;
        let bg_r = (0x0Bu32 * bg_a) / 255;
        let bg_g = (0x08u32 * bg_a) / 255;
        let bg_b = (0x07u32 * bg_a) / 255;
        slice.fill((bg_a << 24) | (bg_r << 16) | (bg_g << 8) | bg_b);

        // 2. 顶栏底色 (#14100d)
        let header_h = if p.compact_mode { 22 } else { 26 };
        let hdr_a = (p.opacity.clamp(0.45, 1.0) * 255.0) as u32;
        let hdr_px = (hdr_a << 24)
            | (((0x14u32 * hdr_a) / 255) << 16)
            | (((0x10u32 * hdr_a) / 255) << 8)
            | ((0x0Du32 * hdr_a) / 255);
        for py in 1..header_h.min(h - 1) {
            for px in 1..(w - 1) {
                slice[(py * w + px) as usize] = hdr_px;
            }
        }
        // 分隔线
        if header_h < h - 1 {
            for px in 1..(w - 1) {
                slice[(header_h * w + px) as usize] = 0xFF2C_231C;
            }
        }

        // 3. 曲线绘制区
        let plot_x = 8;
        let plot_y = header_h + 6;
        let plot_w = (w - 16).max(8);
        let plot_h = (h - plot_y - 8).max(8);

        let mut max_val = 100.0f32;
        for pt in &p.series {
            max_val = max_val.max(pt.out_dps).max(pt.in_dps);
            if p.show_repairs {
                max_val = max_val.max(pt.rep_in).max(pt.rep_out);
            }
            if p.show_cap {
                max_val = max_val.max(pt.cap_in).max(pt.cap_out);
            }
        }
        let nice_max = (max_val * 1.15).max(50.0);

        if plot_h >= 20 {
            let plot = PlotArea {
                x: plot_x,
                y: plot_y,
                w: plot_w,
                h: plot_h,
            };
            let mut cv = Canvas { buf: slice, w, h };
            // 水平参考网格线
            let grid_lines = if p.compact_mode { 1 } else { 3 };
            for g in 0..grid_lines {
                let gy = plot.y + (plot.h * (g + 1)) / (grid_lines + 1);
                for px in (plot.x..plot.x + plot.w).step_by(3) {
                    blend_pixel(&mut cv, px, gy, 0x3A2E24, 0.70);
                }
            }

            if !p.series.is_empty() {
                if p.show_cap {
                    let cap_in: Vec<f32> = p.series.iter().map(|x| x.cap_in).collect();
                    let cap_out: Vec<f32> = p.series.iter().map(|x| x.cap_out).collect();
                    draw_series(&mut cv, plot, &cap_in, nice_max, 0xB48EE0, 0.08);
                    draw_series(&mut cv, plot, &cap_out, nice_max, 0x8F68C4, 0.0);
                }
                if p.show_repairs {
                    let rep_in: Vec<f32> = p.series.iter().map(|x| x.rep_in).collect();
                    let rep_out: Vec<f32> = p.series.iter().map(|x| x.rep_out).collect();
                    draw_series(&mut cv, plot, &rep_in, nice_max, 0x7AA7D9, 0.10);
                    draw_series(&mut cv, plot, &rep_out, nice_max, 0xD9A640, 0.0);
                }
                let in_vals: Vec<f32> = p.series.iter().map(|x| x.in_dps).collect();
                let out_vals: Vec<f32> = p.series.iter().map(|x| x.out_dps).collect();
                draw_series(&mut cv, plot, &in_vals, nice_max, 0xE5484D, 0.16);
                draw_series(&mut cv, plot, &out_vals, nice_max, 0x5FBF77, 0.16);
            }
        }

        // 4. 边框（有战斗数值时亮起淡金框，否则暗金细框）
        let is_active = p.out_dps > 0.0 || p.in_dps > 0.0 || p.rep_in_hps > 0.0 || p.rep_out_hps > 0.0;
        let border_px = if is_active { 0xFFD9_A640 } else { 0xFF3A_2E24 };
        for px in 0..w {
            slice[px as usize] = border_px;
            slice[((h - 1) * w + px) as usize] = border_px;
        }
        for py in 0..h {
            slice[(py * w) as usize] = border_px;
            slice[(py * w + (w - 1)) as usize] = border_px;
        }

        // 5. GDI 文字叠层 + Alpha 修正
        let font_name = crate::wide_null("Microsoft YaHei UI");
        let hfont = CreateFontW(
            13,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(font_name.as_ptr()),
        );
        let old_font = SelectObject(mem_dc, hfont.into());
        SetBkMode(mem_dc, TRANSPARENT);

        let mut summary = format!(
            "OUT {}",
            fmt_rate(p.out_dps)
        );
        if p.out_max_hit > 0 && !p.compact_mode && w >= 310 {
            summary.push_str(&format!(" (α{})", fmt_rate(p.out_max_hit as f32)));
        }
        summary.push_str(&format!("   IN {}", fmt_rate(p.in_dps)));
        if p.show_repairs {
            summary.push_str(&format!("   REP {}/{}", fmt_rate(p.rep_in_hps), fmt_rate(p.rep_out_hps)));
        }
        if p.show_cap {
            summary.push_str(&format!("   CAP {}/{}", fmt_rate(p.cap_in_gjs), fmt_rate(p.cap_out_gjs)));
        }

        let right_w = if w < 310 { 84 } else { 104 };
        let split_x = (w - right_w - 4).max(40);
        SetTextColor(mem_dc, rgb_to_colorref(0xF2C96B));
        let mut left_w: Vec<u16> = summary.encode_utf16().collect();
        let mut lr = RECT {
            left: 8,
            top: 1,
            right: split_x,
            bottom: header_h,
        };
        DrawTextW(mem_dc, &mut left_w, &mut lr, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        let char_lbl = if w < 310 && p.character_label == "全部角色" {
            "全部"
        } else {
            p.character_label.as_str()
        };
        let tag = format!("{char_lbl} · {}s", p.avg_window_secs);
        SetTextColor(mem_dc, rgb_to_colorref(0x9A8E80));
        let mut right_w_buf: Vec<u16> = tag.encode_utf16().collect();
        let mut rr = RECT {
            left: split_x,
            top: 1,
            right: w - 8,
            bottom: header_h,
        };
        DrawTextW(mem_dc, &mut right_w_buf, &mut rr, DT_VCENTER | DT_SINGLELINE | DT_RIGHT | DT_END_ELLIPSIS);

        if !p.compact_mode && plot_h >= 34 {
            let scale_txt = format!("峰值 {}", fmt_rate(nice_max));
            SetTextColor(mem_dc, rgb_to_colorref(0x7C7062));
            let mut sw: Vec<u16> = scale_txt.encode_utf16().collect();
            let mut sr = RECT {
                left: plot_x + 2,
                top: plot_y,
                right: plot_x + 96,
                bottom: plot_y + 15,
            };
            DrawTextW(mem_dc, &mut sw, &mut sr, DT_SINGLELINE);
        }

        SelectObject(mem_dc, old_font);
        let _ = DeleteObject(hfont.into());

        // 修复 GDI DrawText 写入文字像素时清零 alpha 的行为
        for py in 1..header_h.min(h - 1) {
            for px in 1..(w - 1) {
                let px_ref = &mut slice[(py * w + px) as usize];
                if ((*px_ref >> 24) & 0xFF) == 0 && (*px_ref & 0x00FF_FFFF) != 0 {
                    *px_ref |= 0xFF00_0000;
                }
            }
        }
        if !p.compact_mode && plot_h >= 34 {
            for py in plot_y..(plot_y + 16).min(h - 1) {
                for px in plot_x..(plot_x + 98).min(w - 1) {
                    let px_ref = &mut slice[(py * w + px) as usize];
                    if ((*px_ref >> 24) & 0xFF) == 0 && (*px_ref & 0x00FF_FFFF) != 0 {
                        *px_ref |= 0xFF00_0000;
                    }
                }
            }
        }

        let src_pt = POINT { x: 0, y: 0 };
        let dst_pt = POINT {
            x: rect.x,
            y: rect.y,
        };
        let sz = SIZE { cx: w, cy: h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            state.hwnd,
            Some(screen_dc),
            Some(&dst_pt),
            Some(&sz),
            Some(mem_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

fn commit_drag(state: &mut GraphState, drag: DragState) {
    let _ = drag;
    let rect = state.payload.rect;
    state.recent_commit = Some((rect, Instant::now() + Duration::from_millis(800)));
    let _ = state.evt_tx.send(DpsGraphEvent::RectChanged(rect));
}

fn show_context_menu(hwnd: HWND) {
    let snap = STATE.with(|cell| {
        let g = cell.borrow();
        let st = g.as_ref()?;
        Some((
            st.payload.character_label.clone(),
            st.payload.available_characters.clone(),
            st.payload.avg_window_secs,
            st.payload.graph_span_secs,
            st.payload.compact_mode,
            st.payload.show_repairs,
            st.payload.show_cap,
            st.payload.lock_position,
        ))
    });
    let Some((label, chars, avg_w, span_s, compact, repairs, cap, locked)) = snap else {
        return;
    };

    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let all_flag = if label == "全部角色" {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, all_flag, MENU_ALL_CHARS, w!("全部角色汇总"));
        for (idx, ch) in chars.iter().take(12).enumerate() {
            let cw = crate::wide_null(ch);
            let flag = if ch == &label {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(menu, flag, MENU_CHAR_BASE + idx, PCWSTR(cw.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        for (id, secs, txt) in [
            (MENU_WIN_5, 5u32, w!("平滑窗口: 5 秒")),
            (MENU_WIN_10, 10, w!("平滑窗口: 10 秒")),
            (MENU_WIN_20, 20, w!("平滑窗口: 20 秒")),
            (MENU_WIN_30, 30, w!("平滑窗口: 30 秒")),
            (MENU_WIN_60, 60, w!("平滑窗口: 60 秒")),
        ] {
            let f = if avg_w == secs { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, f, id, txt);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (id, secs, txt) in [
            (MENU_SPAN_60, 60u32, w!("时间轴: 60 秒")),
            (MENU_SPAN_180, 180, w!("时间轴: 3 分钟")),
            (MENU_SPAN_300, 300, w!("时间轴: 5 分钟")),
        ] {
            let f = if span_s == secs { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, f, id, txt);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, if compact { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_TOGGLE_COMPACT, w!("紧凑模式"));
        let _ = AppendMenuW(menu, if repairs { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_TOGGLE_REPAIRS, w!("显示远程维修曲线"));
        let _ = AppendMenuW(menu, if cap { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_TOGGLE_CAP, w!("显示吸电/毁电曲线"));
        let _ = AppendMenuW(menu, if locked { MF_STRING | MF_CHECKED } else { MF_STRING }, MENU_TOGGLE_LOCK, w!("锁定位置"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_RESET, w!("清空统计"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_HIDE, w!("隐藏 DPS 浮窗"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), 0, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        let evt = match chosen.0 as usize {
            MENU_ALL_CHARS => Some(DpsGraphEvent::SetCharacterFilter(None)),
            id if (MENU_CHAR_BASE..MENU_CHAR_BASE + 12).contains(&id) => chars
                .get(id - MENU_CHAR_BASE)
                .cloned()
                .map(|c| DpsGraphEvent::SetCharacterFilter(Some(c))),
            MENU_WIN_5 => Some(DpsGraphEvent::SetAvgWindow(5)),
            MENU_WIN_10 => Some(DpsGraphEvent::SetAvgWindow(10)),
            MENU_WIN_20 => Some(DpsGraphEvent::SetAvgWindow(20)),
            MENU_WIN_30 => Some(DpsGraphEvent::SetAvgWindow(30)),
            MENU_WIN_60 => Some(DpsGraphEvent::SetAvgWindow(60)),
            MENU_SPAN_60 => Some(DpsGraphEvent::SetGraphSpan(60)),
            MENU_SPAN_180 => Some(DpsGraphEvent::SetGraphSpan(180)),
            MENU_SPAN_300 => Some(DpsGraphEvent::SetGraphSpan(300)),
            MENU_TOGGLE_COMPACT => Some(DpsGraphEvent::ToggleCompact),
            MENU_TOGGLE_REPAIRS => Some(DpsGraphEvent::ToggleRepairs),
            MENU_TOGGLE_CAP => Some(DpsGraphEvent::ToggleCap),
            MENU_TOGGLE_LOCK => Some(DpsGraphEvent::ToggleLock),
            MENU_RESET => Some(DpsGraphEvent::ResetStats),
            MENU_HIDE => Some(DpsGraphEvent::HideRequested),
            _ => None,
        };
        if let Some(ev) = evt {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    let _ = st.evt_tx.send(ev);
                }
            });
        }
    }
}

unsafe extern "system" fn dps_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let is_resize = STATE.with(|cell| {
                    let g = cell.borrow();
                    let Some(st) = g.as_ref() else {
                        return false;
                    };
                    if st.payload.lock_position {
                        return false;
                    }
                    let r = st.payload.rect;
                    pt.x >= r.right() - 14 && pt.y >= r.bottom() - 14
                });
                let cursor_id = if is_resize { IDC_SIZENWSE } else { IDC_ARROW };
                if let Ok(cursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe {
                        SetCursor(Some(cursor));
                    }
                }
                LRESULT(1)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_RBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let started = STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let st = g.as_mut()?;
                let r = st.payload.rect;
                let near_edge =
                    (pt.x >= r.right() - 14 && pt.y >= r.bottom() - 14) && !st.payload.lock_position;
                st.drag = Some(DragState {
                    kind: if near_edge {
                        DragKind::ResizeBottomRight
                    } else {
                        DragKind::Move
                    },
                    start_cursor: pt,
                    start_rect: r,
                    moved: false,
                });
                Some(())
            });
            if started.is_some() {
                unsafe { SetCapture(hwnd) };
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else {
                    return;
                };
                if st.payload.lock_position {
                    return;
                }
                let Some(drag) = st.drag.as_mut() else {
                    return;
                };
                let dx = pt.x - drag.start_cursor.x;
                let dy = pt.y - drag.start_cursor.y;
                if dx.abs() > 4 || dy.abs() > 4 {
                    drag.moved = true;
                }
                if !drag.moved {
                    return;
                }
                let start = drag.start_rect;
                match drag.kind {
                    DragKind::Move => {
                        let raw = PixelRect::new(start.x + dx, start.y + dy, start.width, start.height);
                        let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                        st.payload.rect = if shift_down {
                            raw
                        } else {
                            layout::snap_rect(
                                raw,
                                &st.payload.snap_peers,
                                &st.payload.monitors,
                                10,
                                st.payload.snap_gap_px,
                            )
                            .0
                        };
                    }
                    DragKind::ResizeBottomRight => {
                        st.payload.rect = PixelRect::new(
                            start.x,
                            start.y,
                            (start.width as i32 + dx).clamp(220, 960) as u32,
                            (start.height as i32 + dy).clamp(54, 480) as u32,
                        );
                    }
                }
                render_graph(st);
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let open_menu = STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let st = g.as_mut()?;
                let drag = st.drag.take()?;
                if drag.moved {
                    commit_drag(st, drag);
                    None
                } else {
                    Some(())
                }
            });
            let _ = unsafe { ReleaseCapture() };
            if open_menu.is_some() {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut()
                    && let Some(drag) = st.drag.take()
                    && drag.moved
                {
                    commit_drag(st, drag);
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn apply_sync(st: &mut GraphState, mut payload: DpsGraphPayload) {
    let now = Instant::now();
    if st.recent_commit.as_ref().is_some_and(|(_, exp)| *exp <= now) {
        st.recent_commit = None;
    }
    if st.drag.is_some() {
        payload.rect = st.payload.rect;
    } else if let Some((committed, _)) = st.recent_commit {
        if payload.rect == committed {
            st.recent_commit = None;
        } else {
            payload.rect = committed;
        }
    }
    payload.rect = layout::clamp_rect_to_monitors(payload.rect, &payload.monitors);

    if st.payload == payload {
        return;
    }
    st.payload = payload;
    render_graph(st);
}

fn run_thread(
    ctrl_rx: Receiver<DpsGraphPayload>,
    evt_tx: Sender<DpsGraphEvent>,
    ready_tx: Sender<Result<(u32, isize), String>>,
) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        let _ = ready_tx.send(Err("GetModuleHandleW 失败".to_owned()));
        return;
    };
    let class_name = crate::wide_null(DPS_CLASS);
    let hwnd = unsafe {
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(dps_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hCursor: arrow,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            PCWSTR(class_name.as_ptr()),
            w!(""),
            WS_POPUP,
            20,
            220,
            380,
            175,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else {
        let _ = ready_tx.send(Err("创建 DPS 曲线浮窗失败".to_owned()));
        return;
    };

    STATE.with(|cell| {
        *cell.borrow_mut() = Some(GraphState {
            hwnd,
            payload: default_payload(),
            drag: None,
            recent_commit: None,
            evt_tx,
        });
    });

    let _ = ready_tx.send(Ok((thread_id, hwnd.0 as isize)));

    let mut msg = MSG::default();
    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        if msg.message == WM_SYNC_DPS {
            let mut latest = None;
            while let Ok(p) = ctrl_rx.try_recv() {
                latest = Some(p);
            }
            if let Some(p) = latest {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        apply_sync(st, p);
                    }
                });
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().take() {
            unsafe {
                let _ = DestroyWindow(st.hwnd);
            }
        }
    });
}
