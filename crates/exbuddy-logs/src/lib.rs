//! EXBuddy 统一日志采集、跨号频道去重聚合与内置轻量 SDE 词库（M4）。

pub mod chatlogs;
pub mod collector;
pub mod decoder;
pub mod dps_tracker;
pub mod gamelogs;
pub mod sde;

pub use chatlogs::{
    ChatMessage, DiscoveredChatChannel, ScannedChatChannel, is_system_channel_id,
    scan_chatlog_channels,
};
pub use collector::{LogCollectorHandle, LogStreamEvent};
pub use dps_tracker::{CombatDpsTracker, DpsPoint, DpsSnapshot, HISTORY_SECS};
pub use gamelogs::{CombatAlertSignal, CombatEvent, CombatEventKind, RepairLayer};
pub use sde::{TermCategory, TermEntry, TermMatch, annotate_terms, built_in_glossary};
