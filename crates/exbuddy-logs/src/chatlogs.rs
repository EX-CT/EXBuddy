//! 聊天日志（`Chatlogs`）解析、私聊拦截、跨号去重与 SDE 术语标注。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::decoder::decode_log_bytes;
use crate::sde::{TermEntry, TermMatch, annotate_terms};

/// 发现的一个非私聊 EVE 聊天频道。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredChatChannel {
    /// 频道 ID（如 `local` / `corp` / `player_123`）。
    pub channel_id: String,
    /// 频道显示名。
    pub channel_name: String,
}

/// 从 `Chatlogs` 历史文件头扫描汇总出的非私聊频道及其已加入角色清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedChatChannel {
    /// 频道 ID（如 `player_8b2158c0...` / `corp` / `local`）。
    pub channel_id: String,
    /// 最新识别到的频道显示名（例如 `EXCT-ROS` / `精密燃烧`）。
    pub channel_name: String,
    /// 是否为用户自定义频道（系统内置的本地/军团/舰队/联盟/入侵等为 `false`）。
    pub is_custom: bool,
    /// 日志里出现过该频道的角色名列表（去重、按字母序排序）。
    pub joined_characters: Vec<String>,
    /// 最近一次看到该频道的本地时间（`MM-DD HH:MM`）。
    pub last_seen: String,
}

/// 判断一个 `channel_id` 是否属于游戏自带的系统频道（默认所有角色自动加入或按舰队存在）。
pub fn is_system_channel_id(channel_id: &str) -> bool {
    let lower = channel_id.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "local" | "corp" | "alliance" | "incursion" | "constellation" | "region" | "rookie" | "help"
    ) || lower.starts_with("fleet_")
        || lower == "fleet"
}

/// 快速扫描 `Chatlogs` 目录下最近的 `.txt` 文件头（每文件仅读前 4KB），汇总全部非私聊频道与已加入角色。
pub fn scan_chatlog_channels(chatlogs_dir: &Path, max_files: usize) -> Vec<ScannedChatChannel> {
    let Ok(entries) = fs::read_dir(chatlogs_dir) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file()
                || !p
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
            {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, p))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    files.truncate(max_files);

    struct Accum {
        channel_id: String,
        channel_name: String,
        is_custom: bool,
        joined: Vec<String>,
        newest: SystemTime,
        last_seen: String,
    }

    let mut map: HashMap<String, Accum> = HashMap::new();
    let mut buf = Vec::with_capacity(4096);

    for (modified, path) in files {
        let Ok(file) = File::open(&path) else {
            continue;
        };
        buf.clear();
        if file.take(4096).read_to_end(&mut buf).is_err() || buf.is_empty() {
            continue;
        }
        let text = decode_log_bytes(&buf);
        let lines: Vec<String> = text.lines().take(18).map(str::to_owned).collect();
        let Some(header) = parse_chat_header(&lines) else {
            continue;
        };
        if header.is_private() {
            continue;
        }
        let key = header.channel_id.to_ascii_lowercase();
        let dt: DateTime<Local> = modified.into();
        let seen_str = dt.format("%m-%d %H:%M").to_string();

        let entry = map.entry(key).or_insert_with(|| Accum {
            channel_id: header.channel_id.clone(),
            channel_name: header.channel_name.clone(),
            is_custom: !is_system_channel_id(&header.channel_id),
            joined: Vec::new(),
            newest: modified,
            last_seen: seen_str.clone(),
        });
        if modified >= entry.newest {
            entry.newest = modified;
            entry.last_seen = seen_str;
            if !header.channel_name.trim().is_empty() {
                entry.channel_name = header.channel_name;
            }
        }
        let who = header.listener.trim();
        if !who.is_empty() && !entry.joined.iter().any(|c| c.eq_ignore_ascii_case(who)) {
            entry.joined.push(who.to_owned());
        }
    }

    let mut out: Vec<ScannedChatChannel> = map
        .into_values()
        .map(|mut a| {
            a.joined.sort_by_key(|s| s.to_ascii_lowercase());
            ScannedChatChannel {
                channel_id: a.channel_id,
                channel_name: a.channel_name,
                is_custom: a.is_custom,
                joined_characters: a.joined,
                last_seen: a.last_seen,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_custom
            .cmp(&a.is_custom)
            .then_with(|| b.last_seen.cmp(&a.last_seen))
            .then_with(|| {
                a.channel_name
                    .to_ascii_lowercase()
                    .cmp(&b.channel_name.to_ascii_lowercase())
            })
    });
    out
}

/// 标准化聊天消息（写入 `unified/chat/` JSONL，并供跨号共享与外接 Agent 消费）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// 日志 UTC 时间戳。
    pub timestamp_utc: String,
    /// 频道 ID。
    pub channel_id: String,
    /// 频道显示名。
    pub channel_name: String,
    /// 首先收到该消息的角色名。
    pub listener: String,
    /// 发言玩家。
    pub speaker: String,
    /// 清洗后的正文。
    pub text: String,
    /// 命中的 SDE 术语与行话注释。
    pub sde_terms: Vec<TermMatch>,
}

impl ChatMessage {
    /// 用于跨多开角色去重的键。
    pub fn dedup_key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.timestamp_utc,
            self.channel_id.to_ascii_lowercase(),
            self.speaker,
            self.text
        )
    }
}

/// 频道文件头信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatFileHeader {
    /// 频道 ID。
    pub channel_id: String,
    /// 频道名称。
    pub channel_name: String,
    /// 收听者（角色名）。
    pub listener: String,
}

impl ChatFileHeader {
    /// 是否为私聊频道（严格排除，保护玩家隐私）。
    pub fn is_private(&self) -> bool {
        self.channel_id.to_ascii_lowercase().starts_with("private_")
    }
}

/// 从 `Chatlogs` 文件头解析频道 ID、名称与收听者。
pub fn parse_chat_header(lines: &[String]) -> Option<ChatFileHeader> {
    let mut channel_id = None;
    let mut channel_name = None;
    let mut listener = None;

    for line in lines.iter().take(16) {
        let trimmed = line.trim();
        for (keys, slot) in [
            (&["Channel ID:", "频道 ID:", "频道ID:"][..], &mut channel_id),
            (&["Channel Name:", "频道名称:", "频道名:"][..], &mut channel_name),
            (&["Listener:", "收听者:", "收听者："][..], &mut listener),
        ] {
            for k in keys {
                if let Some(val) = trimmed.strip_prefix(k) {
                    let v = val.trim();
                    if !v.is_empty() {
                        *slot = Some(v.to_owned());
                    }
                }
            }
        }
    }

    let id = channel_id?;
    let name = channel_name.unwrap_or_else(|| id.clone());
    let who = listener.unwrap_or_default();
    Some(ChatFileHeader {
        channel_id: id,
        channel_name: name,
        listener: who,
    })
}

/// 解析单行 `Chatlogs` 正文（格式：`[ 2026.12.28 03:00:01 ] Speaker > message`）。
pub fn parse_chat_line(
    line: &str,
    header: &ChatFileHeader,
    custom_glossary: &[TermEntry],
) -> Option<ChatMessage> {
    if header.is_private() {
        return None;
    }
    let rest = line.trim().strip_prefix('[')?;
    let (ts, after_ts) = rest.split_once(']')?;
    let timestamp_utc = ts.trim().to_owned();
    let (speaker, text) = after_ts.split_once('>')?;
    let speaker = speaker.trim().to_owned();
    let text = text.trim().to_owned();
    if speaker.is_empty() || text.is_empty() {
        return None;
    }
    let sde_terms = annotate_terms(&text, custom_glossary);
    Some(ChatMessage {
        timestamp_utc,
        channel_id: header.channel_id.clone(),
        channel_name: header.channel_name.clone(),
        listener: header.listener.clone(),
        speaker,
        text,
        sde_terms,
    })
}

/// 将频道名清洗为安全文件名。
pub fn sanitize_channel_filename(channel_id: &str, channel_name: &str) -> String {
    let base = if channel_id.trim().is_empty() {
        channel_name
    } else {
        channel_id
    };
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if clean.trim_matches('_').is_empty() {
        "channel".to_owned()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_private_channels_and_annotates_terms() {
        let priv_header = ChatFileHeader {
            channel_id: "private_12345".to_owned(),
            channel_name: "DM".to_owned(),
            listener: "PilotA".to_owned(),
        };
        assert!(priv_header.is_private());
        assert!(parse_chat_line("[ 2026.12.28 03:00:01 ] Bob > secret", &priv_header, &[]).is_none());

        let pub_header = ChatFileHeader {
            channel_id: "corp".to_owned(),
            channel_name: "Corp".to_owned(),
            listener: "PilotA".to_owned(),
        };
        let msg = parse_chat_line("[ 2026.12.28 03:00:01 ] Bob > 吉他有蹲门和诱导", &pub_header, &[])
            .expect("public msg");
        assert_eq!(msg.speaker, "Bob");
        assert!(msg.sde_terms.iter().any(|t| t.en == "Jita"));
        assert!(msg.sde_terms.iter().any(|t| t.en == "cyno"));
    }

    #[test]
    fn scans_chatlog_headers_groups_characters_and_skips_private() {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "exbuddy-scan-ch-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();

        let mk_utf8 = |id: &str, name: &str, listener: &str| {
            format!(
                "---------------------------------------------------------------\n\
                 Channel ID:      {id}\n\
                 Channel Name:    {name}\n\
                 Listener:        {listener}\n\
                 ---------------------------------------------------------------\n"
            )
        };

        fs::write(
            dir.join("a.txt"),
            mk_utf8("player_abc123", "EXCT-ROS", "Vardal"),
        )
        .unwrap();
        let utf16_txt = mk_utf8("player_abc123", "EXCT-ROS", "Valorala");
        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for u in utf16_txt.encode_utf16() {
            utf16_bytes.extend_from_slice(&u.to_le_bytes());
        }
        fs::write(dir.join("b.txt"), utf16_bytes).unwrap();
        fs::write(dir.join("c.txt"), mk_utf8("local", "本地", "Vardal")).unwrap();
        fs::write(
            dir.join("d.txt"),
            mk_utf8("private_999", "Secret", "Vardal"),
        )
        .unwrap();

        let scanned = scan_chatlog_channels(&dir, 50);
        assert_eq!(scanned.len(), 2);
        assert!(scanned[0].is_custom);
        assert_eq!(scanned[0].channel_name, "EXCT-ROS");
        assert_eq!(scanned[0].joined_characters, vec!["Valorala", "Vardal"]);
        assert!(!scanned[1].is_custom);
        assert_eq!(scanned[1].channel_id, "local");

        let _ = fs::remove_dir_all(&dir);
    }
}
