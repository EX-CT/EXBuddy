//! EXBuddy Windows 原生平台层（DPI、单实例、托盘、进程/UAC、显示器、DWM 缩略图、IME 修复、热键、音频、性能、驱动限帧）。

#[cfg(windows)]
pub mod activation;
#[cfg(windows)]
pub mod audio;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod credentials;
#[cfg(windows)]
pub mod dpi;
#[cfg(windows)]
pub mod dps_graph;
#[cfg(windows)]
pub mod dwm_thumbnail;
#[cfg(windows)]
pub mod eve_paths;
#[cfg(windows)]
pub mod frame_cap;
#[cfg(windows)]
pub mod hotkeys_win;
#[cfg(windows)]
pub mod ime_fix;
#[cfg(windows)]
pub mod perf;
#[cfg(windows)]
pub mod process;
#[cfg(windows)]
pub mod screens;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod single_instance;
#[cfg(windows)]
pub mod tray;

#[cfg(windows)]
pub(crate) fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) fn from_wide_slice(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use exbuddy_core::DataPaths;

    #[test]
    fn enumerates_at_least_one_monitor() {
        let monitors = screens::enumerate_monitors();
        assert!(!monitors.is_empty(), "expected at least one monitor");
        assert!(monitors[0].width > 0 && monitors[0].height > 0);
        assert!(monitors[0].scale_percent >= 50);
    }

    #[test]
    fn reads_current_elevation_without_panic() {
        let _elevated = process::is_current_process_elevated();
    }

    #[test]
    fn collects_environment_report() {
        let temp = std::env::temp_dir().join(format!("exbuddy-win32-test-{}", std::process::id()));
        let paths = DataPaths::new(&temp);
        let report = eve_paths::collect_environment_report(&paths);
        assert!(!report.checked_at.is_empty());
        assert!(!report.monitors.is_empty());
        assert!(report.unified_data_writable);
        let _ = std::fs::remove_dir_all(&temp);
    }
}
