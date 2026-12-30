//! 热键语法解析、作用域（全局 / 仅 EVE 内）与循环组切换逻辑。

use std::fmt;

/// 热键作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HotkeyScope {
    /// 全局生效。
    #[default]
    Global,
    /// 仅当前台窗口是 EVE 客户端时生效。
    GameOnly,
}

/// 触发键。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HotkeyTrigger {
    /// 键盘虚拟键码与显示名。
    Key {
        /// Windows `VK_*` 键码。
        vk: u16,
        /// 规范键名。
        label: String,
    },
    /// 鼠标中键/侧键（3=中键，4=后退侧键，5=前进侧键）。
    Mouse(u8),
}

/// 解析后的热键规格。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HotkeySpec {
    /// Ctrl 修饰键。
    pub ctrl: bool,
    /// Alt 修饰键。
    pub alt: bool,
    /// Shift 修饰键。
    pub shift: bool,
    /// Win 修饰键。
    pub win: bool,
    /// 触发键。
    pub trigger: HotkeyTrigger,
    /// 作用范围（不参与 Hash 时单独使用）。
    pub scope: HotkeyScope,
}

// Manual Hash ignoring nothing so HotkeySpec can be stored cleanly.
impl std::hash::Hash for HotkeyScope {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (*self as u8).hash(state);
    }
}

impl HotkeySpec {
    /// 解析字符串形式热键，如 `ctrl+shift+h`、`F4@game`、`Mouse4@game`。
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (combo, scope) = if let Some((left, right)) = trimmed.rsplit_once('@') {
            let scope = match right.trim().to_ascii_lowercase().as_str() {
                "game" | "eve" => HotkeyScope::GameOnly,
                "global" => HotkeyScope::Global,
                _ => return None,
            };
            (left.trim(), scope)
        } else {
            (trimmed, HotkeyScope::Global)
        };

        let parts: Vec<&str> = combo
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return None;
        }

        let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
        for mod_part in &parts[..parts.len() - 1] {
            match mod_part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" | "opt" => alt = true,
                "shift" => shift = true,
                "win" | "super" | "cmd" => win = true,
                _ => return None,
            }
        }
        let trigger = parse_trigger(parts[parts.len() - 1])?;
        Some(Self {
            ctrl,
            alt,
            shift,
            win,
            trigger,
            scope,
        })
    }

    /// 转换为 Win32 `RegisterHotKey` 的修饰键标志（不含 `MOD_NOREPEAT`）。
    pub fn win32_modifiers(&self) -> u32 {
        let mut flags = 0u32;
        if self.alt {
            flags |= 0x0001;
        }
        if self.ctrl {
            flags |= 0x0002;
        }
        if self.shift {
            flags |= 0x0004;
        }
        if self.win {
            flags |= 0x0008;
        }
        flags
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("ctrl".to_owned());
        }
        if self.alt {
            parts.push("alt".to_owned());
        }
        if self.shift {
            parts.push("shift".to_owned());
        }
        if self.win {
            parts.push("win".to_owned());
        }
        match &self.trigger {
            HotkeyTrigger::Key { label, .. } => parts.push(label.clone()),
            HotkeyTrigger::Mouse(btn) => parts.push(format!("Mouse{btn}")),
        }
        write!(f, "{}", parts.join("+"))?;
        if self.scope == HotkeyScope::GameOnly {
            write!(f, "@game")?;
        }
        Ok(())
    }
}

fn parse_trigger(token: &str) -> Option<HotkeyTrigger> {
    let lower = token.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("mouse")
        && let Ok(btn) = rest.parse::<u8>()
        && (3..=5).contains(&btn)
    {
        return Some(HotkeyTrigger::Mouse(btn));
    }

    if let Some(rest) = lower.strip_prefix('f')
        && let Ok(n) = rest.parse::<u16>()
        && (1..=24).contains(&n)
    {
        return Some(HotkeyTrigger::Key {
            vk: 0x6F + n, // VK_F1 = 0x70
            label: format!("F{n}"),
        });
    }

    if lower.len() == 1 {
        let ch = lower.as_bytes()[0];
        if ch.is_ascii_alphanumeric() {
            let upper = ch.to_ascii_uppercase();
            return Some(HotkeyTrigger::Key {
                vk: u16::from(upper),
                label: (upper as char).to_string(),
            });
        }
    }

    let (vk, label) = match lower.as_str() {
        "tab" => (0x09, "Tab"),
        "space" => (0x20, "Space"),
        "left" => (0x25, "Left"),
        "up" => (0x26, "Up"),
        "right" => (0x27, "Right"),
        "down" => (0x28, "Down"),
        "grave" | "tilde" | "`" => (0xC0, "`"),
        "minus" | "-" => (0xBD, "-"),
        "equal" | "=" => (0xBB, "="),
        _ => return None,
    };
    Some(HotkeyTrigger::Key {
        vk,
        label: label.to_owned(),
    })
}

/// 计算循环组的下一个可切换槽位 ID。
pub fn next_cycle_slot(
    group_slot_ids: &[String],
    active_slot_id: Option<&str>,
    online_slot_ids: &[String],
    skipped_slot_ids: &[String],
    forward: bool,
) -> Option<String> {
    let base: &[String] = if group_slot_ids.is_empty() {
        online_slot_ids
    } else {
        group_slot_ids
    };
    let candidates: Vec<&String> = base
        .iter()
        .filter(|id| online_slot_ids.contains(id) && !skipped_slot_ids.contains(id))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let Some(active) = active_slot_id else {
        return Some(candidates[0].clone());
    };
    let Some(pos) = candidates.iter().position(|id| id.as_str() == active) else {
        return Some(candidates[0].clone());
    };
    let len = candidates.len();
    let next_pos = if forward {
        (pos + 1) % len
    } else {
        (pos + len - 1) % len
    };
    Some(candidates[next_pos].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keyboard_and_mouse_hotkeys() {
        let kb = HotkeySpec::parse("ctrl+shift+H").expect("kb");
        assert!(kb.ctrl && kb.shift && !kb.alt && !kb.win);
        assert_eq!(kb.scope, HotkeyScope::Global);
        assert_eq!(kb.to_string(), "ctrl+shift+H");

        let ms = HotkeySpec::parse("Mouse4@game").expect("mouse");
        assert_eq!(ms.trigger, HotkeyTrigger::Mouse(4));
        assert_eq!(ms.scope, HotkeyScope::GameOnly);
        assert_eq!(ms.to_string(), "Mouse4@game");

        assert!(HotkeySpec::parse("Mouse9").is_none());
        assert!(HotkeySpec::parse("bogus+key").is_none());
    }

    #[test]
    fn cycles_forward_backward_and_respects_skip() {
        let group = vec!["s1".to_owned(), "s2".to_owned(), "s3".to_owned()];
        let online = vec!["s1".to_owned(), "s2".to_owned(), "s3".to_owned()];
        let skipped = vec!["s2".to_owned()];

        assert_eq!(
            next_cycle_slot(&group, Some("s1"), &online, &skipped, true).as_deref(),
            Some("s3")
        );
        assert_eq!(
            next_cycle_slot(&group, Some("s1"), &online, &skipped, false).as_deref(),
            Some("s3")
        );
        assert_eq!(
            next_cycle_slot(&group, Some("s3"), &online, &skipped, true).as_deref(),
            Some("s1")
        );
    }
}
