//! 固定长度（300 秒）环形缓冲区实时战斗 DPS / 承伤 / 维修 / 电容统计器。
//!
//! - 单角色内存固定约 16 KB，绝不随战斗时长无限增长；
//! - 每次记录 O(1)，每次生成曲线快照 O(时间跨度)；
//! - 空闲/脱战时 `is_active = false`，上层可直接跳过重绘实现 0% 空闲开销。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::gamelogs::{CombatEvent, CombatEventKind};

/// 每角色环形缓冲秒数（5 分钟）。
pub const HISTORY_SECS: usize = 300;

#[derive(Debug, Clone, Copy, Default)]
struct SecondBucket {
    sec: u64,
    out_dmg: i64,
    in_dmg: i64,
    out_max_hit: i64,
    in_max_hit: i64,
    rep_in: i64,
    rep_out: i64,
    cap_in: i64,
    cap_out: i64,
}

impl SecondBucket {
    fn clear_if_stale(&mut self, sec: u64) {
        if self.sec != sec {
            *self = Self {
                sec,
                ..Self::default()
            };
        }
    }

    fn get_if_exact(&self, sec: u64) -> Option<&Self> {
        (self.sec == sec).then_some(self)
    }
}

struct CharacterSeries {
    buckets: Vec<SecondBucket>,
    peak_out_dps: f32,
    peak_in_dps: f32,
    last_event_sec: u64,
}

impl Default for CharacterSeries {
    fn default() -> Self {
        Self {
            buckets: vec![SecondBucket::default(); HISTORY_SECS],
            peak_out_dps: 0.0,
            peak_in_dps: 0.0,
            last_event_sec: 0,
        }
    }
}

impl CharacterSeries {
    fn bucket_mut(&mut self, sec: u64) -> &mut SecondBucket {
        let idx = (sec as usize) % HISTORY_SECS;
        let b = &mut self.buckets[idx];
        b.clear_if_stale(sec);
        b
    }

    fn bucket(&self, sec: u64) -> Option<&SecondBucket> {
        let idx = (sec as usize) % HISTORY_SECS;
        self.buckets[idx].get_if_exact(sec)
    }
}

/// 曲线上的单个每秒采样点（滑动平均速率）。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DpsPoint {
    /// 输出 DPS。
    pub out_dps: f32,
    /// 承受 DPS。
    pub in_dps: f32,
    /// 受到的远程维修 HPS。
    pub rep_in: f32,
    /// 输出的远程维修 HPS。
    pub rep_out: f32,
    /// 电容正流入（收到传电 + 吸到他人电量）GJ/s。
    pub cap_in: f32,
    /// 电容流出/受压（发出传电 + 被毁电/吸电）GJ/s。
    pub cap_out: f32,
}

/// 实时 DPS 曲线与摘要快照（供 Win32 浮窗与 MCP 工具共享）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DpsSnapshot {
    /// 当前视图标签（`"全部角色"` 或具体角色名）。
    pub character_label: String,
    /// 已记录过战斗事件的角色列表。
    pub available_characters: Vec<String>,
    /// 滑动平均窗口（秒）。
    pub avg_window_secs: u32,
    /// 曲线时间跨度（秒）。
    pub graph_span_secs: u32,
    /// 当前输出 DPS。
    pub out_dps: f32,
    /// 当前承受 DPS。
    pub in_dps: f32,
    /// 当前受到维修 HPS。
    pub rep_in_hps: f32,
    /// 当前输出维修 HPS。
    pub rep_out_hps: f32,
    /// 当前电容正流入 GJ/s。
    pub cap_in_gjs: f32,
    /// 当前电容流出/受压 GJ/s。
    pub cap_out_gjs: f32,
    /// 窗口内最大输出单发 α。
    pub out_max_hit: i64,
    /// 窗口内最大承伤单发 α。
    pub in_max_hit: i64,
    /// 历史峰值输出 DPS（至重置前）。
    pub peak_out_dps: f32,
    /// 历史峰值承受 DPS（至重置前）。
    pub peak_in_dps: f32,
    /// 当前曲线范围内是否存在活跃数据。
    pub is_active: bool,
    /// 按秒排列的滑动平均点序列（从旧到新）。
    pub series: Vec<DpsPoint>,
}

/// 多角色实时战斗 DPS 跟踪器。
#[derive(Default)]
pub struct CombatDpsTracker {
    chars: BTreeMap<String, CharacterSeries>,
}

impl CombatDpsTracker {
    /// 创建跟踪器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 写入一条标准化战斗事件（`now_sec` 为启动以来的单调秒数）。
    pub fn record_event(&mut self, event: &CombatEvent, now_sec: u64) {
        let Some(amt) = event.amount.filter(|&v| v > 0) else {
            return;
        };
        let char_name = if event.character.trim().is_empty() {
            "Unknown"
        } else {
            event.character.trim()
        };
        let series = self.chars.entry(char_name.to_owned()).or_default();
        let b = series.bucket_mut(now_sec);
        let mut touched = true;
        match event.kind {
            CombatEventKind::OutgoingDamage => {
                b.out_dmg = b.out_dmg.saturating_add(amt);
                b.out_max_hit = b.out_max_hit.max(amt);
            }
            CombatEventKind::IncomingDamage => {
                b.in_dmg = b.in_dmg.saturating_add(amt);
                b.in_max_hit = b.in_max_hit.max(amt);
            }
            CombatEventKind::RemoteRepIn => {
                b.rep_in = b.rep_in.saturating_add(amt);
            }
            CombatEventKind::RemoteRepOut => {
                b.rep_out = b.rep_out.saturating_add(amt);
            }
            CombatEventKind::CapTransferIn | CombatEventKind::CapDrainOut => {
                b.cap_in = b.cap_in.saturating_add(amt);
            }
            CombatEventKind::CapTransferOut | CombatEventKind::CapDrainIn => {
                b.cap_out = b.cap_out.saturating_add(amt);
            }
            _ => touched = false,
        }
        if touched {
            series.last_event_sec = series.last_event_sec.max(now_sec);
        }
    }

    /// 注入一段 30 秒模拟战斗波动（供玩家停站时预览曲线）。
    pub fn inject_demo_burst(&mut self, now_sec: u64) {
        let demo_name = "演示角色".to_owned();
        let series = self.chars.entry(demo_name).or_default();
        for offset in (0..30).rev() {
            let sec = now_sec.saturating_sub(offset);
            let t = (30 - offset) as f32;
            let out_dmg = (420.0 + (t * 0.45).sin() * 260.0 + (t * 0.18).cos() * 120.0).max(0.0) as i64;
            let in_dmg = (210.0 + (t * 0.35 + 1.2).sin() * 150.0).max(0.0) as i64;
            let rep_in = if offset % 3 == 0 { 320 } else { 0 };
            let cap_in = if offset % 4 == 0 { 160 } else { 0 };
            let b = series.bucket_mut(sec);
            b.out_dmg = b.out_dmg.saturating_add(out_dmg);
            b.in_dmg = b.in_dmg.saturating_add(in_dmg);
            b.out_max_hit = b.out_max_hit.max(out_dmg);
            b.in_max_hit = b.in_max_hit.max(in_dmg);
            b.rep_in = b.rep_in.saturating_add(rep_in);
            b.cap_in = b.cap_in.saturating_add(cap_in);
        }
        series.last_event_sec = series.last_event_sec.max(now_sec);
    }

    /// 清空全部统计与峰值。
    pub fn reset(&mut self) {
        self.chars.clear();
    }

    /// 计算滑动平均曲线快照（支持全号汇总或单角色筛选）。
    pub fn snapshot(
        &mut self,
        now_sec: u64,
        character_filter: Option<&str>,
        avg_window_secs: u32,
        graph_span_secs: u32,
    ) -> DpsSnapshot {
        let win = (avg_window_secs.clamp(1, 60)) as usize;
        let span = (graph_span_secs.clamp(10, HISTORY_SECS as u32)) as usize;
        let available_characters: Vec<String> = self.chars.keys().cloned().collect();

        let filter = character_filter
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let character_label = filter
            .map(str::to_owned)
            .unwrap_or_else(|| "全部角色".to_owned());

        let selected: Vec<&CharacterSeries> = match filter {
            Some(target) => self
                .chars
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(target))
                .map(|(_, s)| s)
                .collect(),
            None => self.chars.values().collect(),
        };

        let total_len = span + win;
        let base_sec = now_sec as i64 - (total_len as i64 - 1);

        // 构造原始每秒数组，保证最后一个下标 total_len - 1 恒对应 now_sec
        let mut raw_out = vec![0i64; total_len];
        let mut raw_in = vec![0i64; total_len];
        let mut raw_rep_in = vec![0i64; total_len];
        let mut raw_rep_out = vec![0i64; total_len];
        let mut raw_cap_in = vec![0i64; total_len];
        let mut raw_cap_out = vec![0i64; total_len];

        let mut out_max_hit = 0i64;
        let mut in_max_hit = 0i64;
        let win_start_sec = now_sec.saturating_sub((win - 1) as u64);

        for s in &selected {
            for i in 0..total_len {
                let sec_i64 = base_sec + i as i64;
                if sec_i64 < 0 {
                    continue;
                }
                let sec = sec_i64 as u64;
                if let Some(b) = s.bucket(sec) {
                    raw_out[i] = raw_out[i].saturating_add(b.out_dmg);
                    raw_in[i] = raw_in[i].saturating_add(b.in_dmg);
                    raw_rep_in[i] = raw_rep_in[i].saturating_add(b.rep_in);
                    raw_rep_out[i] = raw_rep_out[i].saturating_add(b.rep_out);
                    raw_cap_in[i] = raw_cap_in[i].saturating_add(b.cap_in);
                    raw_cap_out[i] = raw_cap_out[i].saturating_add(b.cap_out);
                    if sec >= win_start_sec {
                        out_max_hit = out_max_hit.max(b.out_max_hit);
                        in_max_hit = in_max_hit.max(b.in_max_hit);
                    }
                }
            }
        }

        // 前缀和计算每个采样点的固定窗口滑动平均
        let build_prefix = |arr: &[i64]| {
            let mut pref = Vec::with_capacity(arr.len() + 1);
            pref.push(0i64);
            for &v in arr {
                pref.push(pref.last().copied().unwrap_or(0).saturating_add(v));
            }
            pref
        };
        let p_out = build_prefix(&raw_out);
        let p_in = build_prefix(&raw_in);
        let p_rep_in = build_prefix(&raw_rep_in);
        let p_rep_out = build_prefix(&raw_rep_out);
        let p_cap_in = build_prefix(&raw_cap_in);
        let p_cap_out = build_prefix(&raw_cap_out);

        let inv_w = 1.0 / (win as f32);
        let mut series = Vec::with_capacity(span);
        let mut peak_out = 0.0f32;
        let mut peak_in = 0.0f32;
        let mut any_nonzero = false;

        for idx in 0..span {
            let hi = idx + win + 1;
            let lo = idx + 1;
            let out_dps = (p_out[hi] - p_out[lo]) as f32 * inv_w;
            let in_dps = (p_in[hi] - p_in[lo]) as f32 * inv_w;
            let rep_in = (p_rep_in[hi] - p_rep_in[lo]) as f32 * inv_w;
            let rep_out = (p_rep_out[hi] - p_rep_out[lo]) as f32 * inv_w;
            let cap_in = (p_cap_in[hi] - p_cap_in[lo]) as f32 * inv_w;
            let cap_out = (p_cap_out[hi] - p_cap_out[lo]) as f32 * inv_w;
            peak_out = peak_out.max(out_dps);
            peak_in = peak_in.max(in_dps);
            if out_dps > 0.0 || in_dps > 0.0 || rep_in > 0.0 || rep_out > 0.0 || cap_in > 0.0 || cap_out > 0.0 {
                any_nonzero = true;
            }
            series.push(DpsPoint {
                out_dps,
                in_dps,
                rep_in,
                rep_out,
                cap_in,
                cap_out,
            });
        }

        // 更新单角色历史峰值
        if let Some(target) = filter
            && let Some((_, cs)) = self
                .chars
                .iter_mut()
                .find(|(n, _)| n.eq_ignore_ascii_case(target))
        {
            cs.peak_out_dps = cs.peak_out_dps.max(peak_out);
            cs.peak_in_dps = cs.peak_in_dps.max(peak_in);
            peak_out = cs.peak_out_dps;
            peak_in = cs.peak_in_dps;
        }

        let last = series.last().copied().unwrap_or_default();
        DpsSnapshot {
            character_label,
            available_characters,
            avg_window_secs: win as u32,
            graph_span_secs: span as u32,
            out_dps: last.out_dps,
            in_dps: last.in_dps,
            rep_in_hps: last.rep_in,
            rep_out_hps: last.rep_out,
            cap_in_gjs: last.cap_in,
            cap_out_gjs: last.cap_out,
            out_max_hit,
            in_max_hit,
            peak_out_dps: peak_out,
            peak_in_dps: peak_in,
            is_active: any_nonzero,
            series,
        }
    }

    /// 返回缩略图左下角精简摘要（全零时返回 `None`，不遮挡画面）。
    pub fn thumbnail_summary(
        &self,
        character: &str,
        now_sec: u64,
        avg_window_secs: u32,
    ) -> Option<String> {
        let s = self
            .chars
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(character.trim()))
            .map(|(_, s)| s)?;
        let win = avg_window_secs.clamp(1, 60) as u64;
        let start = now_sec.saturating_sub(win - 1);
        let mut out_sum = 0i64;
        let mut in_sum = 0i64;
        let mut out_max = 0i64;
        for sec in start..=now_sec {
            if let Some(b) = s.bucket(sec) {
                out_sum = out_sum.saturating_add(b.out_dmg);
                in_sum = in_sum.saturating_add(b.in_dmg);
                out_max = out_max.max(b.out_max_hit);
            }
        }
        if out_sum == 0 && in_sum == 0 {
            return None;
        }
        let out_dps = (out_sum as f32 / win as f32).round() as i64;
        let in_dps = (in_sum as f32 / win as f32).round() as i64;
        let mut parts = Vec::with_capacity(2);
        if out_dps > 0 || out_max > 0 {
            parts.push(format!("OUT {} (α{})", fmt_short(out_dps), fmt_short(out_max)));
        }
        if in_dps > 0 {
            parts.push(format!("IN {}", fmt_short(in_dps)));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// 返回角色最近 `span_secs` 秒的滑动平均 `(out_dps, in_dps)` 迷你波形序列。
    /// 若全程均为 0 则返回空 `Vec`，保证脱战 0 绘制开销。
    pub fn thumbnail_sparkline(
        &self,
        character: &str,
        now_sec: u64,
        avg_window_secs: u32,
        span_secs: u32,
    ) -> Vec<(f32, f32)> {
        let Some(s) = self
            .chars
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(character.trim()))
            .map(|(_, s)| s)
        else {
            return Vec::new();
        };
        let win = avg_window_secs.clamp(1, 60) as usize;
        let span = span_secs.clamp(10, 120) as usize;
        let total_len = span + win;
        let base_sec = now_sec as i64 - (total_len as i64 - 1);

        let mut p_out = vec![0i64; total_len + 1];
        let mut p_in = vec![0i64; total_len + 1];
        for i in 0..total_len {
            let mut o = 0i64;
            let mut inn = 0i64;
            let sec_i64 = base_sec + i as i64;
            if sec_i64 >= 0
                && let Some(b) = s.bucket(sec_i64 as u64)
            {
                o = b.out_dmg;
                inn = b.in_dmg;
            }
            p_out[i + 1] = p_out[i].saturating_add(o);
            p_in[i + 1] = p_in[i].saturating_add(inn);
        }

        let inv_w = 1.0 / (win as f32);
        let mut out = Vec::with_capacity(span);
        let mut any_nonzero = false;
        for idx in 0..span {
            let hi = idx + win + 1;
            let lo = idx + 1;
            let od = (p_out[hi] - p_out[lo]) as f32 * inv_w;
            let id = (p_in[hi] - p_in[lo]) as f32 * inv_w;
            if od > 0.0 || id > 0.0 {
                any_nonzero = true;
            }
            out.push((od, id));
        }
        if any_nonzero { out } else { Vec::new() }
    }
}

fn fmt_short(v: i64) -> String {
    if v >= 1_000_000 {
        format!("{:.1}M", v as f64 / 1_000_000.0)
    } else if v >= 10_000 {
        format!("{:.1}k", v as f64 / 1_000.0)
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dmg_ev(ch: &str, kind: CombatEventKind, amount: i64) -> CombatEvent {
        CombatEvent {
            timestamp_utc: "2026.12.28 04:00:00".to_owned(),
            character: ch.to_owned(),
            kind,
            amount: Some(amount),
            system_name: None,
            repair_layer: None,
            target: None,
            weapon: None,
            raw_text: String::new(),
        }
    }

    #[test]
    fn computes_moving_average_and_filters_character() {
        let mut tracker = CombatDpsTracker::new();
        for s in 10..20 {
            tracker.record_event(&dmg_ev("PilotA", CombatEventKind::OutgoingDamage, 500), s);
            tracker.record_event(&dmg_ev("PilotB", CombatEventKind::OutgoingDamage, 300), s);
        }
        let all = tracker.snapshot(19, None, 10, 30);
        assert!((all.out_dps - 800.0).abs() < 0.01);
        assert_eq!(all.out_max_hit, 500);
        assert!(all.is_active);

        let only_a = tracker.snapshot(19, Some("pilota"), 10, 30);
        assert!((only_a.out_dps - 500.0).abs() < 0.01);
        assert_eq!(only_a.available_characters.len(), 2);

        let thumb = tracker.thumbnail_summary("PilotA", 19, 10).expect("summary");
        assert!(thumb.contains("OUT 500"));

        let spark = tracker.thumbnail_sparkline("PilotA", 19, 10, 20);
        assert_eq!(spark.len(), 20);
        assert!((spark.last().unwrap().0 - 500.0).abs() < 0.01);
        assert!(tracker.thumbnail_sparkline("NoSuchPilot", 19, 10, 20).is_empty());
    }

    #[test]
    fn handles_ring_buffer_wraparound_without_stale_data() {
        let mut tracker = CombatDpsTracker::new();
        tracker.record_event(&dmg_ev("PilotA", CombatEventKind::IncomingDamage, 9999), 5);
        // 超过 300s 周期覆盖同一个槽位下标
        tracker.record_event(
            &dmg_ev("PilotA", CombatEventKind::IncomingDamage, 100),
            5 + HISTORY_SECS as u64,
        );
        let snap = tracker.snapshot(5 + HISTORY_SECS as u64, Some("PilotA"), 10, 30);
        assert!((snap.in_dps - 10.0).abs() < 0.01);
        assert_eq!(snap.in_max_hit, 100);
    }
}
