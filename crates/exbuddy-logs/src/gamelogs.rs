//! 游戏日志（`Gamelogs`）解析：承伤/输出/未命中/远程维修（盾甲构）/吸电毁电/电子战/星系切换 + 目标与武器提取。

use serde::{Deserialize, Serialize};

/// 远程维修作用的舰船层。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairLayer {
    /// 护盾。
    Shield,
    /// 装甲。
    Armor,
    /// 结构。
    Hull,
}

/// 战斗事件类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CombatEventKind {
    /// 受到伤害。
    IncomingDamage,
    /// 造成伤害。
    OutgoingDamage,
    /// 敌方攻击未命中。
    IncomingMiss,
    /// 我方攻击未命中。
    OutgoingMiss,
    /// 受到远程维修。
    RemoteRepIn,
    /// 输出远程维修。
    RemoteRepOut,
    /// 收到远程电容传输。
    CapTransferIn,
    /// 输出远程电容传输。
    CapTransferOut,
    /// 被吸电或毁电（损失电容）。
    CapDrainIn,
    /// 吸电或毁电他人（造成电容压力/获得电容）。
    CapDrainOut,
    /// 其他电子战（反跳、网子、无数值压制等）。
    Ewar,
    /// 星系切换（跳跃/离站）。
    SystemJump,
}

/// 标准化战斗/游戏事件（写入 `unified/combat/` JSONL）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CombatEvent {
    /// 日志 UTC 时间戳（`yyyy.MM.dd HH:mm:ss`）。
    pub timestamp_utc: String,
    /// 对应角色名（来自文件头 Listener）。
    pub character: String,
    /// 事件类别。
    pub kind: CombatEventKind,
    /// 数值（伤害、维修量或电容 GJ）。
    pub amount: Option<i64>,
    /// 若为星系切换事件，记录新星系名。
    pub system_name: Option<String>,
    /// 远程维修层（仅远程维修事件填充）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_layer: Option<RepairLayer>,
    /// 目标或来源名称（尽量提取）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 武器或弹药名（优先取 `<localized hint="...">` 英文原名）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    /// 去除 HTML 标签后的纯净文本。
    pub raw_text: String,
}

/// 触发缩略图闪烁的轻量受击信号。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombatAlertSignal {
    /// 受击角色名。
    pub character: String,
    /// 伤害数值（未命中为 `0`）。
    pub damage: i64,
    /// 是否未命中。
    pub is_miss: bool,
}

/// 去除 EVE 游戏日志中的 `<color=...>` 等 HTML/XML 标记。
pub fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 从 `Gamelogs` 文件头中提取角色名（兼容中/英/日/俄/法/德/西/韩常见标签）。
pub fn parse_listener_header(lines: &[String]) -> Option<String> {
    for line in lines.iter().take(12) {
        for label in [
            "Listener:",
            "收听者:",
            "收听者：",
            "Слушатель:",
            "リスナー:",
            "Écouteur:",
            "Zuhörer:",
            "Oyente:",
            "청취자:",
        ] {
            if let Some(rest) = line.trim().strip_prefix(label) {
                let name = rest.trim();
                if !name.is_empty() {
                    return Some(name.to_owned());
                }
            }
        }
    }
    None
}

fn parse_leading_number(text: &str) -> Option<i64> {
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if ch == ','
            || ch == '\u{00A0}'
            || ch == '\u{202F}'
            || (digits.is_empty() && ch.is_whitespace())
        {
            continue;
        } else {
            break;
        }
    }
    if digits.is_empty() {
        None
    } else {
        digits.parse::<i64>().ok()
    }
}

fn extract_localized_hint(markup: &str) -> Option<String> {
    const OPEN: &str = "<localized hint=\"";
    let start = markup.to_ascii_lowercase().find(OPEN)? + OPEN.len();
    let end = start + markup[start..].find('"')?;
    let name = markup[start..end].trim_end_matches('*').trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// 提取最后一个 `</b>` 之后的武器/弹药名（优先取 `<localized hint="...">`）。
fn extract_weapon_name(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let start = lower.rfind("</b>")? + "</b>".len();
    let tail = &body[start..];
    if let Some(hint) = extract_localized_hint(tail) {
        return Some(hint);
    }
    let text = strip_tags(tail);
    let trimmed = text.trim_start_matches(['-', ' ']);
    let segments: Vec<&str> = trimmed
        .split(" - ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let first = *segments.first()?;
    if segments.len() == 1 && !first.ends_with('*') {
        return None;
    }
    let name = first.trim_end_matches('*').trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// 提取伤害/维修行里位于第二个 `<b>...</b>` 中的目标或来源名称。
fn extract_target_name(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let first_end = lower.find("</b>")? + "</b>".len();
    let rest = &body[first_end..];
    let rest_lower = rest.to_ascii_lowercase();
    let b_start = rest_lower.find("<b>")? + "<b>".len();
    let b_end = b_start + rest_lower[b_start..].find("</b>")?;
    let inner = &rest[b_start..b_end];
    let clean = strip_tags(inner).trim_end_matches('*').trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}

fn detect_repair_layer(clean_lower: &str, clean: &str) -> Option<RepairLayer> {
    if clean_lower.contains("shield") || clean.contains("护盾") {
        Some(RepairLayer::Shield)
    } else if clean_lower.contains("armor") || clean.contains("装甲") {
        Some(RepairLayer::Armor)
    } else if clean_lower.contains("hull") || clean.contains("结构") {
        Some(RepairLayer::Hull)
    } else {
        None
    }
}

/// 判断维修或电容事件是否作用于本角色（Incoming）。
fn is_incoming_phrase(clean_lower: &str, clean: &str) -> bool {
    clean_lower.contains(" by ")
        || clean_lower.contains(" from ")
        || clean_lower.contains(" to you")
        || clean.contains("来自")
        || clean.contains("对你")
        || clean.contains("由 ")
        || clean.contains("给你")
        || clean.contains("为你的")
}

/// 解析单行 `Gamelogs` 文本为标准化 `CombatEvent`。
pub fn parse_gamelog_line(line: &str, character: &str) -> Option<CombatEvent> {
    let rest = line.trim().strip_prefix('[')?;
    let (ts, after_ts) = rest.split_once(']')?;
    let timestamp_utc = ts.trim().to_owned();
    let after_ts = after_ts.trim().strip_prefix('(')?;
    let (cat, body) = after_ts.split_once(')')?;
    let category = cat.trim().to_ascii_lowercase();
    let clean = strip_tags(body);
    let body_lower = body.to_ascii_lowercase();
    let clean_lower = clean.to_ascii_lowercase();

    if category == "none"
        && (clean.contains("Jumping from")
            || clean.contains("跃迁至")
            || clean.contains("正从")
            || clean.contains("正在跃迁"))
    {
        let sys = clean
            .split(" to ")
            .nth(1)
            .or_else(|| clean.split("跳转到").nth(1))
            .map(|s| {
                s.trim_matches(|c: char| c == '.' || c == '。' || c.is_whitespace())
                    .to_owned()
            })
            .filter(|s| !s.is_empty());
        return Some(CombatEvent {
            timestamp_utc,
            character: character.to_owned(),
            kind: CombatEventKind::SystemJump,
            amount: None,
            system_name: sys,
            repair_layer: None,
            target: None,
            weapon: None,
            raw_text: clean,
        });
    }

    if category != "combat" {
        return None;
    }

    // EVE 标准伤害颜色标签：ffcc0000 承伤，ff00ffff 输出（8 种语言一致，与总览配置无关）
    let amount = parse_leading_number(&clean);
    let mut repair_layer = None;
    let mut target = None;
    let mut weapon = None;

    let kind = if body_lower.contains("ffcc0000") {
        target = extract_target_name(body);
        weapon = extract_weapon_name(body);
        CombatEventKind::IncomingDamage
    } else if body_lower.contains("ff00ffff") {
        target = extract_target_name(body);
        weapon = extract_weapon_name(body);
        CombatEventKind::OutgoingDamage
    } else if body_lower.contains("ffccff66")
        || clean_lower.contains("remote armor")
        || clean_lower.contains("remote shield")
        || clean_lower.contains("remote hull")
        || clean.contains("远程装甲维修")
        || clean.contains("远程护盾回充")
        || clean.contains("远程结构维修")
        || clean.contains("护盾回充")
        || clean.contains("装甲维修")
        || clean.contains("结构维修")
    {
        repair_layer = detect_repair_layer(&clean_lower, &clean);
        target = extract_target_name(body);
        if is_incoming_phrase(&clean_lower, &clean) {
            CombatEventKind::RemoteRepIn
        } else {
            CombatEventKind::RemoteRepOut
        }
    } else if (clean_lower.contains("energy")
        && (clean_lower.contains("transfer") || clean_lower.contains("transmit")))
        || clean.contains("远程电容")
        || clean.contains("能量传输")
        || clean.contains("传输了")
    {
        target = extract_target_name(body);
        if is_incoming_phrase(&clean_lower, &clean) {
            CombatEventKind::CapTransferIn
        } else {
            CombatEventKind::CapTransferOut
        }
    } else if amount.is_some()
        && (clean_lower.contains("energy neutralized")
            || clean_lower.contains("energy drained")
            || clean.contains("能量中和")
            || clean.contains("吸取了")
            || clean.contains("汲取"))
    {
        target = extract_target_name(body);
        if is_incoming_phrase(&clean_lower, &clean) {
            CombatEventKind::CapDrainIn
        } else {
            CombatEventKind::CapDrainOut
        }
    } else if clean_lower.contains("warp scramble")
        || clean_lower.contains("warp disrupt")
        || clean_lower.contains("energy neutralized")
        || clean_lower.contains("stasis web")
        || clean.contains("跃迁扰断")
        || clean.contains("跃迁干扰")
        || clean.contains("停滞缠绕")
        || clean.contains("能量中和")
    {
        CombatEventKind::Ewar
    } else if clean_lower.contains("misses you completely")
        || clean_lower.contains("completely misses you")
        || clean.contains("完全没有击中你")
        || clean.contains("未击中你")
    {
        CombatEventKind::IncomingMiss
    } else if clean_lower.contains("misses ")
        || clean.contains("完全没有击中")
        || clean.contains("未击中")
    {
        CombatEventKind::OutgoingMiss
    } else {
        let _dmg = amount?;
        target = extract_target_name(body);
        weapon = extract_weapon_name(body);
        if clean.contains("对你") || clean_lower.contains(" from ") {
            CombatEventKind::IncomingDamage
        } else {
            CombatEventKind::OutgoingDamage
        }
    };

    Some(CombatEvent {
        timestamp_utc,
        character: character.to_owned(),
        kind,
        amount,
        system_name: None,
        repair_layer,
        target,
        weapon,
        raw_text: clean,
    })
}

/// 根据告警阈值判定是否触发缩略图闪烁。
pub fn alert_for_event(
    event: &CombatEvent,
    min_damage: i64,
    include_misses: bool,
) -> Option<CombatAlertSignal> {
    match event.kind {
        CombatEventKind::IncomingDamage => {
            let dmg = event.amount.unwrap_or(0);
            (dmg >= min_damage).then(|| CombatAlertSignal {
                character: event.character.clone(),
                damage: dmg,
                is_miss: false,
            })
        }
        CombatEventKind::IncomingMiss if include_misses => Some(CombatAlertSignal {
            character: event.character.clone(),
            damage: 0,
            is_miss: true,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_incoming_outgoing_and_miss() {
        let inc = "[ 2026.12.28 03:00:01 ] (combat) <color=0xffcc0000><b>1,250</b></color> from <b>Guristas Pirate</b> - Penetrates";
        let ev = parse_gamelog_line(inc, "PilotA").expect("incoming");
        assert_eq!(ev.kind, CombatEventKind::IncomingDamage);
        assert_eq!(ev.amount, Some(1250));
        assert_eq!(ev.target.as_deref(), Some("Guristas Pirate"));
        assert!(ev.weapon.is_none());
        assert!(alert_for_event(&ev, 100, true).is_some());
        assert!(alert_for_event(&ev, 2000, true).is_none());

        let out = "[ 2026.12.28 03:00:02 ] (combat) <color=0xff00ffff><b>480</b></color> 对 <b>古斯塔斯海盗</b> - <localized hint=\"Scourge Fury Heavy Missile\">天谴狂怒重型导弹*</localized> - 击中";
        let ev2 = parse_gamelog_line(out, "PilotA").expect("outgoing");
        assert_eq!(ev2.kind, CombatEventKind::OutgoingDamage);
        assert_eq!(ev2.amount, Some(480));
        assert_eq!(ev2.target.as_deref(), Some("古斯塔斯海盗"));
        assert_eq!(ev2.weapon.as_deref(), Some("Scourge Fury Heavy Missile"));
        assert!(alert_for_event(&ev2, 1, true).is_none());

        let miss = "[ 2026.12.28 03:00:03 ] (combat) Guristas Pirate misses you completely";
        let ev3 = parse_gamelog_line(miss, "PilotA").expect("miss");
        assert_eq!(ev3.kind, CombatEventKind::IncomingMiss);
        assert!(alert_for_event(&ev3, 1, true).is_some());
        assert!(alert_for_event(&ev3, 1, false).is_none());
    }

    #[test]
    fn parses_repairs_and_cap_events() {
        let rep = "[ 2026.12.28 03:01:00 ] (combat) <color=0xffccff66><b>250</b></color> remote armor repaired by <b>LogiPilot</b>";
        let ev = parse_gamelog_line(rep, "PilotA").expect("rep in");
        assert_eq!(ev.kind, CombatEventKind::RemoteRepIn);
        assert_eq!(ev.repair_layer, Some(RepairLayer::Armor));
        assert_eq!(ev.amount, Some(250));

        let cap = "[ 2026.12.28 03:01:02 ] (combat) <color=0xffe57f7f><b>120</b></color> GJ energy neutralized from <b>HostileShip</b>";
        let ev2 = parse_gamelog_line(cap, "PilotA").expect("cap in");
        assert_eq!(ev2.kind, CombatEventKind::CapDrainIn);
        assert_eq!(ev2.amount, Some(120));
    }
}
