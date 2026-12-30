//! 中转枢纽共享数据结构与双向指令 Schema。

use exbuddy_core::{
    ChannelEntry, EveAccountProfile, MonitorInfo, Preset, SlotAssignment, ThumbnailDpsMode,
};
use serde::{Deserialize, Serialize};

/// 推送到通用透明浮窗的一条消息卡片。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayFeedItem {
    /// 消息唯一 ID。
    pub id: String,
    /// 显示时间（如 `"03:20:15"`）。
    pub timestamp: String,
    /// 频道或分组标签（如 `"翻译"` / `"预警"` / `"Corp"`）。
    pub channel: String,
    /// 推送来源 Agent 名称。
    pub source_agent: String,
    /// 发言人或标题。
    pub speaker: String,
    /// 原文或主内容。
    pub original_text: String,
    /// 可选译文（若存在，浮窗优先高亮显示译文）。
    pub translated_text: Option<String>,
    /// 级别（`"info"` / `"warn"` / `"error"` / `"ok"`）。
    pub level: String,
    /// 可选外部链接（例如 zKillboard）。
    pub link_url: Option<String>,
}

/// 玩家在回复中转输入条发起的待翻译请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequestPayload {
    /// 请求唯一 ID。
    pub request_id: String,
    /// 目标频道标识。
    pub channel: String,
    /// 玩家输入的母语文本。
    pub source_text: String,
    /// 可选目标语言提示。
    pub target_lang_hint: Option<String>,
    /// 命中的 SDE 术语对照（JSON 字符串数组）。
    pub sde_terms: Vec<String>,
}

/// 外部翻译 Agent 回传的待发送译文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyStagedPayload {
    /// 对应请求 ID。
    pub request_id: Option<String>,
    /// 译文正文。
    pub translated_text: String,
    /// 可选回译核对文本。
    pub back_check_text: Option<String>,
    /// 频道标签。
    pub channel: String,
    /// 是否自动写入系统剪贴板。
    pub auto_copy: bool,
    /// 是否在写入剪贴板后切回最近活动 EVE 窗口（玩家手动 Ctrl+V 发送）。
    pub return_to_game: bool,
}

/// 暴露给 MCP / WebSocket 的单客户端资源负载。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerfMetricView {
    /// 进程 PID。
    pub pid: u32,
    /// CPU 占用百分比。
    pub cpu_percent: f32,
    /// 常驻内存 MB。
    pub memory_mb: f32,
    /// GPU 占用百分比（可选）。
    pub gpu_percent: Option<f32>,
}

/// 外部 Agent 可按需增量更新的 EXBuddy 应用设置补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettingsPatch {
    /// 切换当前激活的槽位预设 ID。
    pub active_preset_id: Option<String>,
    /// 整体替换全局 EVE 账号 → 角色归组清单。
    pub eve_accounts: Option<Vec<EveAccountProfile>>,
    /// 启用/关闭中文输入法修复。
    pub ime_fix_enabled: Option<bool>,
    /// 启用/关闭候选框跟随鼠标点击位置。
    pub ime_follow_enabled: Option<bool>,
    /// 启用/关闭 WASAPI 音量跟随。
    pub volume_follow_enabled: Option<bool>,
    /// 后台客户端目标音量百分比（0..=100）。
    pub background_volume_percent: Option<u8>,
    /// 启用/关闭后台 EcoQoS 效率模式。
    pub eco_qos_background: Option<bool>,
    /// 启用/关闭显卡驱动限帧。
    pub frame_cap_enabled: Option<bool>,
    /// 目标限帧 FPS。
    pub frame_cap_fps: Option<u32>,
    /// 启用/关闭独立 DPS 曲线浮窗。
    pub dps_overlay_enabled: Option<bool>,
    /// 没有 EVE 打开或前台不是 EVE 时自动隐藏 DPS 曲线浮窗。
    pub dps_hide_when_eve_not_frontmost: Option<bool>,
    /// 缩略图 DPS 叠加模式（`off` / `numeric` / `sparkline`）。
    pub thumbnail_dps_mode: Option<ThumbnailDpsMode>,
    /// DPS 曲线浮窗紧凑模式。
    pub dps_compact_mode: Option<bool>,
    /// DPS 曲线浮窗叠加远程维修。
    pub dps_show_repairs: Option<bool>,
    /// DPS 曲线浮窗叠加电容速率。
    pub dps_show_cap: Option<bool>,
    /// DPS 滑动平滑窗口秒数。
    pub dps_avg_window_secs: Option<u32>,
    /// DPS 时间轴跨度秒数。
    pub dps_graph_span_secs: Option<u32>,
    /// 新增或更新一条频道清单记录。
    pub upsert_channel: Option<ChannelEntry>,
    /// 删除指定 ID 的频道记录。
    pub remove_channel_id: Option<String>,
}

/// 外部 Agent / Web 端发往 EXBuddy 主协调器的反向指令。
#[derive(Debug, Clone)]
pub enum BridgeCommand {
    /// 请求合法切换焦点到指定槽位或角色。
    SwitchClient {
        /// 槽位 ID、槽位名或角色名。
        target: String,
    },
    /// 新增或更新联合预设（受写权限开关保护）。
    UpsertPreset {
        /// 目标联合预设。
        preset: Preset,
    },
    /// 增量更新 EXBuddy 运行设置、全局账号归组与频道（受写权限开关保护）。
    PatchAppSettings(AppSettingsPatch),
    /// 通知主界面刷新 EVE `.dat` 目录、快照列表、方案库与实体词典缓存。
    NotifyRefreshSettings,
    /// 推送一条消息卡片到透明浮窗。
    PushOverlayItem(OverlayFeedItem),
    /// 远程触发指定槽位缩略图高亮闪烁。
    TriggerThumbnailAlert {
        /// 槽位 ID 或角色名。
        target: String,
        /// 闪烁颜色 `#RRGGBB`。
        color: String,
        /// 持续秒数。
        duration_secs: f32,
    },
    /// 暂存外部翻译 Agent 返回的回复译文。
    StageReply(ReplyStagedPayload),
}

/// EXBuddy 向外部 WebSocket / SSE 订阅者广播的实时事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum HubEvent {
    /// 实时聊天消息 JSON。
    ChatMessage(serde_json::Value),
    /// 实时战斗事件 JSON。
    CombatEvent(serde_json::Value),
    /// 在线客户端列表变化。
    ClientsUpdated(Vec<serde_json::Value>),
    /// 玩家发起了回复翻译请求。
    ReplyRequested(ReplyRequestPayload),
}

/// 供 MCP Tools 与 Resources 读取的实时共享快照。
#[derive(Debug, Clone, Default)]
pub struct HubSnapshot {
    /// 在线槽位分配。
    pub assignments: Vec<SlotAssignmentView>,
    /// 显示器拓扑。
    pub monitors: Vec<MonitorInfo>,
    /// 全部联合预设。
    pub presets: Vec<Preset>,
    /// 当前激活预设 ID。
    pub active_preset_id: String,
    /// 最近战斗事件 JSON（最多 500 条）。
    pub recent_combat: Vec<serde_json::Value>,
    /// 最新实时 DPS 曲线与摘要快照（供 `get_combat_dps_series` 使用）。
    pub dps_snapshot: Option<serde_json::Value>,
    /// 最近聊天消息 JSON（最多 500 条）。
    pub recent_chat: Vec<serde_json::Value>,
    /// 发现的非私聊频道 JSON。
    pub channels: Vec<serde_json::Value>,
    /// 各客户端资源负载。
    pub perf: Vec<PerfMetricView>,
    /// 是否允许 Agent 写设置/预设。
    pub allow_write_settings: bool,
    /// 是否允许 Agent 切窗。
    pub allow_switch_window: bool,
    /// 统一数据根目录路径。
    pub unified_dir: String,
    /// EXBuddy 数据根目录路径（包含 `eve-profiles/`、`eve-groups-cache.json`）。
    pub data_root: String,
    /// EVE 总览 YAML 目录（`Documents\EVE\Overview`）。
    pub overview_dir: String,
    /// EVE `.dat` 设置根目录（`%LOCALAPPDATA%\CCP\EVE`）。
    pub eve_settings_root: String,
    /// EVE `.dat` 自动快照备份目录。
    pub backups_eve_settings_dir: String,
    /// 全局 EVE 账号 → 角色归组清单。
    pub eve_accounts: Vec<EveAccountProfile>,
    /// 已配置频道清单（读取对外输出时必须脱敏 `password`）。
    pub general_channels: Vec<ChannelEntry>,
    /// 运行时设置摘要快照（供 `get_app_config` 读取）。
    pub runtime_settings: serde_json::Value,
    /// ESI 角色 ID -> 角色名缓存。
    pub char_name_cache: std::collections::BTreeMap<String, String>,
    /// 当前是否检测到运行中的 EVE 客户端（写 `.dat` 锁保护）。
    pub eve_running: bool,
}

/// 供 JSON 序列化的槽位分配视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotAssignmentView {
    /// 槽位 ID。
    pub slot_id: String,
    /// 槽位名。
    pub slot_name: String,
    /// 进程 PID。
    pub pid: u32,
    /// 窗口句柄。
    pub hwnd: isize,
    /// 角色名（选人界面为 `None`）。
    pub character_name: Option<String>,
    /// 是否选人界面。
    pub is_login_screen: bool,
    /// 当前星系名（若从日志识别到）。
    pub system_name: Option<String>,
    /// 是否跳过循环。
    pub skip_cycle: bool,
}

impl SlotAssignmentView {
    /// 从 `SlotAssignment` 构造。
    pub fn from_assignment(a: &SlotAssignment, system_name: Option<String>) -> Self {
        Self {
            slot_id: a.slot_id.clone(),
            slot_name: a.slot_name.clone(),
            pid: a.client.pid,
            hwnd: a.client.hwnd,
            character_name: a.client.character_name.clone(),
            is_login_screen: a.client.is_login_screen,
            system_name,
            skip_cycle: a.skip_cycle,
        }
    }
}
