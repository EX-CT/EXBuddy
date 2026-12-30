//! 后台统一日志采集器：定时轮询 `Gamelogs` 与 `Chatlogs`，落盘 JSONL 并实时广播事件。

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use chrono::Local;

use crate::chatlogs::{
    ChatFileHeader, ChatMessage, DiscoveredChatChannel, parse_chat_header, parse_chat_line,
    sanitize_channel_filename,
};
use crate::decoder::{decode_log_bytes, detect_utf16_le, read_new_lines};
use crate::gamelogs::{
    CombatAlertSignal, CombatEvent, alert_for_event, parse_gamelog_line, parse_listener_header,
};
use crate::sde::load_custom_glossary;

/// 采集器输出事件流。
#[derive(Debug, Clone)]
pub enum LogStreamEvent {
    /// 新增一条战斗/星系事件。
    Combat(CombatEvent),
    /// 命中告警阈值，应触发缩略图闪烁。
    CombatAlert(CombatAlertSignal),
    /// 新增一条已去重、带 SDE 注释的聊天消息。
    Chat(ChatMessage),
    /// 新发现一个非私聊频道。
    ChannelDiscovered(DiscoveredChatChannel),
}

struct FileCursor {
    offset: u64,
    utf16_le: bool,
    listener: Option<String>,
    chat_header: Option<ChatFileHeader>,
}

/// 统一日志采集器句柄。
pub struct LogCollectorHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl LogCollectorHandle {
    /// 启动后台日志采集线程。
    pub fn start(
        gamelogs_dir: PathBuf,
        chatlogs_dir: PathBuf,
        unified_dir: PathBuf,
        custom_glossary_path: PathBuf,
    ) -> Result<(Self, Receiver<LogStreamEvent>), String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel();

        let join = thread::Builder::new()
            .name("exbuddy-logs".to_owned())
            .spawn(move || {
                run_collector(
                    gamelogs_dir,
                    chatlogs_dir,
                    unified_dir,
                    custom_glossary_path,
                    stop_flag,
                    tx,
                )
            })
            .map_err(|e| format!("启动日志采集线程失败: {e}"))?;

        Ok((
            Self {
                stop,
                join: Some(join),
            },
            rx,
        ))
    }
}

impl Drop for LogCollectorHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn append_jsonl(path: &Path, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

fn recent_txt_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(12 * 3600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if !p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
        {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.modified().is_ok_and(|t| t >= cutoff)
        {
            files.push(p);
        }
    }
    files
}

fn read_header_lines(path: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let slice = &bytes[..bytes.len().min(4096)];
    decode_log_bytes(slice)
        .lines()
        .take(20)
        .map(|l| l.trim_end_matches('\r').to_owned())
        .collect()
}

fn run_collector(
    gamelogs_dir: PathBuf,
    chatlogs_dir: PathBuf,
    unified_dir: PathBuf,
    custom_glossary_path: PathBuf,
    stop: Arc<AtomicBool>,
    tx: Sender<LogStreamEvent>,
) {
    let custom_glossary = load_custom_glossary(&custom_glossary_path);
    let mut game_cursors: HashMap<PathBuf, FileCursor> = HashMap::new();
    let mut chat_cursors: HashMap<PathBuf, FileCursor> = HashMap::new();
    let mut seen_chat_keys: HashSet<String> = HashSet::new();
    let mut chat_key_order: VecDeque<String> = VecDeque::new();
    let mut seen_channels: HashSet<String> = HashSet::new();

    // 初次扫描：把现有文件偏移设到末尾，避免启动瞬间回放几小时前的旧战斗/聊天引发假警报。
    for p in recent_txt_files(&gamelogs_dir) {
        let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let head = read_header_lines(&p);
        game_cursors.insert(
            p.clone(),
            FileCursor {
                offset: len,
                utf16_le: detect_utf16_le(&p),
                listener: parse_listener_header(&head),
                chat_header: None,
            },
        );
    }
    for p in recent_txt_files(&chatlogs_dir) {
        let len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let head = read_header_lines(&p);
        let chat_header = parse_chat_header(&head);
        if let Some(h) = &chat_header
            && !h.is_private()
            && seen_channels.insert(h.channel_id.to_ascii_lowercase())
        {
            let _ = tx.send(LogStreamEvent::ChannelDiscovered(DiscoveredChatChannel {
                channel_id: h.channel_id.clone(),
                channel_name: h.channel_name.clone(),
            }));
        }
        chat_cursors.insert(
            p.clone(),
            FileCursor {
                offset: len,
                utf16_le: detect_utf16_le(&p),
                listener: None,
                chat_header,
            },
        );
    }

    let combat_latest = unified_dir.join("combat").join("latest.jsonl");
    let chat_latest = unified_dir.join("chat").join("latest.jsonl");
    let chat_by_ch = unified_dir.join("chat").join("by-channel");

    while !stop.load(Ordering::Relaxed) {
        let today = Local::now().format("%Y-%m-%d").to_string();
        let combat_session = unified_dir
            .join("combat")
            .join("sessions")
            .join(format!("{today}.jsonl"));

        // 1. 增量读取 Gamelogs
        for p in recent_txt_files(&gamelogs_dir) {
            let cursor = game_cursors.entry(p.clone()).or_insert_with(|| {
                let head = read_header_lines(&p);
                FileCursor {
                    offset: 0,
                    utf16_le: detect_utf16_le(&p),
                    listener: parse_listener_header(&head),
                    chat_header: None,
                }
            });
            if cursor.listener.is_none() {
                let head = read_header_lines(&p);
                cursor.listener = parse_listener_header(&head);
            }
            let (lines, new_off) = read_new_lines(&p, cursor.offset, cursor.utf16_le);
            cursor.offset = new_off;
            let character = cursor.listener.as_deref().unwrap_or("Unknown");
            for line in lines {
                if let Some(ev) = parse_gamelog_line(&line, character) {
                    if let Ok(json) = serde_json::to_string(&ev) {
                        append_jsonl(&combat_latest, &json);
                        append_jsonl(&combat_session, &json);
                    }
                    if let Some(sig) = alert_for_event(&ev, 1, true) {
                        let _ = tx.send(LogStreamEvent::CombatAlert(sig));
                    }
                    let _ = tx.send(LogStreamEvent::Combat(ev));
                }
            }
        }

        // 2. 增量读取 Chatlogs（严格跳过私聊 + 跨号去重）
        for p in recent_txt_files(&chatlogs_dir) {
            let cursor = chat_cursors.entry(p.clone()).or_insert_with(|| {
                let head = read_header_lines(&p);
                let chat_header = parse_chat_header(&head);
                if let Some(h) = &chat_header
                    && !h.is_private()
                    && seen_channels.insert(h.channel_id.to_ascii_lowercase())
                {
                    let _ = tx.send(LogStreamEvent::ChannelDiscovered(DiscoveredChatChannel {
                        channel_id: h.channel_id.clone(),
                        channel_name: h.channel_name.clone(),
                    }));
                }
                FileCursor {
                    offset: 0,
                    utf16_le: detect_utf16_le(&p),
                    listener: None,
                    chat_header,
                }
            });
            if cursor.chat_header.is_none() {
                let head = read_header_lines(&p);
                cursor.chat_header = parse_chat_header(&head);
            }
            let (lines, new_off) = read_new_lines(&p, cursor.offset, cursor.utf16_le);
            cursor.offset = new_off;
            let Some(header) = cursor.chat_header.as_ref() else {
                continue;
            };
            if header.is_private() {
                continue;
            }
            for line in lines {
                if let Some(msg) = parse_chat_line(&line, header, &custom_glossary) {
                    let key = msg.dedup_key();
                    if !seen_chat_keys.insert(key.clone()) {
                        continue;
                    }
                    chat_key_order.push_back(key);
                    if chat_key_order.len() > 2048
                        && let Some(old) = chat_key_order.pop_front()
                    {
                        seen_chat_keys.remove(&old);
                    }
                    if let Ok(json) = serde_json::to_string(&msg) {
                        append_jsonl(&chat_latest, &json);
                        let fname = sanitize_channel_filename(&msg.channel_id, &msg.channel_name);
                        append_jsonl(&chat_by_ch.join(format!("{fname}.jsonl")), &json);
                    }
                    let _ = tx.send(LogStreamEvent::Chat(msg));
                }
            }
        }

        thread::sleep(Duration::from_millis(350));
    }
}
