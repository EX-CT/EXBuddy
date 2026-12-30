//! 窗口焦点激活、最小化、前台查询与真实游戏窗口像素摆放。

use std::ffi::c_void;

use exbuddy_core::PixelRect;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
    IsWindow, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindowAsync,
};

const UNASSIGNED_VK: u16 = 0xE8;

fn to_hwnd(val: isize) -> HWND {
    HWND(val as *mut c_void)
}

/// 获取当前前台窗口句柄值（无前台时返回 `0`）。
pub fn foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// 获取指定窗口所属进程 PID。
pub fn window_pid(hwnd_val: isize) -> u32 {
    if hwnd_val == 0 {
        return 0;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(to_hwnd(hwnd_val), Some(&mut pid)) };
    pid
}

/// 升级式激活目标窗口到前台：直接激活 → 未分配虚拟键 0xE8 辅助激活 → 挂接输入队列激活。
/// 全部采用异步/不卡死调用，绝不阻塞在挂起的客户端上。
pub fn activate_window(target_val: isize) -> bool {
    if target_val == 0 {
        return false;
    }
    let target = to_hwnd(target_val);
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return false;
    }
    let restored = if unsafe { IsIconic(target) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(target, SW_RESTORE) };
        true
    } else {
        false
    };
    if !restored && unsafe { GetForegroundWindow() } == target {
        return true;
    }

    // 第 1 步：直接设前台
    let _ = unsafe { SetForegroundWindow(target) };
    if unsafe { GetForegroundWindow() } == target {
        return true;
    }

    // 第 2 步：发送未分配虚拟键 0xE8（不会触发菜单栏）解锁前台锁
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(UNASSIGNED_VK),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(UNASSIGNED_VK),
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    let _ = unsafe { SetForegroundWindow(target) };
    if unsafe { GetForegroundWindow() } == target {
        return true;
    }

    // 第 3 步：前台未挂起时临时挂接线程输入队列
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() && !unsafe { IsHungAppWindow(fg) }.as_bool() {
        let fg_thread = unsafe { GetWindowThreadProcessId(fg, None) };
        let cur_thread = unsafe { GetCurrentThreadId() };
        if fg_thread != 0 && fg_thread != cur_thread {
            let attached = unsafe { AttachThreadInput(cur_thread, fg_thread, true) }.as_bool();
            let _ = unsafe { BringWindowToTop(target) };
            let _ = unsafe { SetForegroundWindow(target) };
            if attached {
                let _ = unsafe { AttachThreadInput(cur_thread, fg_thread, false) };
            }
        }
    }
    unsafe { GetForegroundWindow() == target }
}

/// 异步最小化指定窗口。
pub fn minimize_window(target_val: isize) {
    if target_val == 0 {
        return;
    }
    let target = to_hwnd(target_val);
    if unsafe { IsWindow(Some(target)) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(target, SW_MINIMIZE) };
    }
}

/// 将指定真实 EVE 游戏主窗口移动到目标像素矩形（不抢焦点、不改 Z 序）。
pub fn move_resize_window(target_val: isize, rect: PixelRect) -> bool {
    if target_val == 0 {
        return false;
    }
    let target = to_hwnd(target_val);
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return false;
    }
    if unsafe { IsIconic(target) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(target, SW_RESTORE) };
    }
    unsafe {
        SetWindowPos(
            target,
            None,
            rect.x,
            rect.y,
            rect.width as i32,
            rect.height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .is_ok()
}
