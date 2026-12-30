//! 像素级布局引擎：0px 零间距磁吸、横排/竖排/网格拼接、同步缩放与离屏急救归位。

use crate::config::{AccountSlot, PixelRect, UtilitySlot};
use crate::diagnostics::MonitorInfo;

/// 槽位一键对齐模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignMode {
    /// 水平一字排开。
    Horizontal,
    /// 垂直一列排开。
    Vertical,
    /// 指定列数的网格拼接。
    Grid {
        /// 每行列数（至少 1）。
        cols: usize,
    },
}

/// 吸附参考线坐标（用于可视化辅助提示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapGuide {
    /// 垂直参考线（X 像素坐标）。
    Vertical(i32),
    /// 水平参考线（Y 像素坐标）。
    Horizontal(i32),
}

/// 对候选矩形执行像素级边缘磁吸（默认 `gap_px = 0` 实现无缝贴合）。
pub fn snap_rect(
    mut candidate: PixelRect,
    others: &[PixelRect],
    monitors: &[MonitorInfo],
    threshold_px: i32,
    gap_px: i32,
) -> (PixelRect, Vec<SnapGuide>) {
    let threshold = threshold_px.max(0);
    let gap = gap_px.max(0);
    let mut guides = Vec::new();

    let mut best_dx: Option<(i32, i32, i32)> = None; // (abs, delta, guide_x)
    let mut best_dy: Option<(i32, i32, i32)> = None; // (abs, delta, guide_y)

    let mut consider_x = |delta: i32, guide_x: i32| {
        let abs = delta.abs();
        if abs <= threshold && best_dx.is_none_or(|(prev, _, _)| abs < prev) {
            best_dx = Some((abs, delta, guide_x));
        }
    };
    let mut consider_y = |delta: i32, guide_y: i32| {
        let abs = delta.abs();
        if abs <= threshold && best_dy.is_none_or(|(prev, _, _)| abs < prev) {
            best_dy = Some((abs, delta, guide_y));
        }
    };

    // 1. 吸附其他缩略图四边（同边对齐 + 间距贴合）
    for other in others {
        consider_x(other.x - candidate.x, other.x);
        consider_x(other.right() - candidate.right(), other.right());
        consider_x(other.right() + gap - candidate.x, other.right());
        consider_x(other.x - gap - candidate.right(), other.x);

        consider_y(other.y - candidate.y, other.y);
        consider_y(other.bottom() - candidate.bottom(), other.bottom());
        consider_y(other.bottom() + gap - candidate.y, other.bottom());
        consider_y(other.y - gap - candidate.bottom(), other.y);
    }

    // 2. 吸附显示器工作区四边
    for m in monitors {
        let right = m.work_x + m.work_w as i32;
        let bottom = m.work_y + m.work_h as i32;
        consider_x(m.work_x - candidate.x, m.work_x);
        consider_x(right - candidate.right(), right);
        consider_y(m.work_y - candidate.y, m.work_y);
        consider_y(bottom - candidate.bottom(), bottom);
    }

    if let Some((_, dx, gx)) = best_dx {
        candidate.x = candidate.x.saturating_add(dx);
        guides.push(SnapGuide::Vertical(gx));
    }
    if let Some((_, dy, gy)) = best_dy {
        candidate.y = candidate.y.saturating_add(dy);
        guides.push(SnapGuide::Horizontal(gy));
    }

    (candidate, guides)
}

/// 按指定模式与间距（默认 `0px`）排列全部槽位缩略图。
pub fn align_slots(slots: &mut [AccountSlot], mode: AlignMode, origin: (i32, i32), gap_px: i32) {
    if slots.is_empty() {
        return;
    }
    let gap = gap_px.max(0);
    let (origin_x, origin_y) = origin;

    match mode {
        AlignMode::Horizontal => {
            let mut cursor_x = origin_x;
            for slot in slots {
                slot.thumbnail_rect.x = cursor_x;
                slot.thumbnail_rect.y = origin_y;
                cursor_x = cursor_x.saturating_add(slot.thumbnail_rect.width as i32 + gap);
            }
        }
        AlignMode::Vertical => {
            let mut cursor_y = origin_y;
            for slot in slots {
                slot.thumbnail_rect.x = origin_x;
                slot.thumbnail_rect.y = cursor_y;
                cursor_y = cursor_y.saturating_add(slot.thumbnail_rect.height as i32 + gap);
            }
        }
        AlignMode::Grid { cols } => {
            let cols = cols.max(1);
            let cell_w = slots
                .iter()
                .map(|s| s.thumbnail_rect.width)
                .max()
                .unwrap_or(320);
            let cell_h = slots
                .iter()
                .map(|s| s.thumbnail_rect.height)
                .max()
                .unwrap_or(180);
            for (idx, slot) in slots.iter_mut().enumerate() {
                let col = (idx % cols) as i32;
                let row = (idx / cols) as i32;
                slot.thumbnail_rect.x = origin_x.saturating_add(col * (cell_w as i32 + gap));
                slot.thumbnail_rect.y = origin_y.saturating_add(row * (cell_h as i32 + gap));
            }
        }
    }
}

/// 判断矩形是否与任一显示器工作区有足够重叠；若完全离屏，则拉回主显示器工作区内。
pub fn clamp_rect_to_monitors(rect: PixelRect, monitors: &[MonitorInfo]) -> PixelRect {
    if monitors.is_empty() {
        return rect;
    }
    let visible = monitors.iter().any(|m| {
        let m_right = m.work_x + m.work_w as i32;
        let m_bottom = m.work_y + m.work_h as i32;
        let overlap_w = (rect.right().min(m_right) - rect.x.max(m.work_x)).max(0);
        let overlap_h = (rect.bottom().min(m_bottom) - rect.y.max(m.work_y)).max(0);
        overlap_w >= 48 && overlap_h >= 36
    });
    if visible {
        return rect;
    }
    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .unwrap_or(&monitors[0]);
    let max_x = (primary.work_x + primary.work_w as i32 - rect.width as i32).max(primary.work_x);
    let max_y = (primary.work_y + primary.work_h as i32 - rect.height as i32).max(primary.work_y);
    PixelRect::new(
        rect.x.clamp(primary.work_x, max_x),
        rect.y.clamp(primary.work_y, max_y),
        rect.width,
        rect.height,
    )
}

/// 一键将全部槽位拉回主屏可见区域并按 0px 横排或网格整齐摆放。
pub fn rescue_all_slots_to_primary(slots: &mut [AccountSlot], monitors: &[MonitorInfo]) {
    let origin = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| (m.work_x + 20, m.work_y + 20))
        .unwrap_or((20, 20));
    align_slots(slots, AlignMode::Horizontal, origin, 0);
}

/// 同步缩放全部槽位到统一宽高（保持各自左上角坐标不变）。
pub fn sync_resize_slots(slots: &mut [AccountSlot], width: u32, height: u32) {
    let w = width.clamp(120, 1920);
    let h = height.clamp(68, 1080);
    for slot in slots {
        slot.thumbnail_rect.width = w;
        slot.thumbnail_rect.height = h;
    }
}

/// 同步排列账号槽位与可选功能窗槽位（例如 3 个角色小窗 + 1 个功能窗组成无缝 2×2 网格）。
pub fn align_slots_with_utility(
    slots: &mut [AccountSlot],
    utility: Option<&mut UtilitySlot>,
    mode: AlignMode,
    origin: (i32, i32),
    gap_px: i32,
) {
    align_slots(slots, mode, origin, gap_px);
    let Some(u) = utility.filter(|u| u.enabled) else {
        return;
    };
    let gap = gap_px.max(0);
    let (origin_x, origin_y) = origin;

    match mode {
        AlignMode::Horizontal => {
            let (cell_w, cell_h) = slots
                .last()
                .map(|s| (s.thumbnail_rect.width, s.thumbnail_rect.height))
                .unwrap_or((u.rect.width, u.rect.height));
            let next_x = slots
                .last()
                .map(|s| s.thumbnail_rect.right().saturating_add(gap))
                .unwrap_or(origin_x);
            u.rect = PixelRect::new(next_x, origin_y, cell_w, cell_h);
        }
        AlignMode::Vertical => {
            let (cell_w, cell_h) = slots
                .last()
                .map(|s| (s.thumbnail_rect.width, s.thumbnail_rect.height))
                .unwrap_or((u.rect.width, u.rect.height));
            let next_y = slots
                .last()
                .map(|s| s.thumbnail_rect.bottom().saturating_add(gap))
                .unwrap_or(origin_y);
            u.rect = PixelRect::new(origin_x, next_y, cell_w, cell_h);
        }
        AlignMode::Grid { cols } => {
            let cols = cols.max(1);
            let cell_w = slots
                .iter()
                .map(|s| s.thumbnail_rect.width)
                .max()
                .unwrap_or(u.rect.width.max(220));
            let cell_h = slots
                .iter()
                .map(|s| s.thumbnail_rect.height)
                .max()
                .unwrap_or(u.rect.height.max(68));
            let idx = slots.len();
            let col = (idx % cols) as i32;
            let row = (idx / cols) as i32;
            u.rect = PixelRect::new(
                origin_x.saturating_add(col * (cell_w as i32 + gap)),
                origin_y.saturating_add(row * (cell_h as i32 + gap)),
                cell_w,
                cell_h,
            );
        }
    }
}

/// 一键将全部槽位与可选功能窗拉回主屏可见区域并按 0px 横排。
pub fn rescue_all_with_utility(
    slots: &mut [AccountSlot],
    utility: Option<&mut UtilitySlot>,
    monitors: &[MonitorInfo],
) {
    let origin = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| (m.work_x + 20, m.work_y + 20))
        .unwrap_or((20, 20));
    align_slots_with_utility(slots, utility, AlignMode::Horizontal, origin, 0);
}

/// 同步缩放全部槽位与可选功能窗槽位到统一宽高。
pub fn sync_resize_slots_with_utility(
    slots: &mut [AccountSlot],
    utility: Option<&mut UtilitySlot>,
    width: u32,
    height: u32,
) {
    sync_resize_slots(slots, width, height);
    if let Some(u) = utility.filter(|u| u.enabled) {
        u.rect.width = width.clamp(220, 1920);
        u.rect.height = height.clamp(68, 1080);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primary_1080p() -> MonitorInfo {
        MonitorInfo {
            name: "DISPLAY1".to_owned(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_w: 1920,
            work_h: 1040,
            dpi_x: 96,
            scale_percent: 100,
            is_primary: true,
        }
    }

    #[test]
    fn snap_rect_snaps_with_zero_gap() {
        let a = PixelRect::new(20, 20, 320, 180);
        let candidate = PixelRect::new(346, 24, 320, 180);
        let (snapped, guides) = snap_rect(candidate, &[a], &[primary_1080p()], 10, 0);
        assert_eq!(snapped.x, 340);
        assert_eq!(snapped.y, 20);
        assert!(!guides.is_empty());
    }

    #[test]
    fn align_grid_places_two_columns() {
        let mut slots: Vec<AccountSlot> = (0..3)
            .map(|i| AccountSlot::new_indexed(i, PixelRect::new(0, 0, 320, 180)))
            .collect();
        align_slots(&mut slots, AlignMode::Grid { cols: 2 }, (10, 10), 0);
        assert_eq!(slots[0].thumbnail_rect, PixelRect::new(10, 10, 320, 180));
        assert_eq!(slots[1].thumbnail_rect, PixelRect::new(330, 10, 320, 180));
        assert_eq!(slots[2].thumbnail_rect, PixelRect::new(10, 190, 320, 180));
    }

    #[test]
    fn clamp_rescues_offscreen_window() {
        let off = PixelRect::new(5000, -800, 320, 180);
        let clamped = clamp_rect_to_monitors(off, &[primary_1080p()]);
        assert_eq!(clamped.x, 1600);
        assert_eq!(clamped.y, 0);
    }

    #[test]
    fn aligns_three_slots_and_utility_into_2x2_grid() {
        let mut slots: Vec<AccountSlot> = (0..3)
            .map(|i| AccountSlot::new_indexed(i, PixelRect::new(0, 0, 264, 148)))
            .collect();
        let mut util = UtilitySlot::default();
        align_slots_with_utility(
            &mut slots,
            Some(&mut util),
            AlignMode::Grid { cols: 2 },
            (1310, 54),
            0,
        );
        assert_eq!(slots[0].thumbnail_rect, PixelRect::new(1310, 54, 264, 148));
        assert_eq!(slots[1].thumbnail_rect, PixelRect::new(1574, 54, 264, 148));
        assert_eq!(slots[2].thumbnail_rect, PixelRect::new(1310, 202, 264, 148));
        assert_eq!(util.rect, PixelRect::new(1574, 202, 264, 148));
    }
}
