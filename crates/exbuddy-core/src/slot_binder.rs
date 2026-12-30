//! 账号槽位运行时绑定器：
//! - 优先按已绑定角色名匹配槽位；
//! - 未登录/选人界面客户端一旦落入某槽位，登录后若仍无明确角色归属，继续保持原 HWND 槽位不跳位。

use std::collections::{HashMap, HashSet};

use crate::config::{AccountSlot, EveAccountProfile, PixelRect, Preset};
use crate::diagnostics::RunningEveClient;

/// 一个已映射到槽位的在线 EVE 客户端。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotAssignment {
    /// 命中的槽位 ID。
    pub slot_id: String,
    /// 槽位在预设中的序号（0-based）。
    pub slot_index: usize,
    /// 槽位显示名。
    pub slot_name: String,
    /// 对应的运行中客户端。
    pub client: RunningEveClient,
    /// 该槽位当前的目标缩略图矩形。
    pub rect: PixelRect,
    /// 槽位高亮色（`#RRGGBB`）。
    pub highlight_color: String,
    /// 是否由角色名显式匹配。
    pub matched_by_character: bool,
    /// 是否跳过循环。
    pub skip_cycle: bool,
}

/// 维护会话期 `hwnd -> slot_id` 粘性映射与临时溢出槽位拖拽位置。
#[derive(Debug, Default)]
pub struct SlotBinder {
    sticky_hwnd_to_slot: HashMap<isize, String>,
    overflow_rects: HashMap<String, PixelRect>,
}

impl SlotBinder {
    /// 创建绑定器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录临时溢出槽位（`overflow-hwnd-*`）的最新位置或尺寸。
    pub fn set_overflow_rect(&mut self, slot_id: impl Into<String>, rect: PixelRect) {
        self.overflow_rects.insert(slot_id.into(), rect);
    }

    /// 计算当前预设与运行中客户端集合的槽位分配方案（不含全局账号表）。
    pub fn assign(&mut self, preset: &Preset, clients: &[RunningEveClient]) -> Vec<SlotAssignment> {
        self.assign_with_accounts(preset, &[], clients)
    }

    /// 计算当前预设与运行中客户端集合的槽位分配方案（支持全局 EVE 账号表自动归组）。
    pub fn assign_with_accounts(
        &mut self,
        preset: &Preset,
        accounts: &[EveAccountProfile],
        clients: &[RunningEveClient],
    ) -> Vec<SlotAssignment> {
        let live_hwnds: HashSet<isize> = clients.iter().map(|c| c.hwnd).collect();
        self.sticky_hwnd_to_slot
            .retain(|hwnd, _| live_hwnds.contains(hwnd));
        let live_overflow_ids: HashSet<String> = live_hwnds
            .iter()
            .map(|h| format!("overflow-hwnd-{h}"))
            .collect();
        self.overflow_rects
            .retain(|id, _| live_overflow_ids.contains(id));

        let slot_by_id: HashMap<&str, (usize, &AccountSlot)> = preset
            .slots
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.as_str(), (i, s)))
            .collect();

        let mut used_slots: HashSet<String> = HashSet::new();
        let mut results: Vec<Option<SlotAssignment>> = vec![None; clients.len()];

        // 第 1 轮：显式角色名匹配（最高优先级）。
        for (ci, client) in clients.iter().enumerate() {
            if let Some(name) = client.character_name.as_deref()
                && let Some((si, slot)) = preset
                    .slots
                    .iter()
                    .enumerate()
                    .find(|(_, s)| {
                        s.matches_character_with_accounts(name, accounts)
                            && !used_slots.contains(&s.id)
                    })
            {
                used_slots.insert(slot.id.clone());
                self.sticky_hwnd_to_slot
                    .insert(client.hwnd, slot.id.clone());
                results[ci] = Some(SlotAssignment {
                    slot_id: slot.id.clone(),
                    slot_index: si,
                    slot_name: slot.name.clone(),
                    client: client.clone(),
                    rect: slot.thumbnail_rect,
                    highlight_color: slot.highlight_color.clone(),
                    matched_by_character: true,
                    skip_cycle: slot.skip_cycle,
                });
            }
        }

        // 第 2 轮：延续会话期 HWND -> Slot 粘性（确保登录界面选人后不跳槽）。
        for (ci, client) in clients.iter().enumerate() {
            if results[ci].is_some() {
                continue;
            }
            if let Some(slot_id) = self.sticky_hwnd_to_slot.get(&client.hwnd).cloned()
                && !used_slots.contains(&slot_id)
                && let Some((si, slot)) = slot_by_id.get(slot_id.as_str()).copied()
            {
                used_slots.insert(slot.id.clone());
                results[ci] = Some(SlotAssignment {
                    slot_id: slot.id.clone(),
                    slot_index: si,
                    slot_name: slot.name.clone(),
                    client: client.clone(),
                    rect: slot.thumbnail_rect,
                    highlight_color: slot.highlight_color.clone(),
                    matched_by_character: false,
                    skip_cycle: slot.skip_cycle,
                });
            }
        }

        // 第 3 轮：把剩余未匹配客户端按顺序填入空闲槽位；若槽位不足，则自动生成临时槽位位置。
        let mut overflow_idx = preset.slots.len();
        for (ci, client) in clients.iter().enumerate() {
            if results[ci].is_some() {
                continue;
            }
            if let Some((si, slot)) = preset
                .slots
                .iter()
                .enumerate()
                .find(|(_, s)| !used_slots.contains(&s.id))
            {
                used_slots.insert(slot.id.clone());
                self.sticky_hwnd_to_slot
                    .insert(client.hwnd, slot.id.clone());
                results[ci] = Some(SlotAssignment {
                    slot_id: slot.id.clone(),
                    slot_index: si,
                    slot_name: slot.name.clone(),
                    client: client.clone(),
                    rect: slot.thumbnail_rect,
                    highlight_color: slot.highlight_color.clone(),
                    matched_by_character: false,
                    skip_cycle: slot.skip_cycle,
                });
            } else {
                let fallback_rect = PixelRect::new(
                    20 + (overflow_idx as i32) * 320,
                    220,
                    320,
                    180,
                );
                let synthetic_id = format!("overflow-hwnd-{}", client.hwnd);
                let rect = self
                    .overflow_rects
                    .get(&synthetic_id)
                    .copied()
                    .unwrap_or(fallback_rect);
                results[ci] = Some(SlotAssignment {
                    slot_id: synthetic_id,
                    slot_index: overflow_idx,
                    slot_name: format!("临时槽位 {}", overflow_idx + 1),
                    client: client.clone(),
                    rect,
                    highlight_color: "#9a8e80".to_owned(),
                    matched_by_character: false,
                    skip_cycle: false,
                });
                overflow_idx += 1;
            }
        }

        results.into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(pid: u32, hwnd: isize, char_name: Option<&str>) -> RunningEveClient {
        RunningEveClient {
            pid,
            hwnd,
            title: char_name
                .map(|n| format!("EVE - {n}"))
                .unwrap_or_else(|| "EVE".to_owned()),
            character_name: char_name.map(str::to_owned),
            is_login_screen: char_name.is_none(),
            is_elevated: Some(false),
        }
    }

    #[test]
    fn keeps_login_client_sticky_and_honors_bound_characters() {
        let mut preset = Preset::default();
        preset.slots[2].bind_character("MainChar");

        let mut binder = SlotBinder::new();
        // 先把登录窗口 A 放入槽位 1，把已绑定角色 MainChar 放入槽位 3。
        let first = binder.assign(
            &preset,
            &[client(100, 10, None), client(200, 20, Some("MainChar"))],
        );
        assert_eq!(first[0].slot_id, preset.slots[0].id);
        assert_eq!(first[1].slot_id, preset.slots[2].id);
        assert!(first[1].matched_by_character);

        // 登录窗口 A 选了个未绑定的小号，依然粘在槽位 1。
        let second = binder.assign(
            &preset,
            &[
                client(100, 10, Some("UnboundAlt")),
                client(200, 20, Some("MainChar")),
            ],
        );
        assert_eq!(second[0].slot_id, preset.slots[0].id);
        assert_eq!(second[1].slot_id, preset.slots[2].id);
    }

    #[test]
    fn preserves_dragged_rect_for_overflow_slot() {
        let preset = Preset::default(); // 3 个预设槽位
        let mut binder = SlotBinder::new();
        let clients = vec![
            client(1, 10, None),
            client(2, 20, None),
            client(3, 30, None),
            client(4, 40, Some("OverflowAlt")),
        ];
        let first = binder.assign(&preset, &clients);
        assert_eq!(first[3].slot_id, "overflow-hwnd-40");

        let moved = PixelRect::new(500, 420, 360, 200);
        binder.set_overflow_rect("overflow-hwnd-40", moved);
        let second = binder.assign(&preset, &clients);
        assert_eq!(second[3].rect, moved);

        // 客户端退出后清理缓存
        let third = binder.assign(&preset, &clients[..3]);
        assert_eq!(third.len(), 3);
        let fourth = binder.assign(&preset, &clients);
        assert_ne!(fourth[3].rect, moved);
    }

    #[test]
    fn matches_all_characters_under_bound_account_to_same_slot() {
        let mut preset = Preset::default();
        preset.slots[2].eve_user_id = Some("28881532".to_owned());
        let accounts = vec![EveAccountProfile {
            user_id: "28881532".to_owned(),
            label: "主账号".to_owned(),
            characters: vec!["Vardal".to_owned(), "SubAlt".to_owned()],
        }];
        let mut binder = SlotBinder::new();
        let a = binder.assign_with_accounts(&preset, &accounts, &[client(1, 10, Some("SubAlt"))]);
        assert_eq!(a[0].slot_id, preset.slots[2].id);
        assert!(a[0].matched_by_character);

        let b = binder.assign_with_accounts(&preset, &accounts, &[client(1, 10, Some("vardal"))]);
        assert_eq!(b[0].slot_id, preset.slots[2].id);
        assert!(b[0].matched_by_character);
    }
}
