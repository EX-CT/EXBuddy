//! Per-Monitor DPI v2 感知初始化。

use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

/// 启用 Per-Monitor DPI Awareness v2。
/// 若清单或其他库已预先设置 DPI 感知，系统返回错误属正常情况，直接忽略。
pub fn enable_per_monitor_dpi() {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
