//! EVE 游戏内快捷键（`cmd.customCmds`）中文目录、Win32 VK 键码双向转换与冲突检测。

use std::collections::BTreeMap;

/// 单条常见 EVE 游戏内快捷命令定义。
#[derive(Debug, Clone, Copy)]
pub struct EveShortcutDef {
    /// EVE 内部命令名（如 `CmdRefreshDirectionalScan`）。
    pub cmd: &'static str,
    /// 中文说明。
    pub label_zh: &'static str,
    /// 分类名。
    pub category: &'static str,
    /// 默认快捷键提示（仅供参考）。
    pub default_hint: &'static str,
}

/// 分类顺序。
pub const SHORTCUT_CATEGORIES: &[&str] = &[
    "装备与超载",
    "飞行与锁定",
    "无人机与扫描",
    "舰队广播与标记",
    "常用窗口",
];

/// 高频 EVE 游戏内快捷命令目录（编辑时保留 `.dat` 中任何未列出的其他 `Cmd*`）。
pub const EVE_SHORTCUT_CATALOG: &[EveShortcutDef] = &[
    // 装备与超载
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot1", label_zh: "高槽 1", category: "装备与超载", default_hint: "F1" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot2", label_zh: "高槽 2", category: "装备与超载", default_hint: "F2" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot3", label_zh: "高槽 3", category: "装备与超载", default_hint: "F3" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot4", label_zh: "高槽 4", category: "装备与超载", default_hint: "F4" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot5", label_zh: "高槽 5", category: "装备与超载", default_hint: "F5" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot6", label_zh: "高槽 6", category: "装备与超载", default_hint: "F6" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot7", label_zh: "高槽 7", category: "装备与超载", default_hint: "F7" },
    EveShortcutDef { cmd: "CmdActivateHighPowerSlot8", label_zh: "高槽 8", category: "装备与超载", default_hint: "F8" },
    EveShortcutDef { cmd: "CmdActivateMediumPowerSlot1", label_zh: "中槽 1", category: "装备与超载", default_hint: "Alt+F1" },
    EveShortcutDef { cmd: "CmdActivateMediumPowerSlot2", label_zh: "中槽 2", category: "装备与超载", default_hint: "Alt+F2" },
    EveShortcutDef { cmd: "CmdActivateMediumPowerSlot3", label_zh: "中槽 3", category: "装备与超载", default_hint: "Alt+F3" },
    EveShortcutDef { cmd: "CmdActivateMediumPowerSlot4", label_zh: "中槽 4", category: "装备与超载", default_hint: "Alt+F4" },
    EveShortcutDef { cmd: "CmdActivateLowPowerSlot1", label_zh: "低槽 1", category: "装备与超载", default_hint: "Ctrl+F1" },
    EveShortcutDef { cmd: "CmdActivateLowPowerSlot2", label_zh: "低槽 2", category: "装备与超载", default_hint: "Ctrl+F2" },
    EveShortcutDef { cmd: "CmdActivateLowPowerSlot3", label_zh: "低槽 3", category: "装备与超载", default_hint: "Ctrl+F3" },
    EveShortcutDef { cmd: "CmdActivateLowPowerSlot4", label_zh: "低槽 4", category: "装备与超载", default_hint: "Ctrl+F4" },
    EveShortcutDef { cmd: "CmdOverloadHighPowerRack", label_zh: "超载全部高槽", category: "装备与超载", default_hint: "Shift+Ctrl+1" },
    EveShortcutDef { cmd: "CmdOverloadMediumPowerRack", label_zh: "超载全部中槽", category: "装备与超载", default_hint: "Shift+Ctrl+2" },
    EveShortcutDef { cmd: "CmdOverloadLowPowerRack", label_zh: "超载全部低槽", category: "装备与超载", default_hint: "Shift+Ctrl+3" },
    EveShortcutDef { cmd: "CmdReloadAmmo", label_zh: "重新装填弹药", category: "装备与超载", default_hint: "Ctrl+R" },
    // 飞行与锁定
    EveShortcutDef { cmd: "CmdStopShip", label_zh: "停船", category: "飞行与锁定", default_hint: "Ctrl+Space" },
    EveShortcutDef { cmd: "CmdSetShipFullSpeed", label_zh: "全速前进", category: "飞行与锁定", default_hint: "Ctrl+Alt+Space" },
    EveShortcutDef { cmd: "CmdApproachItem", label_zh: "接近目标", category: "飞行与锁定", default_hint: "Q" },
    EveShortcutDef { cmd: "CmdOrbitItem", label_zh: "环绕目标", category: "飞行与锁定", default_hint: "W" },
    EveShortcutDef { cmd: "CmdKeepAtRange", label_zh: "保持距离", category: "飞行与锁定", default_hint: "E" },
    EveShortcutDef { cmd: "CmdWarpToItem", label_zh: "跃迁至目标", category: "飞行与锁定", default_hint: "S" },
    EveShortcutDef { cmd: "CmdLockTargetItem", label_zh: "锁定目标", category: "飞行与锁定", default_hint: "Ctrl" },
    EveShortcutDef { cmd: "CmdUnlockTargetItem", label_zh: "解锁当前目标", category: "飞行与锁定", default_hint: "Shift+Ctrl" },
    // 无人机与扫描
    EveShortcutDef { cmd: "CmdLaunchDrones", label_zh: "释放无人机", category: "无人机与扫描", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdDronesEngage", label_zh: "无人机集火", category: "无人机与扫描", default_hint: "F" },
    EveShortcutDef { cmd: "CmdDronesReturnToBay", label_zh: "无人机收回舱", category: "无人机与扫描", default_hint: "Shift+R" },
    EveShortcutDef { cmd: "CmdDronesReturnAndOrbit", label_zh: "无人机返航环绕", category: "无人机与扫描", default_hint: "Shift+Alt+R" },
    EveShortcutDef { cmd: "CmdRefreshDirectionalScan", label_zh: "刷新定向扫描 (D-Scan)", category: "无人机与扫描", default_hint: "V" },
    EveShortcutDef { cmd: "CmdRefreshProbeScan", label_zh: "执行探针扫描", category: "无人机与扫描", default_hint: "B" },
    EveShortcutDef { cmd: "CmdToggleSolarSystemMap", label_zh: "开关星系图", category: "无人机与扫描", default_hint: "F9" },
    // 舰队广播与标记
    EveShortcutDef { cmd: "CmdBroadcastNeedShield", label_zh: "广播：需要护盾维修", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdBroadcastNeedArmor", label_zh: "广播：需要装甲维修", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdBroadcastNeedCapacitor", label_zh: "广播：需要电容", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdBroadcastTarget", label_zh: "广播：集火目标", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdBroadcastAlignTo", label_zh: "广播：朝向对齐", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_1", label_zh: "目标标记 1", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_2", label_zh: "目标标记 2", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_3", label_zh: "目标标记 3", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_A", label_zh: "目标标记 A", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_B", label_zh: "目标标记 B", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_C", label_zh: "目标标记 C", category: "舰队广播与标记", default_hint: "未设" },
    EveShortcutDef { cmd: "CmdTagItem_X", label_zh: "目标标记 X", category: "舰队广播与标记", default_hint: "未设" },
    // 常用窗口
    EveShortcutDef { cmd: "OpenInventory", label_zh: "开关仓库 / 货舱", category: "常用窗口", default_hint: "Alt+C" },
    EveShortcutDef { cmd: "OpenLocations", label_zh: "开关地点 / 书签", category: "常用窗口", default_hint: "L" },
    EveShortcutDef { cmd: "OpenDirectionalScanner", label_zh: "开关定向扫描器", category: "常用窗口", default_hint: "Alt+D" },
    EveShortcutDef { cmd: "OpenScanner", label_zh: "开关探针扫描器", category: "常用窗口", default_hint: "Alt+P" },
    EveShortcutDef { cmd: "OpenOverviewSettings", label_zh: "打开总览设置", category: "常用窗口", default_hint: "未设" },
    EveShortcutDef { cmd: "OpenFleet", label_zh: "开关舰队窗口", category: "常用窗口", default_hint: "Alt+Shift+F" },
];

/// 查询命令的中文显示名（未知自定义命令保留原名）。
pub fn eve_cmd_label_zh(cmd: &str) -> String {
    EVE_SHORTCUT_CATALOG
        .iter()
        .find(|d| d.cmd == cmd)
        .map(|d| d.label_zh.to_owned())
        .unwrap_or_else(|| cmd.to_owned())
}

/// 将单个 Win32 VK 虚拟键码转换为可读键名。
pub fn vk_code_to_name(vk: i64) -> String {
    match vk {
        8 => "Backspace".to_owned(),
        9 => "Tab".to_owned(),
        13 => "Enter".to_owned(),
        16 | 160 | 161 => "Shift".to_owned(),
        17 | 162 | 163 => "Ctrl".to_owned(),
        18 | 164 | 165 => "Alt".to_owned(),
        27 => "Esc".to_owned(),
        32 => "Space".to_owned(),
        33 => "PageUp".to_owned(),
        34 => "PageDown".to_owned(),
        35 => "End".to_owned(),
        36 => "Home".to_owned(),
        37 => "Left".to_owned(),
        38 => "Up".to_owned(),
        39 => "Right".to_owned(),
        40 => "Down".to_owned(),
        45 => "Insert".to_owned(),
        46 => "Delete".to_owned(),
        48..=57 => ((vk as u8) as char).to_string(),
        65..=90 => ((vk as u8) as char).to_string(),
        112..=135 => format!("F{}", vk - 111),
        186 => ";".to_owned(),
        187 => "=".to_owned(),
        188 => ",".to_owned(),
        189 => "-".to_owned(),
        190 => ".".to_owned(),
        191 => "/".to_owned(),
        192 => "`".to_owned(),
        219 => "[".to_owned(),
        220 => "\\".to_owned(),
        221 => "]".to_owned(),
        222 => "'".to_owned(),
        other => format!("VK{other}"),
    }
}

/// 将 EVE `customCmds` 的 VK 键码元组格式化为 `"Ctrl+D"` / `"0"` 等可读文本。
pub fn vk_tuple_to_label(vks: &[i64]) -> String {
    if vks.is_empty() {
        return "未绑定".to_owned();
    }
    vks.iter()
        .map(|&v| vk_code_to_name(v))
        .collect::<Vec<_>>()
        .join("+")
}

/// 将 GPUI `Keystroke.key` 小写键名映射为 Win32 VK 虚拟键码。
pub fn key_name_to_vk(key: &str) -> Option<i64> {
    let k = key.trim().to_ascii_lowercase();
    if k.len() == 1 {
        let ch = k.chars().next()?;
        if ch.is_ascii_lowercase() {
            return Some(ch.to_ascii_uppercase() as i64);
        }
        if ch.is_ascii_digit() {
            return Some(ch as i64);
        }
    }
    if let Some(rest) = k.strip_prefix('f')
        && let Ok(n) = rest.parse::<i64>()
        && (1..=24).contains(&n)
    {
        return Some(111 + n);
    }
    match k.as_str() {
        "backspace" => Some(8),
        "tab" => Some(9),
        "enter" | "return" => Some(13),
        "space" | " " => Some(32),
        "pageup" | "page_up" => Some(33),
        "pagedown" | "page_down" => Some(34),
        "end" => Some(35),
        "home" => Some(36),
        "left" => Some(37),
        "up" => Some(38),
        "right" => Some(39),
        "down" => Some(40),
        "insert" => Some(45),
        "delete" => Some(46),
        ";" => Some(186),
        "=" => Some(187),
        "," => Some(188),
        "-" => Some(189),
        "." => Some(190),
        "/" => Some(191),
        "`" => Some(192),
        "[" => Some(219),
        "\\" => Some(220),
        "]" => Some(221),
        "'" => Some(222),
        _ => None,
    }
}

/// 根据修饰键与主键构建 EVE 原生 VK 键码元组（自动过滤纯修饰键按下）。
pub fn build_vk_tuple(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<Vec<i64>> {
    let lower = key.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "control" | "ctrl" | "shift" | "alt" | "meta" | "super" | "escape" | "esc") {
        return None;
    }
    let main_vk = key_name_to_vk(&lower)?;
    let mut out = Vec::with_capacity(4);
    if ctrl {
        out.push(17);
    }
    if alt {
        out.push(18);
    }
    if shift {
        out.push(16);
    }
    out.push(main_vk);
    Some(out)
}

/// 检测 `customCmds` 中绑定到完全相同键码组合的冲突命令。
pub fn detect_shortcut_conflicts(cmds: &BTreeMap<String, Vec<i64>>) -> Vec<(String, Vec<String>)> {
    let mut by_combo: BTreeMap<Vec<i64>, Vec<String>> = BTreeMap::new();
    for (cmd, vks) in cmds {
        if !vks.is_empty() {
            by_combo.entry(vks.clone()).or_default().push(cmd.clone());
        }
    }
    by_combo
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(vks, names)| (vk_tuple_to_label(&vks), names))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_vk_tuples_and_detects_conflicts() {
        assert_eq!(vk_tuple_to_label(&[48]), "0");
        assert_eq!(vk_tuple_to_label(&[17, 68]), "Ctrl+D");
        assert_eq!(build_vk_tuple(true, false, false, "d"), Some(vec![17, 68]));
        assert_eq!(build_vk_tuple(false, false, false, "f9"), Some(vec![120]));
        assert_eq!(build_vk_tuple(true, false, false, "control"), None);
        assert_eq!(eve_cmd_label_zh("CmdTagItem_X"), "目标标记 X");

        let mut map = BTreeMap::new();
        map.insert("CmdTagItem_X".to_owned(), vec![48]);
        map.insert("CmdStopShip".to_owned(), vec![48]);
        let conflicts = detect_shortcut_conflicts(&map);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, "0");
        assert_eq!(conflicts[0].1.len(), 2);
    }
}
