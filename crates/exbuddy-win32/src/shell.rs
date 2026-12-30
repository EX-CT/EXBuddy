//! 系统外壳操作（打开资源管理器目录等）。

use std::path::Path;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

/// 在 Windows 资源管理器中打开指定目录；若目录不存在，则向上回溯到最近存在的父目录。
pub fn open_folder_in_explorer(path: &Path) {
    let target = path
        .ancestors()
        .find(|p| p.exists())
        .unwrap_or(path);
    let target_wide = crate::wide_null(&target.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 在系统默认浏览器中安全打开 HTTP/HTTPS URL。
pub fn open_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return false;
    }
    let url_wide = crate::wide_null(trimmed);
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (ret.0 as isize) > 32
}
