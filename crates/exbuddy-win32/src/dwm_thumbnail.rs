//! DWM 实时缩略图窗口管理器（纯 Win32 `WS_POPUP` + `DwmRegisterThumbnail` + 分层 GDI 标题/闪烁叠层）。
//!
//! 特点：
//! - 不抢焦点（`WS_EX_NOACTIVATE` + `WM_MOUSEACTIVATE => MA_NOACTIVATE`），不进任务栏/Alt+Tab；
//! - 左键按下立即激活对应 EVE 客户端，`Ctrl+左键` 最小化；
//! - 右键拖拽移动（自动 `0px` 像素磁吸，按住 `Shift` 临时关闭吸附），边缘 12px 内拖动缩放；
//! - 右键短点击弹出原生快捷菜单（切换、最小化、跳过循环、全部隐藏）；
//! - 战斗受击或外部 Agent 推入 `trigger_alert` 时绘制高亮闪烁边框与淡色遮罩。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use exbuddy_core::{MonitorInfo, PixelRect, layout};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    DWM_THUMBNAIL_PROPERTIES, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FillRect, FrameRect, GetDC, HBRUSH, PS_SOLID,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST,
    HTTRANSPARENT, IDC_ARROW, IDC_SIZENWSE, KillTimer, LoadCursorW, MA_NOACTIVATE, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::activation;

const THUMB_CLASS: &str = "EXBuddy.Thumbnail";
const OVERLAY_CLASS: &str = "EXBuddy.ThumbnailOverlay";
const WM_SYNC_STATE: u32 = WM_APP + 0x51;
const WM_TRIGGER_ALERT: u32 = WM_APP + 0x52;

const MENU_SWITCH: usize = 2001;
const MENU_MINIMIZE: usize = 2002;
const MENU_TOGGLE_SKIP: usize = 2003;
const MENU_HIDE_ALL: usize = 2004;

/// 单个要显示的缩略图条目。
#[derive(Debug, Clone)]
pub struct ThumbnailItem {
    /// 槽位 ID。
    pub slot_id: String,
    /// 目标 EVE 客户端 HWND。
    pub target_hwnd: isize,
    /// 显示标题（如 `"S1 · Pilot One"`）。
    pub title: String,
    /// 物理像素位置与尺寸。
    pub rect: PixelRect,
    /// 槽位高亮颜色（`#RRGGBB`）。
    pub highlight_color: String,
    /// 当前是否处于前台激活状态。
    pub is_active: bool,
    /// 缩略图左下角可选精简 DPS 行（例如 `"OUT 512 (α1.2k) · IN 240"`）。
    pub dps_line: Option<String>,
    /// 缩略图底部可选 45 秒迷你双色曲线 `(out_dps, in_dps)`（为空时不绘制）。
    pub dps_sparkline: Vec<(f32, f32)>,
    /// 是否被标记跳过循环。
    pub is_skipped: bool,
}

/// 同步到缩略图线程的完整快照。
#[derive(Debug, Clone)]
pub struct ThumbnailSyncPayload {
    /// 是否显示全部缩略图。
    pub visible: bool,
    /// 是否置顶。
    pub always_on_top: bool,
    /// 锁定布局（禁止拖动和缩放）。
    pub lock_layout: bool,
    /// 同步缩放全部槽位。
    pub sync_resize: bool,
    /// 切窗时自动最小化其他 EVE 客户端。
    pub minimize_inactive_on_switch: bool,
    /// 是否绘制标题。
    pub show_title: bool,
    /// 边框粗细（0～6）。
    pub border_thickness: u32,
    /// 吸附间距（默认 `0px`）。
    pub snap_gap_px: i32,
    /// 未悬停不透明度（0.25～1.0）。
    pub opacity: f32,
    /// 显示器列表（用于磁吸）。
    pub monitors: Vec<MonitorInfo>,
    /// 额外参与磁吸的矩形（例如功能窗 / DPS 曲线浮窗）。
    pub extra_snap_rects: Vec<PixelRect>,
    /// 全部待呈现缩略图。
    pub items: Vec<ThumbnailItem>,
}

/// 缩略图线程回传给主协调器的事件。
#[derive(Debug, Clone)]
pub enum ThumbnailEvent {
    /// 用户拖拽移动或缩放了某个槽位。
    SlotRectChanged {
        /// 槽位 ID。
        slot_id: String,
        /// 新矩形。
        rect: PixelRect,
    },
    /// 用户在同步缩放模式下调整了尺寸。
    SlotsResized {
        /// 新宽度。
        width: u32,
        /// 新高度。
        height: u32,
    },
    /// 右键菜单切换「跳过循环」。
    ToggleSkipSlot {
        /// 槽位 ID。
        slot_id: String,
    },
    /// 右键菜单点击「全部隐藏」。
    HideAllRequested,
    /// 用户左键点击切换到了某个客户端。
    Activated {
        /// 槽位 ID。
        slot_id: String,
        /// 客户端 HWND。
        target_hwnd: isize,
    },
}

#[derive(Debug, Clone)]
struct AlertState {
    color_rgb: u32,
    until: Instant,
}

enum ControlMsg {
    Sync(ThumbnailSyncPayload),
    Alert {
        slot_id: String,
        color_rgb: u32,
        duration_secs: f32,
    },
}

/// DWM 缩略图服务句柄。
pub struct ThumbnailServiceHandle {
    thread_id: u32,
    ctrl_tx: Sender<ControlMsg>,
    join: Option<JoinHandle<()>>,
}

impl ThumbnailServiceHandle {
    /// 启动 DWM 缩略图后台线程，返回句柄与事件接收端。
    pub fn start() -> Result<(Self, Receiver<ThumbnailEvent>), String> {
        let (ctrl_tx, ctrl_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();

        let join = thread::Builder::new()
            .name("exbuddy-thumbs".to_owned())
            .spawn(move || run_thread(ctrl_rx, evt_tx, ready_tx))
            .map_err(|e| format!("启动 DWM 缩略图线程失败: {e}"))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_| "DWM 缩略图线程提前退出".to_owned())??;
        Ok((
            Self {
                thread_id,
                ctrl_tx,
                join: Some(join),
            },
            evt_rx,
        ))
    }

    /// 推送最新缩略图呈现状态。
    pub fn sync_state(&self, payload: ThumbnailSyncPayload) {
        let _ = self.ctrl_tx.send(ControlMsg::Sync(payload));
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_SYNC_STATE, WPARAM(0), LPARAM(0));
        }
    }

    /// 触发指定槽位的高亮闪烁提醒。
    pub fn trigger_alert(&self, slot_id: impl Into<String>, hex_color: &str, duration_secs: f32) {
        let color_rgb = parse_hex_rgb(hex_color);
        let _ = self.ctrl_tx.send(ControlMsg::Alert {
            slot_id: slot_id.into(),
            color_rgb,
            duration_secs: duration_secs.clamp(0.5, 15.0),
        });
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_TRIGGER_ALERT, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for ThumbnailServiceHandle {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct Entry {
    item: ThumbnailItem,
    thumb_hwnd: HWND,
    overlay_hwnd: HWND,
    dwm_thumb: isize,
    alert: Option<AlertState>,
}

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    ResizeBottomRight,
}

struct DragState {
    slot_id: String,
    kind: DragKind,
    start_cursor: POINT,
    start_rect: PixelRect,
    moved: bool,
}

struct Manager {
    settings: ThumbnailSyncPayload,
    entries: HashMap<String, Entry>,
    hwnd_to_slot: HashMap<usize, String>,
    drag: Option<DragState>,
    recent_commits: HashMap<String, (PixelRect, Instant)>,
    evt_tx: Sender<ThumbnailEvent>,
}

fn commit_drag(mgr: &mut Manager, drag: DragState) {
    let Some(entry) = mgr.entries.get(&drag.slot_id) else {
        return;
    };
    let expires = Instant::now() + Duration::from_millis(800);
    match drag.kind {
        DragKind::Move => {
            let rect = entry.item.rect;
            mgr.recent_commits
                .insert(drag.slot_id.clone(), (rect, expires));
            let _ = mgr.evt_tx.send(ThumbnailEvent::SlotRectChanged {
                slot_id: drag.slot_id,
                rect,
            });
        }
        DragKind::ResizeBottomRight => {
            let rect = entry.item.rect;
            if mgr.settings.sync_resize {
                for (id, e) in &mgr.entries {
                    mgr.recent_commits
                        .insert(id.clone(), (e.item.rect, expires));
                }
                let _ = mgr.evt_tx.send(ThumbnailEvent::SlotsResized {
                    width: rect.width,
                    height: rect.height,
                });
            } else {
                mgr.recent_commits
                    .insert(drag.slot_id.clone(), (rect, expires));
                let _ = mgr.evt_tx.send(ThumbnailEvent::SlotRectChanged {
                    slot_id: drag.slot_id,
                    rect,
                });
            }
        }
    }
}

thread_local! {
    static MANAGER: RefCell<Option<Manager>> = const { RefCell::new(None) };
}

fn parse_hex_rgb(hex: &str) -> u32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6
        && let Ok(val) = u32::from_str_radix(clean, 16)
    {
        return val;
    }
    0xD9A640
}

#[allow(clippy::too_many_arguments)]
fn draw_line_argb(
    slice: &mut [u32],
    w: i32,
    h: i32,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    argb: u32,
) {
    let a = (argb >> 24) & 0xFF;
    let r = (((argb >> 16) & 0xFF) * a) / 255;
    let g = (((argb >> 8) & 0xFF) * a) / 255;
    let b = ((argb & 0xFF) * a) / 255;
    let px_val = (a << 24) | (r << 16) | (g << 8) | b;

    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;

    loop {
        if x0 >= 0 && x0 < w && y0 >= 0 && y0 < h {
            slice[(y0 * w + x0) as usize] = px_val;
            if y0 + 1 < h {
                slice[((y0 + 1) * w + x0) as usize] = px_val;
            }
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            if x0 == x1 {
                break;
            }
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            if y0 == y1 {
                break;
            }
            err += dx;
            y0 += sy;
        }
    }
}

fn rgb_to_colorref(rgb: u32) -> COLORREF {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    COLORREF((b << 16) | (g << 8) | r)
}

fn create_window_pair(rect: PixelRect, topmost: bool) -> Option<(HWND, HWND)> {
    let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
    let thumb_class = crate::wide_null(THUMB_CLASS);
    let overlay_class = crate::wide_null(OVERLAY_CLASS);
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if topmost {
        ex |= WS_EX_TOPMOST;
    }
    let thumb_hwnd = unsafe {
        CreateWindowExW(
            ex,
            PCWSTR(thumb_class.as_ptr()),
            w!(""),
            WS_POPUP,
            rect.x,
            rect.y,
            rect.width as i32,
            rect.height as i32,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;

    let overlay_ex = ex | WS_EX_LAYERED | WS_EX_TRANSPARENT;
    let overlay_hwnd = unsafe {
        CreateWindowExW(
            overlay_ex,
            PCWSTR(overlay_class.as_ptr()),
            w!(""),
            WS_POPUP,
            rect.x,
            rect.y,
            rect.width as i32,
            rect.height as i32,
            Some(thumb_hwnd),
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;

    Some((thumb_hwnd, overlay_hwnd))
}

fn destroy_entry(entry: &Entry) {
    unsafe {
        if entry.dwm_thumb != 0 {
            let _ = DwmUnregisterThumbnail(entry.dwm_thumb);
        }
        let _ = DestroyWindow(entry.overlay_hwnd);
        let _ = DestroyWindow(entry.thumb_hwnd);
    }
}

fn update_dwm_props(entry: &Entry, rect: PixelRect, opacity: f32, visible: bool) {
    if entry.dwm_thumb == 0 {
        return;
    }
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_VISIBLE
            | DWM_TNP_OPACITY
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT {
            left: 0,
            top: 0,
            right: rect.width as i32,
            bottom: rect.height as i32,
        },
        opacity: (opacity.clamp(0.25, 1.0) * 255.0) as u8,
        fVisible: visible.into(),
        fSourceClientAreaOnly: true.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(entry.dwm_thumb, &props);
    }
}

fn position_pair(entry: &Entry, rect: PixelRect, topmost: bool, show: bool) {
    let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            entry.thumb_hwnd,
            Some(insert_after),
            rect.x,
            rect.y,
            rect.width as i32,
            rect.height as i32,
            SWP_NOACTIVATE,
        );
        let _ = SetWindowPos(
            entry.overlay_hwnd,
            Some(insert_after),
            rect.x,
            rect.y,
            rect.width as i32,
            rect.height as i32,
            SWP_NOACTIVATE,
        );
        let cmd = if show { SW_SHOWNOACTIVATE } else { SW_HIDE };
        let _ = ShowWindow(entry.thumb_hwnd, cmd);
        let _ = ShowWindow(entry.overlay_hwnd, cmd);
    }
}

fn paint_overlay(entry: &Entry, show_title: bool, border_thickness: u32, now: Instant) {
    let rect = entry.item.rect;
    let w = rect.width as i32;
    let h = rect.height as i32;
    if w <= 4 || h <= 4 {
        return;
    }

    let alert_alpha = entry.alert.as_ref().and_then(|a| {
        if now >= a.until {
            return None;
        }
        let rem = (a.until - now).as_secs_f32();
        let pulse = (rem * 6.0).sin().abs();
        Some((a.color_rgb, (0.35 + 0.65 * pulse).clamp(0.0, 1.0)))
    });

    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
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
        let pixel_count = (w * h) as usize;
        let slice = std::slice::from_raw_parts_mut(bits.cast::<u32>(), pixel_count);
        slice.fill(0);

        // 1. 标题底条（左上角半透明黑曜底）
        let title_h = if show_title { 22 } else { 0 };
        if show_title && w > 24 && h > title_h {
            let bar_w = w.clamp(80, 260);
            for py in 2..(2 + title_h).min(h - 2) {
                for px in 2..(2 + bar_w).min(w - 2) {
                    // premultiplied dark obsidian (#0b0807 @ ~78% alpha)
                    slice[(py * w + px) as usize] = (200 << 24) | (8 << 16) | (6 << 8) | 5;
                }
            }

            let font_name = crate::wide_null("Microsoft YaHei UI");
            let hfont = CreateFontW(
                14,
                0,
                0,
                0,
                if entry.item.is_active { 700 } else { 500 },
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
            let text_col = if entry.item.is_active {
                0xF2C96B // EXFA 亮金
            } else if entry.item.is_skipped {
                0x9A8E80
            } else {
                0xE8E0D4
            };
            SetTextColor(mem_dc, rgb_to_colorref(text_col));
            let mut title_wide: Vec<u16> = entry.item.title.encode_utf16().collect();
            let mut tr = RECT {
                left: 8,
                top: 2,
                right: bar_w - 4,
                bottom: 2 + title_h,
            };
            DrawTextW(mem_dc, &mut title_wide, &mut tr, windows::Win32::Graphics::Gdi::DT_VCENTER | windows::Win32::Graphics::Gdi::DT_SINGLELINE | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS);
            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(hfont.into());

            // GDI DrawText 会将文字像素的 alpha 通道写成 0，修正标题区域内非零 RGB 的 alpha。
            for py in 2..(2 + title_h).min(h - 2) {
                for px in 2..(2 + bar_w).min(w - 2) {
                    let p = &mut slice[(py * w + px) as usize];
                    let a = (*p >> 24) & 0xFF;
                    if a == 0 && (*p & 0x00FF_FFFF) != 0 {
                        *p |= 0xFF00_0000;
                    }
                }
            }
        }

        // 1b. 底部可选实时 DPS 叠加（迷你双色曲线 + 数字 / 仅数字角标 / 关闭）
        let draw_spark = !entry.item.dps_sparkline.is_empty() && w > 96 && h > 64;
        if draw_spark {
            let panel_h = 38;
            let panel_w = (w - 6).clamp(80, 320);
            let x0 = 3;
            let y0 = h - panel_h - 3;
            let y1 = h - 3;
            for py in y0..y1 {
                for px in x0..(x0 + panel_w).min(w - 2) {
                    slice[(py * w + px) as usize] = (206 << 24) | (8 << 16) | (6 << 8) | 5;
                }
            }
            // 上半区绘制双色折线（输出: 翠绿 0xFF54D182，承伤: 珊瑚红 0xFFF06565）
            let gx0 = x0 + 3;
            let gw = (panel_w - 6).max(8);
            let gy_top = y0 + 3;
            let gh = 18;
            let max_val = entry
                .item
                .dps_sparkline
                .iter()
                .fold(1.0f32, |acc, &(o, i)| acc.max(o).max(i));
            let n = entry.item.dps_sparkline.len();
            if n >= 2 {
                for i in 1..n {
                    let (o0, i0) = entry.item.dps_sparkline[i - 1];
                    let (o1, i1) = entry.item.dps_sparkline[i];
                    let px0 = gx0 + ((i - 1) as i32 * (gw - 1)) / (n as i32 - 1);
                    let px1 = gx0 + (i as i32 * (gw - 1)) / (n as i32 - 1);
                    let oy0 = gy_top + gh - ((o0 / max_val).clamp(0.0, 1.0) * gh as f32).round() as i32;
                    let oy1 = gy_top + gh - ((o1 / max_val).clamp(0.0, 1.0) * gh as f32).round() as i32;
                    let iy0 = gy_top + gh - ((i0 / max_val).clamp(0.0, 1.0) * gh as f32).round() as i32;
                    let iy1 = gy_top + gh - ((i1 / max_val).clamp(0.0, 1.0) * gh as f32).round() as i32;
                    draw_line_argb(slice, w, h, px0, iy0, px1, iy1, 0xFFF0_6565);
                    draw_line_argb(slice, w, h, px0, oy0, px1, oy1, 0xFF54_D182);
                }
            }
            if let Some(dps_text) = entry.item.dps_line.as_deref()
                && !dps_text.is_empty()
            {
                let font_name = crate::wide_null("Microsoft YaHei UI");
                let hfont = CreateFontW(
                    12,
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
                SetTextColor(mem_dc, rgb_to_colorref(0xF2C96B));
                let mut dw: Vec<u16> = dps_text.encode_utf16().collect();
                let mut dr = RECT {
                    left: x0 + 4,
                    top: y0 + 21,
                    right: (x0 + panel_w - 4).min(w - 2),
                    bottom: y1,
                };
                DrawTextW(
                    mem_dc,
                    &mut dw,
                    &mut dr,
                    windows::Win32::Graphics::Gdi::DT_VCENTER
                        | windows::Win32::Graphics::Gdi::DT_SINGLELINE
                        | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
                );
                SelectObject(mem_dc, old_font);
                let _ = DeleteObject(hfont.into());
                for py in (y0 + 21)..y1 {
                    for px in x0..(x0 + panel_w).min(w - 2) {
                        let p = &mut slice[(py * w + px) as usize];
                        let a = (*p >> 24) & 0xFF;
                        if a == 0 && (*p & 0x00FF_FFFF) != 0 {
                            *p |= 0xFF00_0000;
                        }
                    }
                }
            }
        } else if let Some(dps_text) = entry.item.dps_line.as_deref()
            && !dps_text.is_empty()
            && w > 80
            && h > 48
        {
            let pill_h = 19;
            let pill_w = (w - 8).min(240);
            let y0 = h - pill_h - 3;
            let y1 = h - 3;
            for py in y0..y1 {
                for px in 4..(4 + pill_w).min(w - 2) {
                    slice[(py * w + px) as usize] = (200 << 24) | (8 << 16) | (6 << 8) | 5;
                }
            }
            let font_name = crate::wide_null("Microsoft YaHei UI");
            let hfont = CreateFontW(
                12,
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
            SetTextColor(mem_dc, rgb_to_colorref(0xF2C96B));
            let mut dw: Vec<u16> = dps_text.encode_utf16().collect();
            let mut dr = RECT {
                left: 8,
                top: y0,
                right: 4 + pill_w - 4,
                bottom: y1,
            };
            DrawTextW(
                mem_dc,
                &mut dw,
                &mut dr,
                windows::Win32::Graphics::Gdi::DT_VCENTER
                    | windows::Win32::Graphics::Gdi::DT_SINGLELINE
                    | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
            );
            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(hfont.into());
            for py in y0..y1 {
                for px in 4..(4 + pill_w).min(w - 2) {
                    let p = &mut slice[(py * w + px) as usize];
                    let a = (*p >> 24) & 0xFF;
                    if a == 0 && (*p & 0x00FF_FFFF) != 0 {
                        *p |= 0xFF00_0000;
                    }
                }
            }
        }

        // 2. 战斗/外部提醒闪烁遮罩
        if let Some((alert_rgb, alpha)) = alert_alpha {
            let a = (alpha * 85.0) as u32;
            let r = (((alert_rgb >> 16) & 0xFF) * a / 255) & 0xFF;
            let g = (((alert_rgb >> 8) & 0xFF) * a / 255) & 0xFF;
            let b = ((alert_rgb & 0xFF) * a / 255) & 0xFF;
            let wash = (a << 24) | (r << 16) | (g << 8) | b;
            let brush = CreateSolidBrush(rgb_to_colorref(alert_rgb));
            let _ = brush;
            for py in 0..h {
                for px in 0..w {
                    let idx = (py * w + px) as usize;
                    if slice[idx] == 0 {
                        slice[idx] = wash;
                    }
                }
            }
            let _ = DeleteObject(brush.into());
        }

        // 3. 边框（提醒色 > 活动槽位高亮色 > 暗金细边框）
        let (border_rgb, thickness) = if let Some((rgb, _)) = alert_alpha {
            (rgb, border_thickness.max(3))
        } else if entry.item.is_active {
            (parse_hex_rgb(&entry.item.highlight_color), border_thickness.max(2))
        } else {
            (0x3A2E24, border_thickness.max(1))
        };
        if thickness > 0 {
            let pen = CreatePen(PS_SOLID, 1, rgb_to_colorref(border_rgb));
            let brush = CreateSolidBrush(rgb_to_colorref(border_rgb));
            for t in 0..(thickness as i32) {
                let r = RECT {
                    left: t,
                    top: t,
                    right: w - t,
                    bottom: h - t,
                };
                FrameRect(mem_dc, &r, brush);
            }
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(pen.into());

            // 强制边框像素为不透明（GDI FrameRect 会将 alpha 清 0）
            let ti = thickness as i32;
            let br = ((border_rgb >> 16) & 0xFF) | (0xFF << 24);
            let _ = br;
            let opaque_px = (0xFFu32 << 24)
                | (((border_rgb >> 16) & 0xFF) << 16)
                | (((border_rgb >> 8) & 0xFF) << 8)
                | (border_rgb & 0xFF);
            for py in 0..h {
                for px in 0..w {
                    if py < ti || py >= h - ti || px < ti || px >= w - ti {
                        slice[(py * w + px) as usize] = opaque_px;
                    }
                }
            }
        }

        // 补满已绘制但 alpha 为 0 的像素
        let _ = FillRect;

        let src_pt = POINT { x: 0, y: 0 };
        let dst_pt = POINT { x: rect.x, y: rect.y };
        let sz = SIZE { cx: w, cy: h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            entry.overlay_hwnd,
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

fn apply_sync(mgr: &mut Manager, payload: ThumbnailSyncPayload) {
    let dragging_slot = mgr.drag.as_ref().map(|d| d.slot_id.clone());
    mgr.settings = payload;
    let live: std::collections::HashSet<String> = mgr
        .settings
        .items
        .iter()
        .map(|i| i.slot_id.clone())
        .collect();

    let to_remove: Vec<String> = mgr
        .entries
        .keys()
        .filter(|id| !live.contains(*id))
        .cloned()
        .collect();
    for id in to_remove {
        if let Some(entry) = mgr.entries.remove(&id) {
            mgr.hwnd_to_slot.remove(&(entry.thumb_hwnd.0 as usize));
            destroy_entry(&entry);
        }
    }

    let now = Instant::now();
    mgr.recent_commits.retain(|_, (_, exp)| *exp > now);
    for item in &mgr.settings.items {
        let mut rect = item.rect;
        if dragging_slot.as_deref() == Some(item.slot_id.as_str())
            && let Some(existing) = mgr.entries.get(&item.slot_id)
        {
            // 正在拖动该槽位时保留当前窗口位置，避免外部轮询拉回。
            rect = existing.item.rect;
        } else if let Some(&(committed, _)) = mgr.recent_commits.get(&item.slot_id) {
            if item.rect == committed {
                mgr.recent_commits.remove(&item.slot_id);
            } else {
                // 刚提交的拖拽/缩放尚未完成回写前，忽略过期轮询快照避免闪回。
                rect = committed;
            }
        }
        let target_hwnd_changed = mgr
            .entries
            .get(&item.slot_id)
            .is_some_and(|e| e.item.target_hwnd != item.target_hwnd);
        if target_hwnd_changed && let Some(old) = mgr.entries.remove(&item.slot_id) {
            mgr.hwnd_to_slot.remove(&(old.thumb_hwnd.0 as usize));
            destroy_entry(&old);
        }

        let entry = match mgr.entries.entry(item.slot_id.clone()) {
            std::collections::hash_map::Entry::Occupied(e) => {
                let entry = e.into_mut();
                entry.item = item.clone();
                entry.item.rect = rect;
                entry
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                let Some((thumb_hwnd, overlay_hwnd)) =
                    create_window_pair(rect, mgr.settings.always_on_top)
                else {
                    continue;
                };
                let target = HWND(item.target_hwnd as *mut c_void);
                let dwm_thumb = unsafe { DwmRegisterThumbnail(thumb_hwnd, target) }.unwrap_or(0);
                mgr.hwnd_to_slot
                    .insert(thumb_hwnd.0 as usize, item.slot_id.clone());
                slot.insert(Entry {
                    item: item.clone(),
                    thumb_hwnd,
                    overlay_hwnd,
                    dwm_thumb,
                    alert: None,
                })
            }
        };

        position_pair(entry, rect, mgr.settings.always_on_top, mgr.settings.visible);
        update_dwm_props(entry, rect, mgr.settings.opacity, mgr.settings.visible);
        if mgr.settings.visible {
            paint_overlay(entry, mgr.settings.show_title, mgr.settings.border_thickness, now);
        }
    }
}

fn show_thumb_menu(hwnd: HWND, slot_id: String) {
    let target_info = MANAGER.with(|cell| {
        let mgr = cell.borrow();
        let mgr = mgr.as_ref()?;
        let entry = mgr.entries.get(&slot_id)?;
        Some((entry.item.target_hwnd, entry.item.is_skipped))
    });
    let Some((target_hwnd, is_skipped)) = target_info else {
        return;
    };

    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SWITCH, w!("切换至此客户端"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_MINIMIZE, w!("最小化"));
        let skip_text = if is_skipped {
            w!("恢复参与循环")
        } else {
            w!("跳过循环")
        };
        let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE_SKIP, skip_text);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_HIDE_ALL, w!("隐藏全部缩略图"));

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

        match chosen.0 as usize {
            MENU_SWITCH => {
                let _ = activation::activate_window(target_hwnd);
            }
            MENU_MINIMIZE => {
                activation::minimize_window(target_hwnd);
            }
            MENU_TOGGLE_SKIP => {
                MANAGER.with(|cell| {
                    if let Some(mgr) = cell.borrow().as_ref() {
                        let _ = mgr
                            .evt_tx
                            .send(ThumbnailEvent::ToggleSkipSlot { slot_id });
                    }
                });
            }
            MENU_HIDE_ALL => {
                MANAGER.with(|cell| {
                    if let Some(mgr) = cell.borrow().as_ref() {
                        let _ = mgr.evt_tx.send(ThumbnailEvent::HideAllRequested);
                    }
                });
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn thumb_wnd_proc(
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
                let is_resize = MANAGER.with(|cell| {
                    let mgr = cell.borrow();
                    let Some(mgr) = mgr.as_ref() else {
                        return false;
                    };
                    if mgr.settings.lock_layout {
                        return false;
                    }
                    let Some(slot_id) = mgr.hwnd_to_slot.get(&(hwnd.0 as usize)) else {
                        return false;
                    };
                    let Some(entry) = mgr.entries.get(slot_id) else {
                        return false;
                    };
                    let r = entry.item.rect;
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
        WM_LBUTTONDOWN => {
            let ctrl_down = unsafe { (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0 };
            let action = MANAGER.with(|cell| {
                let mgr = cell.borrow();
                let mgr = mgr.as_ref()?;
                let slot_id = mgr.hwnd_to_slot.get(&(hwnd.0 as usize))?.clone();
                let entry = mgr.entries.get(&slot_id)?;
                let others: Vec<isize> = mgr
                    .entries
                    .values()
                    .filter(|e| e.item.target_hwnd != entry.item.target_hwnd)
                    .map(|e| e.item.target_hwnd)
                    .collect();
                Some((
                    slot_id,
                    entry.item.target_hwnd,
                    mgr.settings.minimize_inactive_on_switch,
                    others,
                ))
            });
            if let Some((slot_id, target, min_others, others)) = action {
                if ctrl_down {
                    activation::minimize_window(target);
                } else {
                    let _ = activation::activate_window(target);
                    if min_others {
                        for other in others {
                            activation::minimize_window(other);
                        }
                    }
                    MANAGER.with(|cell| {
                        if let Some(mgr) = cell.borrow().as_ref() {
                            let _ = mgr.evt_tx.send(ThumbnailEvent::Activated {
                                slot_id,
                                target_hwnd: target,
                            });
                        }
                    });
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let started = MANAGER.with(|cell| {
                let mut mgr_opt = cell.borrow_mut();
                let mgr = mgr_opt.as_mut()?;
                let slot_id = mgr.hwnd_to_slot.get(&(hwnd.0 as usize))?.clone();
                let entry = mgr.entries.get(&slot_id)?;
                let r = entry.item.rect;
                let near_edge =
                    (pt.x >= r.right() - 14 && pt.y >= r.bottom() - 14) && !mgr.settings.lock_layout;
                mgr.drag = Some(DragState {
                    slot_id,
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
            let shift_down = unsafe { (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0 };
            MANAGER.with(|cell| {
                let mut mgr_opt = cell.borrow_mut();
                let Some(mgr) = mgr_opt.as_mut() else {
                    return;
                };
                if mgr.settings.lock_layout {
                    return;
                }
                let Some(drag) = mgr.drag.as_mut() else {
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
                let slot_id = drag.slot_id.clone();
                let kind = drag.kind;
                let start_rect = drag.start_rect;
                match kind {
                    DragKind::Move => {
                        let raw = PixelRect::new(
                            start_rect.x + dx,
                            start_rect.y + dy,
                            start_rect.width,
                            start_rect.height,
                        );
                        let rect = if shift_down {
                            raw
                        } else {
                            let others: Vec<PixelRect> = mgr
                                .entries
                                .iter()
                                .filter(|(id, _)| id.as_str() != slot_id.as_str())
                                .map(|(_, e)| e.item.rect)
                                .chain(mgr.settings.extra_snap_rects.iter().copied())
                                .collect();
                            layout::snap_rect(
                                raw,
                                &others,
                                &mgr.settings.monitors,
                                10,
                                mgr.settings.snap_gap_px,
                            )
                            .0
                        };
                        if let Some(entry) = mgr.entries.get_mut(&slot_id) {
                            entry.item.rect = rect;
                            position_pair(entry, rect, mgr.settings.always_on_top, true);
                            update_dwm_props(entry, rect, mgr.settings.opacity, true);
                            paint_overlay(
                                entry,
                                mgr.settings.show_title,
                                mgr.settings.border_thickness,
                                Instant::now(),
                            );
                        }
                    }
                    DragKind::ResizeBottomRight => {
                        let new_w = (start_rect.width as i32 + dx).clamp(120, 1920) as u32;
                        let new_h = (start_rect.height as i32 + dy).clamp(68, 1080) as u32;
                        let now = Instant::now();
                        if mgr.settings.sync_resize {
                            for entry in mgr.entries.values_mut() {
                                entry.item.rect.width = new_w;
                                entry.item.rect.height = new_h;
                                position_pair(
                                    entry,
                                    entry.item.rect,
                                    mgr.settings.always_on_top,
                                    true,
                                );
                                update_dwm_props(entry, entry.item.rect, mgr.settings.opacity, true);
                                paint_overlay(
                                    entry,
                                    mgr.settings.show_title,
                                    mgr.settings.border_thickness,
                                    now,
                                );
                            }
                        } else if let Some(entry) = mgr.entries.get_mut(&slot_id) {
                            entry.item.rect.width = new_w;
                            entry.item.rect.height = new_h;
                            position_pair(
                                entry,
                                entry.item.rect,
                                mgr.settings.always_on_top,
                                true,
                            );
                            update_dwm_props(entry, entry.item.rect, mgr.settings.opacity, true);
                            paint_overlay(
                                entry,
                                mgr.settings.show_title,
                                mgr.settings.border_thickness,
                                now,
                            );
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // 先取出并提交 drag 状态，再调用 ReleaseCapture（后者会同步触发 WM_CAPTURECHANGED）。
            let outcome = MANAGER.with(|cell| {
                let mut mgr_opt = cell.borrow_mut();
                let mgr = mgr_opt.as_mut()?;
                let drag = mgr.drag.take()?;
                if drag.moved {
                    commit_drag(mgr, drag);
                    None
                } else {
                    Some(drag.slot_id)
                }
            });
            let _ = unsafe { ReleaseCapture() };
            if let Some(slot_id) = outcome {
                show_thumb_menu(hwnd, slot_id);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            MANAGER.with(|cell| {
                if let Some(mgr) = cell.borrow_mut().as_mut()
                    && let Some(drag) = mgr.drag.take()
                    && drag.moved
                {
                    commit_drag(mgr, drag);
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_thread(
    ctrl_rx: Receiver<ControlMsg>,
    evt_tx: Sender<ThumbnailEvent>,
    ready_tx: Sender<Result<u32, String>>,
) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        let _ = ready_tx.send(Err("GetModuleHandleW 失败".to_owned()));
        return;
    };

    let thumb_name = crate::wide_null(THUMB_CLASS);
    let overlay_name = crate::wide_null(OVERLAY_CLASS);
    unsafe {
        let arrow_cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(thumb_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(thumb_name.as_ptr()),
            hCursor: arrow_cursor,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(overlay_name.as_ptr()),
            hCursor: arrow_cursor,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        });
    }
    let alert_timer_id = unsafe { SetTimer(None, 0, 80, None) };

    MANAGER.with(|cell| {
        *cell.borrow_mut() = Some(Manager {
            settings: ThumbnailSyncPayload {
                visible: false,
                always_on_top: true,
                lock_layout: false,
                sync_resize: false,
                minimize_inactive_on_switch: false,
                show_title: true,
                border_thickness: 2,
                snap_gap_px: 0,
                opacity: 0.92,
                monitors: Vec::new(),
                extra_snap_rects: Vec::new(),
                items: Vec::new(),
            },
            entries: HashMap::new(),
            hwnd_to_slot: HashMap::new(),
            drag: None,
            recent_commits: HashMap::new(),
            evt_tx,
        });
    });

    let _ = ready_tx.send(Ok(thread_id));

    let mut msg = MSG::default();
    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        if msg.message == WM_SYNC_STATE || msg.message == WM_TRIGGER_ALERT {
            while let Ok(ctrl) = ctrl_rx.try_recv() {
                MANAGER.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        match ctrl {
                            ControlMsg::Sync(payload) => apply_sync(mgr, payload),
                            ControlMsg::Alert {
                                slot_id,
                                color_rgb,
                                duration_secs,
                            } => {
                                if let Some(entry) = mgr.entries.get_mut(&slot_id) {
                                    entry.alert = Some(AlertState {
                                        color_rgb,
                                        until: Instant::now() + Duration::from_secs_f32(duration_secs),
                                    });
                                    paint_overlay(
                                        entry,
                                        mgr.settings.show_title,
                                        mgr.settings.border_thickness,
                                        Instant::now(),
                                    );
                                }
                            }
                        }
                    }
                });
            }
            continue;
        }
        if msg.message == WM_TIMER && alert_timer_id != 0 && msg.wParam.0 == alert_timer_id {
            let now = Instant::now();
            MANAGER.with(|cell| {
                if let Some(mgr) = cell.borrow_mut().as_mut() {
                    let show_title = mgr.settings.show_title;
                    let thickness = mgr.settings.border_thickness;
                    let visible = mgr.settings.visible;
                    for entry in mgr.entries.values_mut() {
                        let expired = entry.alert.as_ref().is_some_and(|a| now >= a.until);
                        if entry.alert.is_some() && visible {
                            if expired {
                                entry.alert = None;
                            }
                            paint_overlay(entry, show_title, thickness, now);
                        }
                    }
                }
            });
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if alert_timer_id != 0 {
        unsafe {
            let _ = KillTimer(None, alert_timer_id);
        }
    }

    MANAGER.with(|cell| {
        if let Some(mgr) = cell.borrow_mut().take() {
            for entry in mgr.entries.values() {
                destroy_entry(entry);
            }
        }
    });
}
