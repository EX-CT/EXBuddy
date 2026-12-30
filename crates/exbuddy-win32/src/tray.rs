//! 独立轻量 Win32 托盘线程与单实例唤醒接收器。
//!
//! 托盘与隐藏宿主窗口运行在专用 Win32 消息循环线程（`exbuddy-tray`）中，
//! 与 GPUI Kit 的主线程事件循环完全解耦，通过 `mpsc::Receiver<TrayCommand>` 通信。

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HICON, IDI_APPLICATION,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostQuitMessage, PostThreadMessageW, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_DESTROY,
    WM_QUIT, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::single_instance::{ACTIVATE_MESSAGE_NAME, TRAY_WINDOW_CLASS};

const WM_TRAY: u32 = WM_APP + 0x40;
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;

const MENU_SHOW_MAIN: usize = 1001;
const MENU_SHOW_ENV: usize = 1002;
const MENU_QUIT: usize = 1003;

/// 托盘发往主 UI 线程的命令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    /// 显示并前置主控制台窗口。
    ShowMain,
    /// 打开并切换到「环境自检」页。
    ShowEnvironment,
    /// 优雅退出 EXBuddy。
    Quit,
}

/// 托盘后台线程句柄；丢弃时自动退出消息循环并 join 线程（绝不强杀进程）。
pub struct TrayHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl Drop for TrayHandle {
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

struct ThreadState {
    tx: Sender<TrayCommand>,
    icon_data: NOTIFYICONDATAW,
    taskbar_created_msg: u32,
    activate_existing_msg: u32,
}

thread_local! {
    static STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
}

fn fill_tooltip(data: &mut NOTIFYICONDATAW, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let len = units.len().min(data.szTip.len().saturating_sub(1));
    data.szTip[..len].copy_from_slice(&units[..len]);
    data.szTip[len] = 0;
}

fn send_command(cmd: TrayCommand) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            let _ = state.tx.send(cmd);
        }
    });
}

fn show_context_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW_MAIN, w!("打开 EXBuddy 主界面"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW_ENV, w!("环境自检"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("退出 EXBuddy"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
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

        match selected.0 as usize {
            MENU_SHOW_MAIN => send_command(TrayCommand::ShowMain),
            MENU_SHOW_ENV => send_command(TrayCommand::ShowEnvironment),
            MENU_QUIT => send_command(TrayCommand::Quit),
            _ => {}
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY {
        let event = (lparam.0 & 0xFFFF) as u32;
        match event {
            NIN_SELECT | NIN_KEYSELECT => {
                send_command(TrayCommand::ShowMain);
                return LRESULT(0);
            }
            WM_CONTEXTMENU => {
                show_context_menu(hwnd);
                return LRESULT(0);
            }
            _ => return LRESULT(0),
        }
    }

    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }

    let handled_broadcast = STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_ADD, &state.icon_data);
                    let _ = Shell_NotifyIconW(NIM_SETVERSION, &state.icon_data);
                }
                return true;
            }
            if state.activate_existing_msg != 0 && msg == state.activate_existing_msg {
                let _ = state.tx.send(TrayCommand::ShowMain);
                return true;
            }
        }
        false
    });
    if handled_broadcast {
        return LRESULT(0);
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 启动后台托盘线程，返回线程句柄与命令接收端。
pub fn start_tray(tooltip: &str) -> Result<(TrayHandle, Receiver<TrayCommand>), String> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let tip = tooltip.to_owned();

    let join = thread::Builder::new()
        .name("exbuddy-tray".to_owned())
        .spawn(move || {
            let thread_id = unsafe { GetCurrentThreadId() };
            let class_name = crate::wide_null(TRAY_WINDOW_CLASS);
            let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();

            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                hbrBackground: HBRUSH::default(),
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }

            let hwnd = match unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class_name.as_ptr()),
                    w!("EXBuddy Tray Host"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
            } {
                Ok(h) => h,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("创建托盘宿主窗口失败: {err}")));
                    return;
                }
            };

            let icon = unsafe {
                let cx_sm = GetSystemMetrics(SM_CXSMICON);
                let cy_sm = GetSystemMetrics(SM_CYSMICON);
                LoadImageW(
                    Some(hinstance.into()),
                    // Win32 MAKEINTRESOURCEW(1)：图标资源 ID 必须为 1。
                    PCWSTR(std::ptr::without_provenance(1)),
                    IMAGE_ICON,
                    cx_sm,
                    cy_sm,
                    LR_DEFAULTCOLOR,
                )
                .map(|handle| HICON(handle.0))
                .ok()
                .filter(|h| !h.is_invalid())
                .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
                .unwrap_or_default()
            };
            let mut icon_data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                uCallbackMessage: WM_TRAY,
                hIcon: icon,
                ..Default::default()
            };
            fill_tooltip(&mut icon_data, &tip);
            icon_data.Anonymous.uVersion = NOTIFYICON_VERSION_4;

            let taskbar_name = crate::wide_null("TaskbarCreated");
            let activate_name = crate::wide_null(ACTIVATE_MESSAGE_NAME);
            let taskbar_created_msg = unsafe { RegisterWindowMessageW(PCWSTR(taskbar_name.as_ptr())) };
            let activate_existing_msg =
                unsafe { RegisterWindowMessageW(PCWSTR(activate_name.as_ptr())) };

            unsafe {
                let _ = Shell_NotifyIconW(NIM_ADD, &icon_data);
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &icon_data);
            }

            STATE.with(|cell| {
                *cell.borrow_mut() = Some(ThreadState {
                    tx: cmd_tx,
                    icon_data,
                    taskbar_created_msg,
                    activate_existing_msg,
                });
            });

            let _ = ready_tx.send(Ok(thread_id));

            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().take() {
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &state.icon_data);
                    }
                }
            });
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        })
        .map_err(|e| format!("启动托盘线程失败: {e}"))?;

    let thread_id = ready_rx
        .recv()
        .map_err(|_| "托盘线程在就绪前退出".to_owned())??;
    Ok((
        TrayHandle {
            thread_id,
            join: Some(join),
        },
        cmd_rx,
    ))
}
