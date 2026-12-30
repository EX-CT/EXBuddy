//! 显示器枚举与 Per-Monitor DPI 检测。

use std::collections::BTreeSet;

use exbuddy_core::MonitorInfo;
use windows::Win32::Foundation::{LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

unsafe extern "system" fn monitor_enum_proc(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info.monitorInfo).cast()) }.as_bool() {
        return TRUE;
    }

    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    if dpi_x == 0 {
        dpi_x = 96;
    }
    let scale_percent = (dpi_x * 100 + 48) / 96;
    let mr = info.monitorInfo.rcMonitor;
    let wr = info.monitorInfo.rcWork;
    let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
    let name = crate::from_wide_slice(&info.szDevice);

    list.push(MonitorInfo {
        name,
        x: mr.left,
        y: mr.top,
        width: (mr.right - mr.left).max(0) as u32,
        height: (mr.bottom - mr.top).max(0) as u32,
        work_x: wr.left,
        work_y: wr.top,
        work_w: (wr.right - wr.left).max(0) as u32,
        work_h: (wr.bottom - wr.top).max(0) as u32,
        dpi_x,
        scale_percent,
        is_primary,
    });
    TRUE
}

/// 枚举当前全部显示器及其物理像素边界与有效 DPI。
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let lparam = LPARAM(&raw mut monitors as isize);
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(monitor_enum_proc), lparam) };
    // 主显示器优先排列，其次按 X/Y 坐标排序。
    monitors.sort_by_key(|m| (!m.is_primary, m.x, m.y));
    monitors
}

/// 判断显示器集合之间是否存在混合 DPI 缩放。
pub fn has_mixed_dpi(monitors: &[MonitorInfo]) -> bool {
    let distinct: BTreeSet<u32> = monitors.iter().map(|m| m.scale_percent).collect();
    distinct.len() > 1
}
