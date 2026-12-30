//! 全局键盘热键（`RegisterHotKey`）与低级鼠标侧键钩子（`WH_MOUSE_LL`）。
//! 支持 `@global` 与 `@game`（仅 EVE 客户端在前台时触发）作用域。

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use exbuddy_core::{HotkeyScope, HotkeySpec, HotkeyTrigger};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, MSG, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_APP, WM_HOTKEY,
    WM_MBUTTONDOWN, WM_QUIT, WM_XBUTTONDOWN,
};

use crate::process::is_eve_hwnd;

const WM_REBIND: u32 = WM_APP + 0x61;

/// 一条热键绑定动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyAction {
    /// 循环组前进。
    CycleForward {
        /// 循环组 ID。
        group_id: String,
    },
    /// 循环组后退。
    CycleBackward {
        /// 循环组 ID。
        group_id: String,
    },
    /// 直达指定槽位。
    FocusSlot {
        /// 槽位 ID。
        slot_id: String,
    },
    /// 切换全部缩略图显隐。
    ToggleHideAll,
    /// 最小化全部 EVE 客户端。
    MinimizeAll,
    /// 循环未登录客户端。
    CycleLoginClients,
    /// 唤起回复中转输入条。
    OpenReplyBar,
    /// 一键重置槽位到主屏。
    ResetPositions,
}

/// 一条解析后的热键绑定。
#[derive(Debug, Clone)]
pub struct HotkeyBinding {
    /// 热键规格。
    pub spec: HotkeySpec,
    /// 触发后的动作。
    pub action: HotkeyAction,
}

#[derive(Default)]
struct MouseTable {
    bindings: Vec<HotkeyBinding>,
    evt_tx: Option<Sender<HotkeyAction>>,
}

static MOUSE_TABLE: Mutex<MouseTable> = Mutex::new(MouseTable {
    bindings: Vec::new(),
    evt_tx: None,
});

/// 热键与鼠标侧键监听服务句柄。
pub struct HotkeyServiceHandle {
    kb_thread_id: u32,
    mouse_thread_id: u32,
    rebind_tx: Sender<Vec<HotkeyBinding>>,
    kb_join: Option<JoinHandle<()>>,
    mouse_join: Option<JoinHandle<()>>,
}

impl HotkeyServiceHandle {
    /// 启动键盘热键线程与鼠标侧键钩子线程。
    pub fn start() -> Result<(Self, Receiver<HotkeyAction>), String> {
        let (evt_tx, evt_rx) = mpsc::channel();
        let (rebind_tx, rebind_rx) = mpsc::channel::<Vec<HotkeyBinding>>();
        let (kb_ready_tx, kb_ready_rx) = mpsc::channel::<u32>();
        let (ms_ready_tx, ms_ready_rx) = mpsc::channel::<u32>();

        {
            let mut tbl = MOUSE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
            tbl.evt_tx = Some(evt_tx.clone());
        }

        let kb_join = thread::Builder::new()
            .name("exbuddy-hotkeys".to_owned())
            .spawn(move || run_keyboard_loop(rebind_rx, evt_tx, kb_ready_tx))
            .map_err(|e| format!("启动键盘热键线程失败: {e}"))?;

        let mouse_join = thread::Builder::new()
            .name("exbuddy-mouse-hook".to_owned())
            .spawn(move || run_mouse_hook_loop(ms_ready_tx))
            .map_err(|e| format!("启动鼠标钩子线程失败: {e}"))?;

        let kb_thread_id = kb_ready_rx
            .recv()
            .map_err(|_| "键盘热键线程提前退出".to_owned())?;
        let mouse_thread_id = ms_ready_rx
            .recv()
            .map_err(|_| "鼠标钩子线程提前退出".to_owned())?;

        Ok((
            Self {
                kb_thread_id,
                mouse_thread_id,
                rebind_tx,
                kb_join: Some(kb_join),
                mouse_join: Some(mouse_join),
            },
            evt_rx,
        ))
    }

    /// 热更新全部热键绑定（键盘与鼠标按键自动分流）。
    pub fn apply_bindings(&self, bindings: Vec<HotkeyBinding>) {
        let (mouse_binds, kb_binds): (Vec<_>, Vec<_>) = bindings
            .into_iter()
            .partition(|b| matches!(b.spec.trigger, HotkeyTrigger::Mouse(_)));

        {
            let mut tbl = MOUSE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
            tbl.bindings = mouse_binds;
        }
        let _ = self.rebind_tx.send(kb_binds);
        unsafe {
            let _ = PostThreadMessageW(self.kb_thread_id, WM_REBIND, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for HotkeyServiceHandle {
    fn drop(&mut self) {
        {
            let mut tbl = MOUSE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
            tbl.bindings.clear();
            tbl.evt_tx = None;
        }
        unsafe {
            let _ = PostThreadMessageW(self.kb_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            let _ = PostThreadMessageW(self.mouse_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.kb_join.take() {
            let _ = j.join();
        }
        if let Some(j) = self.mouse_join.take() {
            let _ = j.join();
        }
    }
}

fn scope_allows(scope: HotkeyScope) -> bool {
    match scope {
        HotkeyScope::Global => true,
        HotkeyScope::GameOnly => {
            let fg = unsafe { GetForegroundWindow() }.0 as isize;
            is_eve_hwnd(fg)
        }
    }
}

fn run_keyboard_loop(
    rebind_rx: Receiver<Vec<HotkeyBinding>>,
    evt_tx: Sender<HotkeyAction>,
    ready_tx: Sender<u32>,
) {
    let tid = unsafe { GetCurrentThreadId() };
    let _ = ready_tx.send(tid);
    let mut registered: Vec<(i32, HotkeyBinding)> = Vec::new();
    let mut msg = MSG::default();

    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        if msg.message == WM_REBIND {
            for (id, _) in registered.drain(..) {
                unsafe {
                    let _ = UnregisterHotKey(None, id);
                }
            }
            let mut latest = None;
            while let Ok(binds) = rebind_rx.try_recv() {
                latest = Some(binds);
            }
            if let Some(binds) = latest {
                for (idx, binding) in binds.into_iter().enumerate() {
                    if let HotkeyTrigger::Key { vk, .. } = binding.spec.trigger {
                        let id = (idx as i32) + 1;
                        let mods = HOT_KEY_MODIFIERS(binding.spec.win32_modifiers() | MOD_NOREPEAT.0);
                        if unsafe { RegisterHotKey(None, id, mods, u32::from(vk)) }.is_ok() {
                            registered.push((id, binding));
                        }
                    }
                }
            }
            continue;
        }
        if msg.message == WM_HOTKEY {
            let id = msg.wParam.0 as i32;
            if let Some((_, binding)) = registered.iter().find(|(rid, _)| *rid == id)
                && scope_allows(binding.spec.scope)
            {
                let _ = evt_tx.send(binding.action.clone());
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    for (id, _) in registered {
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
}

#[repr(C)]
struct MsllHookStruct {
    pt_x: i32,
    pt_y: i32,
    mouse_data: u32,
    flags: u32,
    time: u32,
    extra: usize,
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let button: Option<u8> = match wparam.0 as u32 {
            WM_MBUTTONDOWN => Some(3),
            WM_XBUTTONDOWN => {
                let info = unsafe { &*(lparam.0 as *const MsllHookStruct) };
                let xbutton = (info.mouse_data >> 16) as u16;
                match xbutton {
                    1 => Some(4),
                    2 => Some(5),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(btn) = button {
            let ctrl = unsafe { (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0 };
            let alt = unsafe { (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0 };
            let shift = unsafe { (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0 };
            let win = unsafe {
                ((GetAsyncKeyState(i32::from(VK_LWIN.0)) as u16
                    | GetAsyncKeyState(i32::from(VK_RWIN.0)) as u16)
                    & 0x8000)
                    != 0
            };
            let matched = {
                let tbl = MOUSE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
                let action = tbl.bindings.iter().find_map(|b| {
                    if b.spec.trigger == HotkeyTrigger::Mouse(btn)
                        && b.spec.ctrl == ctrl
                        && b.spec.alt == alt
                        && b.spec.shift == shift
                        && b.spec.win == win
                        && scope_allows(b.spec.scope)
                    {
                        Some(b.action.clone())
                    } else {
                        None
                    }
                });
                action.map(|a| (a, tbl.evt_tx.clone()))
            };
            if let Some((action, Some(tx))) = matched {
                let _ = tx.send(action);
                return LRESULT(1); // 吞掉已触发的鼠标侧键点击
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn run_mouse_hook_loop(ready_tx: Sender<u32>) {
    let tid = unsafe { GetCurrentThreadId() };
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), Some(HINSTANCE::default()), 0) };
    let _ = ready_tx.send(tid);
    let _keep = Arc::new(());
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if let Ok(h) = hook {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}
