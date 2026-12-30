//! 单实例互斥锁与唤醒已有实例的消息发送。

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, RegisterWindowMessageW,
};
use windows::core::{PCWSTR, w};

/// 托盘宿主窗口类名，用于第二个实例查找第一个实例。
pub const TRAY_WINDOW_CLASS: &str = "EXBuddy.TrayHost";

/// 唤醒已有实例的自定义消息名。
pub const ACTIVATE_MESSAGE_NAME: &str = "EXBuddy.ActivateExisting";

const MUTEX_NAME: PCWSTR = w!("Local\\EXBuddy.SingleInstance.Mutex");

/// 单实例互斥锁守卫；丢弃时释放句柄。
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

// `CreateMutexW` 以 `bInitialOwner = false` 创建内核对象句柄，`CloseHandle` 在同进程任意线程调用均安全。
unsafe impl Send for SingleInstanceGuard {}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// 尝试获取单实例锁。若已有实例在运行，返回 `None`。
pub fn acquire() -> Option<SingleInstanceGuard> {
    let handle = unsafe { CreateMutexW(None, false, MUTEX_NAME) }.ok()?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }
    Some(SingleInstanceGuard { handle })
}

/// 查找已运行的 EXBuddy 托盘宿主窗口，并发送唤醒消息。
pub fn notify_existing() {
    let class = crate::wide_null(TRAY_WINDOW_CLASS);
    let msg_name = crate::wide_null(ACTIVATE_MESSAGE_NAME);
    unsafe {
        let Ok(hwnd) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) else {
            return;
        };
        if hwnd.0.is_null() {
            return;
        }
        let msg = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
        if msg != 0 {
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
        }
    }
}
