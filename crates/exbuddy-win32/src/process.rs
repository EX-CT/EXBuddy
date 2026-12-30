//! 进程 UAC 提权检测与 EVE Online 客户端窗口发现。

use std::collections::HashMap;

use exbuddy_core::RunningEveClient;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, TRUE};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, InternalGetWindowText, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

/// 当前 EXBuddy 进程是否以管理员权限运行。
pub fn is_current_process_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let elevated = query_token_elevation(token).unwrap_or(false);
    unsafe {
        let _ = CloseHandle(token);
    }
    elevated
}

/// 指定 PID 的进程是否以管理员权限运行。
pub fn is_pid_elevated(pid: u32) -> Option<bool> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut token = HANDLE::default();
    let result = if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_ok() {
        let elevated = query_token_elevation(token);
        unsafe {
            let _ = CloseHandle(token);
        }
        elevated
    } else {
        None
    };
    unsafe {
        let _ = CloseHandle(process);
    }
    result
}

fn query_token_elevation(token: HANDLE) -> Option<bool> {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0u32;
    unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    }
    .ok()?;
    Some(elevation.TokenIsElevated != 0)
}

fn process_basename(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(process);
    }
    if !ok {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit(['\\', '/'])
        .next()
        .map(|s| s.to_ascii_lowercase())
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn internal_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { InternalGetWindowText(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn parse_eve_title(title: &str) -> (Option<String>, bool) {
    let trimmed = title.trim();
    if let Some(rest) = trimmed.strip_prefix("EVE - ") {
        let name = rest.trim();
        if !name.is_empty() {
            return (Some(name.to_owned()), false);
        }
    }
    (None, trimmed.eq_ignore_ascii_case("EVE"))
}

struct EnumState {
    exe_cache: HashMap<u32, bool>,
    clients: Vec<RunningEveClient>,
}

unsafe extern "system" fn enum_eve_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut EnumState) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return TRUE;
    }
    let class = window_class_name(hwnd);
    if !class.eq_ignore_ascii_case("trinityWindow") {
        return TRUE;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return TRUE;
    }
    let is_eve = *state
        .exe_cache
        .entry(pid)
        .or_insert_with(|| process_basename(pid).as_deref() == Some("exefile.exe"));
    if !is_eve {
        return TRUE;
    }
    let title = internal_window_title(hwnd);
    let (character_name, is_login_screen) = parse_eve_title(&title);
    let is_elevated = is_pid_elevated(pid);
    state.clients.push(RunningEveClient {
        pid,
        hwnd: hwnd.0 as isize,
        title,
        character_name,
        is_login_screen,
        is_elevated,
    });
    TRUE
}

/// 枚举当前所有可见的 EVE Online 主窗口（`exefile.exe` / `trinityWindow`）。
/// 使用 `InternalGetWindowText`，不会因客户端卡顿而阻塞。
pub fn discover_eve_clients() -> Vec<RunningEveClient> {
    let mut state = EnumState {
        exe_cache: HashMap::new(),
        clients: Vec::new(),
    };
    let lparam = LPARAM(&raw mut state as isize);
    let _ = unsafe { EnumWindows(Some(enum_eve_proc), lparam) };
    state.clients.sort_by_key(|c| c.pid);
    state.clients
}

/// 快速判断指定窗口句柄是否是 EVE 客户端窗口（`trinityWindow` + `exefile.exe`）。
pub fn is_eve_hwnd(hwnd_val: isize) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_val as *mut core::ffi::c_void);
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    let class = window_class_name(hwnd);
    if !class.eq_ignore_ascii_case("trinityWindow") {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid != 0 && process_basename(pid).as_deref() == Some("exefile.exe")
}
