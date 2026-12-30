//! 纯合规中文/日文/韩文输入法候选框修复与光标位置跟随（零注入、零读内存）。
//!
//! 原理：
//! 1. **第一层（必显示）**：遵循官方已确认合规的进程外机制，检测前台 EVE 窗口后向
//!    `ImmGetDefaultIMEWnd` 补发 `WM_IME_SETCONTEXT` (`wParam=1`, `lParam=0xC000_000F`)。
//! 2. **第二层（位置跟随）**：记录前台 EVE 客户端内最后一次单击坐标（排除拖拽与隐藏指针转视角），
//!    使用 `WM_IME_CONTROL`（`IMC_SETCOMPOSITIONWINDOW` + `IMC_SETCANDIDATEPOS`、`CFS_EXCLUDE`
//!    避让范围）将候选框摆放到输入框旁边并兼容微软拼音、微信输入法、搜狗、QQ、小狼毫等主流输入法。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ScreenToClient,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, ImmGetDefaultIMEWnd,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumWindows, GA_ROOT, GetAncestor,
    GetClassNameW, GetClientRect, GetCursorInfo, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetSystemMetrics, GetWindowThreadProcessId, IsWindow, IsWindowVisible, KillTimer, MSG,
    PM_REMOVE, PeekMessageW, PostThreadMessageW, SM_SWAPBUTTON, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_APP, WM_IME_CONTROL,
    WM_IME_SETCONTEXT, WM_QUIT, WM_TIMER, WindowFromPoint,
};

use windows::core::BOOL;
use crate::process::is_eve_hwnd;

const SHOW_ALL_UI_FLAGS: isize = 0xC000_000F;
const IMC_SETCANDIDATEPOS: usize = 0x0008;
const IMC_SETCOMPOSITIONWINDOW: usize = 0x000C;
const WM_IME_WAKE: u32 = WM_APP + 0x41;
const POLL_MS: u32 = 15;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const WETYPE_CHECK_INTERVAL: Duration = Duration::from_millis(150);
const MSG_TIMEOUT_MS: u32 = 150;

const FOCUS_FOLLOWUP_DELAYS_MS: [u64; 3] = [60, 180, 450];
const CLICK_FOLLOWUP_DELAYS_MS: [u64; 2] = [60, 180];

struct SharedFlags {
    fix_enabled: AtomicBool,
    follow_enabled: AtomicBool,
}

/// 运行中的输入法修复线程句柄。
pub struct ImeFixHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
    flags: Arc<SharedFlags>,
}

impl ImeFixHandle {
    /// 启动输入法修复与候选框跟随后台线程。
    pub fn start(fix_enabled: bool, follow_enabled: bool) -> Result<Self, String> {
        let flags = Arc::new(SharedFlags {
            fix_enabled: AtomicBool::new(fix_enabled),
            follow_enabled: AtomicBool::new(follow_enabled),
        });
        let worker_flags = Arc::clone(&flags);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<u32>();

        let join = thread::Builder::new()
            .name("exbuddy-ime".to_owned())
            .spawn(move || run_loop(worker_flags, ready_tx))
            .map_err(|e| format!("启动输入法修复线程失败: {e}"))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_| "输入法修复线程提前退出".to_owned())?;
        Ok(Self {
            thread_id,
            join: Some(join),
            flags,
        })
    }

    /// 热更新开关状态。
    pub fn update_settings(&self, fix_enabled: bool, follow_enabled: bool) {
        self.flags.fix_enabled.store(fix_enabled, Ordering::Relaxed);
        self.flags
            .follow_enabled
            .store(follow_enabled, Ordering::Relaxed);
    }
}

impl Drop for ImeFixHandle {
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

static FOREGROUND_DIRTY: AtomicBool = AtomicBool::new(true);
static WORKER_TID: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn fg_event_proc(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object == 0 && id_child == 0 {
        FOREGROUND_DIRTY.store(true, Ordering::Relaxed);
        let tid = WORKER_TID.load(Ordering::Relaxed);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_IME_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// 判断键盘布局句柄（HKL）主语言是否属于中日韩（需要候选框的输入法）。
pub(crate) fn is_cjk_hkl(hkl_raw: usize) -> bool {
    let primary = hkl_raw & 0x03FF;
    matches!(primary, 0x04 | 0x11 | 0x12)
}

/// 根据锚点位置、工作区底边、DPI 缩放及是否为微信输入法，计算组字与候选框（紧贴输入框且带 `CFS_EXCLUDE` 避让范围）参数。
pub(crate) fn compute_ime_forms(
    anchor_client: POINT,
    anchor_screen_y: i32,
    work_bottom: i32,
    scale: f32,
    wetype: bool,
) -> (COMPOSITIONFORM, CANDIDATEFORM) {
    let s = scale.max(1.0);
    let left = (anchor_client.x - (8.0 * s).round() as i32).max(0);
    let input_top = (anchor_client.y - (26.0 * s).round() as i32).max(0);
    let input_bottom = anchor_client.y + (16.0 * s).round() as i32;
    let input_width = (160.0 * s).round() as i32;

    let near_bottom =
        anchor_screen_y + (76.0 * s).round() as i32 > work_bottom - (8.0 * s).round() as i32;
    let comp_y = if near_bottom {
        (input_top - (56.0 * s).round() as i32).max(0)
    } else {
        anchor_client.y + (6.0 * s).round() as i32
    };
    let (cand_y, rc_area) = if near_bottom && wetype {
        let top = (comp_y - (12.0 * s).round() as i32).max(0);
        (
            comp_y,
            RECT {
                left,
                top,
                right: left + input_width,
                bottom: comp_y,
            },
        )
    } else {
        (
            input_bottom,
            RECT {
                left,
                top: input_top,
                right: left + input_width,
                bottom: input_bottom,
            },
        )
    };

    let comp = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT { x: left, y: comp_y },
        ..Default::default()
    };
    let cand = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: POINT { x: left, y: cand_y },
        rcArea: rc_area,
    };
    (comp, cand)
}

#[derive(Clone, Copy)]
struct AnchorRecord {
    client_pt: POINT,
    client_w: i32,
    client_h: i32,
}

impl AnchorRecord {
    fn matches_size(self, w: i32, h: i32) -> bool {
        (self.client_w - w).abs() <= 1 && (self.client_h - h).abs() <= 1
    }
}

enum NudgeResult {
    Delivered,
    SkippedNotForeground,
    SkippedNonCjk,
    NoImeWnd,
    Blocked,
}

fn read_window_hkl(hwnd: HWND) -> usize {
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if tid == 0 {
        return 0;
    }
    unsafe { GetKeyboardLayout(tid) }.0 as usize
}

fn window_dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { (dpi as f32 / 96.0).max(1.0) }
}

/// 计算物理客户区到目标窗口自身 DPI 感知坐标空间的换算比例（兼容混合 DPI 多屏）。
fn target_coord_ratio(hwnd: HWND) -> f32 {
    let mut phys = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut phys) }.is_err() {
        return 1.0;
    }
    let phys_w = phys.right - phys.left;
    if phys_w <= 0 {
        return 1.0;
    }
    let target_ctx = unsafe { GetWindowDpiAwarenessContext(hwnd) };
    if target_ctx.0.is_null() {
        return 1.0;
    }
    let prev = unsafe { SetThreadDpiAwarenessContext(target_ctx) };
    let mut logical = RECT::default();
    let ok = unsafe { GetClientRect(hwnd, &mut logical) }.is_ok();
    if !prev.0.is_null() {
        unsafe {
            SetThreadDpiAwarenessContext(prev);
        }
    }
    let logical_w = logical.right - logical.left;
    if ok && logical_w > 0 {
        logical_w as f32 / phys_w as f32
    } else {
        1.0
    }
}

fn is_cursor_visible() -> bool {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return true;
    }
    info.flags.0 != 0
}

unsafe extern "system" fn wetype_enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let found = unsafe { &mut *(lparam.0 as *mut bool) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return TRUE;
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        if name.starts_with("WeType.NativeCandidate.") {
            *found = true;
            return BOOL(0);
        }
    }
    TRUE
}

fn is_wetype_candidate_visible() -> bool {
    let mut found = false;
    let lparam = LPARAM(&raw mut found as isize);
    let _ = unsafe { EnumWindows(Some(wetype_enum_proc), lparam) };
    found
}

fn monitor_work_bottom(screen_pt: POINT) -> i32 {
    let hmon = unsafe { MonitorFromPoint(screen_pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
        mi.rcWork.bottom
    } else {
        1080
    }
}

fn resolve_anchor(
    target: HWND,
    per_hwnd: Option<AnchorRecord>,
    last_any: Option<AnchorRecord>,
    scale: f32,
) -> (POINT, i32) {
    let mut crect = RECT::default();
    let ok = unsafe { GetClientRect(target, &mut crect) }.is_ok();
    let cw = if ok { (crect.right - crect.left).max(0) } else { 1920 };
    let ch = if ok { (crect.bottom - crect.top).max(0) } else { 1080 };

    let client_pt = if let Some(rec) = per_hwnd.filter(|r| r.matches_size(cw, ch)) {
        rec.client_pt
    } else if let Some(rec) = last_any.filter(|r| r.matches_size(cw, ch)) {
        rec.client_pt
    } else {
        POINT {
            x: (40.0 * scale).round() as i32,
            y: (ch - (30.0 * scale).round() as i32).max(0),
        }
    };

    let mut screen_pt = client_pt;
    let _ = unsafe { ClientToScreen(target, &mut screen_pt) };
    (client_pt, screen_pt.y)
}

fn send_ime_nudge(
    target: HWND,
    fix_enabled: bool,
    follow_enabled: bool,
    per_hwnd_anchor: Option<AnchorRecord>,
    last_any_anchor: Option<AnchorRecord>,
    wetype: bool,
) -> NudgeResult {
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return NudgeResult::SkippedNotForeground;
    }
    if unsafe { GetForegroundWindow() }.0 != target.0 {
        return NudgeResult::SkippedNotForeground;
    }
    let hkl = read_window_hkl(target);
    if !is_cjk_hkl(hkl) {
        return NudgeResult::SkippedNonCjk;
    }
    let ime = unsafe { ImmGetDefaultIMEWnd(target) };
    if ime.0.is_null() {
        return NudgeResult::NoImeWnd;
    }

    if fix_enabled {
        let mut result = 0usize;
        let ret = unsafe {
            SendMessageTimeoutW(
                ime,
                WM_IME_SETCONTEXT,
                WPARAM(1),
                LPARAM(SHOW_ALL_UI_FLAGS),
                SMTO_ABORTIFHUNG,
                MSG_TIMEOUT_MS,
                Some(&mut result),
            )
        };
        if ret.0 == 0 {
            return NudgeResult::Blocked;
        }
    }

    if follow_enabled {
        let scale = window_dpi_scale(target);
        let ratio = target_coord_ratio(target);
        let (client_pt, screen_y) = resolve_anchor(target, per_hwnd_anchor, last_any_anchor, scale);
        let mut probe_screen = client_pt;
        let _ = unsafe { ClientToScreen(target, &mut probe_screen) };
        let work_bottom = monitor_work_bottom(probe_screen);
        let target_pt = POINT {
            x: (client_pt.x as f32 * ratio).round() as i32,
            y: (client_pt.y as f32 * ratio).round() as i32,
        };
        let target_scale = scale * ratio;
        let (comp, cand) = compute_ime_forms(target_pt, screen_y, work_bottom, target_scale, wetype);

        let mut res = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                ime,
                WM_IME_CONTROL,
                WPARAM(IMC_SETCOMPOSITIONWINDOW),
                LPARAM(&raw const comp as isize),
                SMTO_ABORTIFHUNG,
                MSG_TIMEOUT_MS,
                Some(&mut res),
            )
        };
        let _ = unsafe {
            SendMessageTimeoutW(
                ime,
                WM_IME_CONTROL,
                WPARAM(IMC_SETCANDIDATEPOS),
                LPARAM(&raw const cand as isize),
                SMTO_ABORTIFHUNG,
                MSG_TIMEOUT_MS,
                Some(&mut res),
            )
        };
    }

    NudgeResult::Delivered
}

fn primary_button_down() -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let vk = if swapped { 0x02 } else { i32::from(VK_LBUTTON.0) };
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

fn schedule_followups(pending: &mut Vec<Instant>, now: Instant, delays_ms: &[u64]) {
    for &ms in delays_ms {
        pending.push(now + Duration::from_millis(ms));
    }
    pending.sort();
}

fn log_nudge_outcome(
    hwnd_val: isize,
    outcome: NudgeResult,
    logged_ok: &mut HashSet<isize>,
    logged_blocked: &mut HashSet<isize>,
) {
    match outcome {
        NudgeResult::Delivered => {
            if logged_ok.insert(hwnd_val) {
                tracing::info!(
                    hwnd = format_args!("0x{:X}", hwnd_val as usize),
                    "IME 修复消息已送达 EVE 默认输入法窗口"
                );
            }
        }
        NudgeResult::Blocked => {
            if logged_blocked.insert(hwnd_val) {
                tracing::warn!(
                    hwnd = format_args!("0x{:X}", hwnd_val as usize),
                    "IME 修复消息被拦截或超时（若 EVE 以管理员权限运行，请同步提权 EXBuddy）"
                );
            }
        }
        NudgeResult::NoImeWnd | NudgeResult::SkippedNonCjk | NudgeResult::SkippedNotForeground => {}
    }
}

fn run_loop(flags: Arc<SharedFlags>, ready_tx: std::sync::mpsc::Sender<u32>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    WORKER_TID.store(thread_id, Ordering::Relaxed);
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(fg_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    let poll_timer_id = unsafe { SetTimer(None, 0, POLL_MS, None) };
    let _ = ready_tx.send(thread_id);

    let mut last_fg: isize = 0;
    let mut last_fg_is_eve = false;
    let mut last_hkl: usize = 0;
    let mut wetype_active = false;
    let mut last_wetype_check = Instant::now() - WETYPE_CHECK_INTERVAL;
    let mut last_keepalive = Instant::now();
    let mut scheduled_nudges: Vec<Instant> = Vec::new();

    let mut prev_down = false;
    let mut cursor_was_visible = true;
    let mut down_pos = POINT::default();
    let mut drag_cancelled = false;
    let mut anchors: HashMap<isize, AnchorRecord> = HashMap::new();
    let mut last_any_anchor: Option<AnchorRecord> = None;

    let mut logged_ok: HashSet<isize> = HashSet::new();
    let mut logged_blocked: HashSet<isize> = HashSet::new();

    let mut msg = MSG::default();
    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        let is_wake = msg.message == WM_IME_WAKE;
        let is_tick =
            msg.message == WM_TIMER && poll_timer_id != 0 && msg.wParam.0 == poll_timer_id;
        if is_wake || is_tick {
            let now = Instant::now();
            let fix_on = flags.fix_enabled.load(Ordering::Relaxed);
            let follow_on = flags.follow_enabled.load(Ordering::Relaxed);
            let fg_hwnd = unsafe { GetForegroundWindow() };
            let fg_val = fg_hwnd.0 as isize;
            let fg_changed = fg_val != last_fg || FOREGROUND_DIRTY.swap(false, Ordering::Relaxed);

            if fg_changed {
                last_fg = fg_val;
                last_fg_is_eve = is_eve_hwnd(fg_val);
                scheduled_nudges.clear();
                drag_cancelled = false;
                if last_fg_is_eve {
                    last_hkl = read_window_hkl(fg_hwnd);
                    last_keepalive = now;
                    if fix_on || follow_on {
                        let out = send_ime_nudge(
                            fg_hwnd,
                            fix_on,
                            follow_on,
                            anchors.get(&fg_val).copied(),
                            last_any_anchor,
                            wetype_active,
                        );
                        log_nudge_outcome(fg_val, out, &mut logged_ok, &mut logged_blocked);
                        schedule_followups(&mut scheduled_nudges, now, &FOCUS_FOLLOWUP_DELAYS_MS);
                    }
                }
            } else if last_fg_is_eve && (fix_on || follow_on) {
                let hkl = read_window_hkl(fg_hwnd);
                if hkl != last_hkl {
                    last_hkl = hkl;
                    wetype_active = false;
                    if is_cjk_hkl(hkl) {
                        let out = send_ime_nudge(
                            fg_hwnd,
                            fix_on,
                            follow_on,
                            anchors.get(&fg_val).copied(),
                            last_any_anchor,
                            wetype_active,
                        );
                        log_nudge_outcome(fg_val, out, &mut logged_ok, &mut logged_blocked);
                        schedule_followups(&mut scheduled_nudges, now, &CLICK_FOLLOWUP_DELAYS_MS);
                        last_keepalive = now;
                    }
                }

                if now.duration_since(last_wetype_check) >= WETYPE_CHECK_INTERVAL {
                    last_wetype_check = now;
                    if is_cjk_hkl(hkl) && is_wetype_candidate_visible() && !wetype_active {
                        wetype_active = true;
                        let out = send_ime_nudge(
                            fg_hwnd,
                            fix_on,
                            follow_on,
                            anchors.get(&fg_val).copied(),
                            last_any_anchor,
                            wetype_active,
                        );
                        log_nudge_outcome(fg_val, out, &mut logged_ok, &mut logged_blocked);
                    }
                }

                // 执行到期的补发任务
                let mut due = false;
                while scheduled_nudges.first().is_some_and(|&t| now >= t) {
                    scheduled_nudges.remove(0);
                    due = true;
                }
                if due {
                    let out = send_ime_nudge(
                        fg_hwnd,
                        fix_on,
                        follow_on,
                        anchors.get(&fg_val).copied(),
                        last_any_anchor,
                        wetype_active,
                    );
                    log_nudge_outcome(fg_val, out, &mut logged_ok, &mut logged_blocked);
                    last_keepalive = now;
                } else if now.duration_since(last_keepalive) >= KEEPALIVE_INTERVAL {
                    last_keepalive = now;
                    let out = send_ime_nudge(
                        fg_hwnd,
                        fix_on,
                        follow_on,
                        anchors.get(&fg_val).copied(),
                        last_any_anchor,
                        wetype_active,
                    );
                    log_nudge_outcome(fg_val, out, &mut logged_ok, &mut logged_blocked);
                }
            }

            // 单击位置跟踪：始终记录按下坐标（避免从其他窗口直接点进非前台 EVE 聊天框时丢锚点）
            let cur_vis = is_cursor_visible();
            let down = primary_button_down();
            if follow_on {
                let drag_limit = if last_fg_is_eve {
                    (6.0 * window_dpi_scale(fg_hwnd)).round() as i32
                } else {
                    10
                };
                if down && !prev_down {
                    let _ = unsafe { GetCursorPos(&mut down_pos) };
                    drag_cancelled = false;
                } else if down && prev_down {
                    if !drag_cancelled {
                        let mut cur_pos = POINT::default();
                        let _ = unsafe { GetCursorPos(&mut cur_pos) };
                        let moved = (cur_pos.x - down_pos.x).abs() > drag_limit
                            || (cur_pos.y - down_pos.y).abs() > drag_limit;
                        if moved || (cursor_was_visible && !cur_vis) {
                            drag_cancelled = true;
                        }
                    }
                } else if !down && prev_down && !drag_cancelled {
                    let mut up_pos = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut up_pos) };
                    let within = (up_pos.x - down_pos.x).abs() <= drag_limit
                        && (up_pos.y - down_pos.y).abs() <= drag_limit;
                    if within {
                        let hit_raw = unsafe { WindowFromPoint(up_pos) };
                        let hit_root = if !hit_raw.0.is_null() {
                            let root = unsafe { GetAncestor(hit_raw, GA_ROOT) };
                            if !root.0.is_null() { root } else { hit_raw }
                        } else {
                            HWND(std::ptr::null_mut())
                        };
                        let target_hwnd = if is_eve_hwnd(hit_root.0 as isize) {
                            hit_root
                        } else if last_fg_is_eve {
                            fg_hwnd
                        } else {
                            HWND(std::ptr::null_mut())
                        };
                        let target_val = target_hwnd.0 as isize;
                        if target_val != 0 {
                            let mut client_pt = down_pos;
                            let mut crect = RECT::default();
                            if unsafe { ScreenToClient(target_hwnd, &mut client_pt) }.as_bool()
                                && unsafe { GetClientRect(target_hwnd, &mut crect) }.is_ok()
                            {
                                let cw = crect.right - crect.left;
                                let ch = crect.bottom - crect.top;
                                if client_pt.x >= 0
                                    && client_pt.y >= 0
                                    && client_pt.x < cw
                                    && client_pt.y < ch
                                {
                                    let rec = AnchorRecord {
                                        client_pt,
                                        client_w: cw,
                                        client_h: ch,
                                    };
                                    anchors.insert(target_val, rec);
                                    last_any_anchor = Some(rec);
                                    if unsafe { GetForegroundWindow() }.0 == target_hwnd.0 {
                                        let out = send_ime_nudge(
                                            target_hwnd,
                                            fix_on,
                                            follow_on,
                                            Some(rec),
                                            last_any_anchor,
                                            wetype_active,
                                        );
                                        log_nudge_outcome(
                                            target_val,
                                            out,
                                            &mut logged_ok,
                                            &mut logged_blocked,
                                        );
                                    }
                                    schedule_followups(
                                        &mut scheduled_nudges,
                                        now,
                                        &CLICK_FOLLOWUP_DELAYS_MS,
                                    );
                                    last_keepalive = now;
                                }
                            }
                        }
                    }
                }
            } else {
                drag_cancelled = false;
            }
            prev_down = down;
            cursor_was_visible = cur_vis;

            if is_tick {
                while unsafe { PeekMessageW(&mut msg, None, WM_TIMER, WM_TIMER, PM_REMOVE) }
                    .as_bool()
                {}
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    WORKER_TID.store(0, Ordering::Relaxed);
    if poll_timer_id != 0 {
        unsafe {
            let _ = KillTimer(None, poll_timer_id);
        }
    }
    if !hook.is_invalid() {
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_cjk_keyboard_layouts() {
        assert!(is_cjk_hkl(0x0804_0804)); // 简体中文
        assert!(is_cjk_hkl(0x0404_0404)); // 繁体中文
        assert!(is_cjk_hkl(0x0411_0411)); // 日文
        assert!(is_cjk_hkl(0x0412_0412)); // 韩文
        assert!(!is_cjk_hkl(0x0409_0409)); // 英文
        assert!(!is_cjk_hkl(0x0419_0419)); // 俄文
    }

    #[test]
    fn computes_ime_forms_normal_and_bottom_edge() {
        let anchor = POINT { x: 200, y: 500 };
        let (comp, cand) = compute_ime_forms(anchor, 500, 1040, 1.0, false);
        assert_eq!(comp.ptCurrentPos.x, 192);
        assert_eq!(comp.ptCurrentPos.y, 506);
        assert_eq!(cand.dwStyle, CFS_EXCLUDE);
        assert_eq!(cand.ptCurrentPos.y, 516);
        assert_eq!(cand.rcArea.top, 474);
        assert_eq!(cand.rcArea.bottom, 516);

        // 靠近屏幕底部：非微信输入法提 comp_y 到输入行上方，候选框保持 CFS_EXCLUDE 让输入法自己翻转
        let bottom_anchor = POINT { x: 200, y: 980 };
        let (comp_b, cand_b) = compute_ime_forms(bottom_anchor, 980, 1040, 1.0, false);
        assert_eq!(comp_b.ptCurrentPos.y, 980 - 26 - 56);
        assert_eq!(cand_b.ptCurrentPos.y, 980 + 16);

        // 靠近屏幕底部：微信输入法同时把候选框位置提到 comp_y
        let (comp_w, cand_w) = compute_ime_forms(bottom_anchor, 980, 1040, 1.0, true);
        assert_eq!(cand_w.ptCurrentPos.y, comp_w.ptCurrentPos.y);
        assert_eq!(cand_w.rcArea.bottom, comp_w.ptCurrentPos.y);
    }
}
