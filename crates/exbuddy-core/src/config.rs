//! EXBuddy 配置模型：联合预设、账号槽位（Slot）、循环组、热键、频道与全局设置。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 当前配置文件 Schema 版本。
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// 界面主题偏好。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    /// 跟随 Windows 系统明暗模式。
    System,
    /// 浅色主题。
    Light,
    /// 深色主题（EXFA 暗金战术风，默认）。
    #[default]
    Dark,
}

impl ThemePreference {
    /// 界面显示名。
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
}

/// 屏幕像素矩形（物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    /// 左上角 X 坐标。
    pub x: i32,
    /// 左上角 Y 坐标。
    pub y: i32,
    /// 宽度（像素）。
    pub width: u32,
    /// 高度（像素）。
    pub height: u32,
}

impl PixelRect {
    /// 创建一个像素矩形。
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 右边界 X 坐标。
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    /// 下边界 Y 坐标。
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }
}

/// 默认槽位高亮色板。
const SLOT_PALETTE: [&str; 6] = [
    "#d9a640", // EXFA 帝国金
    "#7aa7d9", // 战术蓝
    "#5fbf77", // 翠绿
    "#b48ee0", // 官员紫
    "#f0883e", // 琥珀橙
    "#e5484d", // 警报红
];

/// 全局 EVE 账号档案：将同一个 EVE 账号 ID 与其旗下最多 3 个角色归组，跨全部槽位预设共享。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EveAccountProfile {
    /// EVE 账号数字 ID（对应 `core_user_<user_id>.dat`）。
    pub user_id: String,
    /// 友好备注名（默认 `"账号 <user_id>"`）。
    pub label: String,
    /// 归属该账号的角色名列表（最多 3 个）。
    pub characters: Vec<String>,
}

impl EveAccountProfile {
    /// 判断角色名是否属于该账号档案（忽略大小写与首尾空白）。
    pub fn matches_character(&self, name: &str) -> bool {
        let target = name.trim();
        if target.is_empty() {
            return false;
        }
        self.characters
            .iter()
            .any(|c| c.trim().eq_ignore_ascii_case(target))
    }

    /// 绑定角色名到此账号（最多 3 个，去重）。
    pub fn bind_character(&mut self, name: impl Into<String>) -> bool {
        let clean = name.into().trim().to_owned();
        if clean.is_empty() || self.characters.len() >= 3 || self.matches_character(&clean) {
            return false;
        }
        self.characters.push(clean);
        true
    }

    /// 解绑角色名。
    pub fn unbind_character(&mut self, name: &str) -> bool {
        let before = self.characters.len();
        self.characters
            .retain(|c| !c.trim().eq_ignore_ascii_case(name.trim()));
        self.characters.len() != before
    }
}

/// 账号槽位：同一个账号下最多 3 个角色共享同一个位置、尺寸、高亮配色与循环次序。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSlot {
    /// 槽位唯一 ID。
    pub id: String,
    /// 槽位显示名（例如 `"槽位 1"`）。
    pub name: String,
    /// 可选账号备注（例如 `"主号 / 欧服"`）。
    pub account_label: String,
    /// 绑定的全局 EVE 账号 ID（如 `"28881532"`；绑定后该账号下全部角色自动归入此槽位）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eve_user_id: Option<String>,
    /// 绑定到此槽位的角色名列表（最多 3 个，用于未绑账号时的兜底兼容）。
    pub characters: Vec<String>,
    /// 该槽位缩略图在屏幕上的固定位置与尺寸。
    pub thumbnail_rect: PixelRect,
    /// 关联的真实 EVE 游戏主窗口目标矩形（可选，供联合对齐与 MCP 编排使用）。
    pub game_window_rect: Option<PixelRect>,
    /// 活动高亮边框颜色（`#RRGGBB`）。
    pub highlight_color: String,
    /// 槽位直达热键（例如 `"ctrl+shift+1"`）。
    pub direct_hotkey: Option<String>,
    /// 是否在循环切换时跳过该槽位。
    pub skip_cycle: bool,
}

impl Default for AccountSlot {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: "槽位".to_owned(),
            account_label: String::new(),
            eve_user_id: None,
            characters: Vec::new(),
            thumbnail_rect: PixelRect::new(20, 20, 320, 180),
            game_window_rect: None,
            highlight_color: SLOT_PALETTE[0].to_owned(),
            direct_hotkey: None,
            skip_cycle: false,
        }
    }
}

impl AccountSlot {
    /// 新建一个带序号和推荐颜色的账号槽位。
    pub fn new_indexed(index: usize, rect: PixelRect) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: format!("槽位 {}", index + 1),
            account_label: format!("账号 {}", index + 1),
            eve_user_id: None,
            characters: Vec::new(),
            thumbnail_rect: rect,
            game_window_rect: None,
            highlight_color: SLOT_PALETTE[index % SLOT_PALETTE.len()].to_owned(),
            direct_hotkey: None,
            skip_cycle: false,
        }
    }

    /// 判断某个角色名是否属于该槽位（忽略首尾空白与大小写）。
    pub fn matches_character(&self, name: &str) -> bool {
        let target = name.trim();
        if target.is_empty() {
            return false;
        }
        self.characters
            .iter()
            .any(|c| c.trim().eq_ignore_ascii_case(target))
    }

    /// 优先按全局 EVE 账号档案匹配角色，再兜底检查槽位直接绑定的角色列表。
    pub fn matches_character_with_accounts(
        &self,
        name: &str,
        accounts: &[EveAccountProfile],
    ) -> bool {
        if let Some(uid) = self
            .eve_user_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && accounts
                .iter()
                .any(|a| a.user_id.trim() == uid && a.matches_character(name))
        {
            return true;
        }
        self.matches_character(name)
    }

    /// 绑定角色名到此槽位（最多 3 个，去重）。返回是否实际添加。
    pub fn bind_character(&mut self, name: impl Into<String>) -> bool {
        let clean = name.into().trim().to_owned();
        if clean.is_empty() || self.characters.len() >= 3 || self.matches_character(&clean) {
            return false;
        }
        self.characters.push(clean);
        true
    }

    /// 解绑角色名。
    pub fn unbind_character(&mut self, name: &str) -> bool {
        let before = self.characters.len();
        self.characters
            .retain(|c| !c.trim().eq_ignore_ascii_case(name.trim()));
        self.characters.len() != before
    }
}

/// 槽位循环组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CycleGroup {
    /// 循环组唯一 ID。
    pub id: String,
    /// 显示名（例如 `"主循环"`）。
    pub name: String,
    /// 按顺序排列的槽位 ID 列表（为空时默认遍历当前预设全部未跳过槽位）。
    pub slot_ids: Vec<String>,
    /// 向前切换热键（如 `"ctrl+tab"` / `"Mouse5@game"`）。
    pub forward_hotkey: Option<String>,
    /// 向后切换热键（如 `"ctrl+shift+tab"` / `"Mouse4@game"`）。
    pub backward_hotkey: Option<String>,
}

impl Default for CycleGroup {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: "主循环".to_owned(),
            slot_ids: Vec::new(),
            forward_hotkey: Some("ctrl+shift+right".to_owned()),
            backward_hotkey: Some("ctrl+shift+left".to_owned()),
        }
    }
}

/// 全局功能热键。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralHotkeys {
    /// 显示 / 隐藏全部缩略图（避免使用反人类的 Ctrl+Alt+Win+H）。
    pub toggle_hide_all: Option<String>,
    /// 最小化全部 EVE 客户端。
    pub minimize_all: Option<String>,
    /// 在登录 / 选人窗口间循环。
    pub cycle_login_clients: Option<String>,
    /// 唤起通用浮窗的回复中转输入条。
    pub open_reply_bar: Option<String>,
    /// 一键将全部槽位拉回主屏可见区域。
    pub reset_positions: Option<String>,
}

impl Default for GeneralHotkeys {
    fn default() -> Self {
        Self {
            toggle_hide_all: Some("ctrl+shift+h".to_owned()),
            minimize_all: Some("ctrl+shift+m".to_owned()),
            cycle_login_clients: None,
            open_reply_bar: Some("ctrl+shift+r".to_owned()),
            reset_positions: None,
        }
    }
}

/// 功能窗（第 4 格可扩展槽位）挂载的模块类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UtilityWidgetKind {
    /// 实时 DPS 曲线浮窗（类 PyEveLiveDPS）。
    #[default]
    DpsGraph,
    /// 空置（不显示功能窗）。
    None,
}

impl UtilityWidgetKind {
    /// 模块中文显示名。
    pub fn label(self) -> &'static str {
        match self {
            Self::DpsGraph => "实时 DPS 曲线",
            Self::None => "空置",
        }
    }
}

/// 预设中的可扩展功能窗槽位（默认位于 2×2 网格第 4 格）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UtilitySlot {
    /// 是否启用该功能窗槽位。
    pub enabled: bool,
    /// 显示名（例如 `"功能窗"`）。
    pub name: String,
    /// 当前挂载的功能模块。
    pub widget: UtilityWidgetKind,
    /// 物理像素位置与尺寸。
    pub rect: PixelRect,
    /// 微缩图与边框强调色（`#RRGGBB`）。
    pub highlight_color: String,
}

impl Default for UtilitySlot {
    fn default() -> Self {
        Self {
            enabled: true,
            name: "功能窗".to_owned(),
            widget: UtilityWidgetKind::DpsGraph,
            rect: PixelRect::new(1574, 202, 264, 148),
            highlight_color: "#b48ee0".to_owned(),
        }
    }
}

/// 联合预设：把 EXBuddy 槽位布局、热键、提醒与 EVE 游戏内 `.dat` 设置方案关联在一起。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// 预设唯一 ID。
    pub id: String,
    /// 预设名称（例如 `"默认预设"` / `"会战三开"`）。
    pub name: String,
    /// 预设用途说明。
    pub description: String,
    /// 本预设下的全部账号槽位。
    pub slots: Vec<AccountSlot>,
    /// 可扩展功能窗槽位（第 4 格，当前默认挂载 DPS 曲线）。
    pub utility_slot: UtilitySlot,
    /// 吸附间距（默认 `0px`，实现像素无缝贴合）。
    pub snap_gap_px: i32,
    /// 是否启用 DWM 实时缩略图窗口。
    pub thumbnails_enabled: bool,
    /// 是否同步缩放全部缩略图。
    pub sync_resize: bool,
    /// 是否锁定布局（防止误拖）。
    pub lock_layout: bool,
    /// 切换窗口时是否自动最小化非活动客户端。
    pub minimize_inactive_on_switch: bool,
    /// 关联的 EVE Launcher Profile 文件夹名（例如 `"settings_Default"`）。
    pub linked_eve_profile: Option<String>,
    /// 槽位循环组列表。
    pub cycle_groups: Vec<CycleGroup>,
    /// 通用控制热键。
    pub hotkeys: GeneralHotkeys,
    /// 缩略图不透明度（0.25～1.0）。
    pub thumbnail_opacity: f32,
    /// 是否开启悬停放大。
    pub hover_zoom_enabled: bool,
    /// 悬停放大倍数（1.1～3.0）。
    pub hover_zoom_factor: f32,
    /// 缩略图是否始终置顶。
    pub always_on_top: bool,
    /// 是否隐藏当前活动客户端自己的缩略图。
    pub hide_active_thumbnail: bool,
    /// 前台不是 EVE 时是否自动隐藏缩略图。
    pub hide_when_eve_not_frontmost: bool,
    /// 离开 EVE 后的隐藏延迟（毫秒）。
    pub hide_delay_ms: u32,
    /// 是否在缩略图上绘制标题。
    pub show_title: bool,
    /// 边框粗细（像素，0～6）。
    pub border_thickness: u32,
    /// 战斗受击提醒闪烁颜色（`#RRGGBB`）。
    pub alert_flash_color: String,
    /// 战斗提醒闪烁持续秒数。
    pub alert_duration_secs: f32,
    /// 触发提醒的最小伤害值。
    pub alert_min_damage: i64,
    /// 是否包含未命中（Miss）提醒。
    pub alert_include_misses: bool,
}

impl Default for Preset {
    fn default() -> Self {
        let w = 320;
        let h = 180;
        let slots: Vec<AccountSlot> = (0..3)
            .map(|i| {
                AccountSlot::new_indexed(i, PixelRect::new(20 + (i as i32) * w as i32, 20, w, h))
            })
            .collect();
        let default_group = CycleGroup {
            slot_ids: slots.iter().map(|s| s.id.clone()).collect(),
            ..CycleGroup::default()
        };
        Self {
            id: Uuid::new_v4().to_string(),
            name: "默认预设".to_owned(),
            description: "三槽位像素无缝横排起始布局".to_owned(),
            slots,
            utility_slot: UtilitySlot::default(),
            snap_gap_px: 0,
            thumbnails_enabled: true,
            sync_resize: false,
            lock_layout: false,
            minimize_inactive_on_switch: false,
            linked_eve_profile: Some("settings_Default".to_owned()),
            cycle_groups: vec![default_group],
            hotkeys: GeneralHotkeys::default(),
            thumbnail_opacity: 0.92,
            hover_zoom_enabled: false,
            hover_zoom_factor: 1.5,
            always_on_top: true,
            hide_active_thumbnail: false,
            hide_when_eve_not_frontmost: false,
            hide_delay_ms: 1000,
            show_title: true,
            border_thickness: 2,
            alert_flash_color: "#e5484d".to_owned(),
            alert_duration_secs: 3.0,
            alert_min_damage: 1,
            alert_include_misses: true,
        }
    }
}

impl Preset {
    /// 以指定名称创建带 3 个初始槽位的预设。
    pub fn new_named(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            ..Self::default()
        }
    }

    /// 把所有槽位缩略图按 `snap_gap_px`（默认 `0px`）水平无缝拼接。
    pub fn align_slots_horizontally(&mut self) {
        if self.slots.is_empty() {
            return;
        }
        let origin = (self.slots[0].thumbnail_rect.x, self.slots[0].thumbnail_rect.y);
        crate::layout::align_slots(
            &mut self.slots,
            crate::layout::AlignMode::Horizontal,
            origin,
            self.snap_gap_px.max(0),
        );
    }
}

/// 频道清单条目（用于跨号频道聚合与可选频道密码备忘）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelEntry {
    /// 内部唯一 ID。
    pub id: String,
    /// 频道显示名（例如 `"预警频道"` / `"Corp"`）。
    pub name: String,
    /// EVE 日志头中的 Channel ID（如 `"local"` / `"corp"` / 自定义 ID）。
    pub eve_channel_id: Option<String>,
    /// 备注说明。
    pub note: String,
    /// 可选频道进房密码（明文保存于本机 `config.json`，公共频道留空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// 是否允许跨槽位共享显示（大号在线时，小号前台也能看到聚合消息）。
    pub share_across_slots: bool,
    /// 是否采集并落盘到统一聊天目录。
    pub subscribe_logs: bool,
    /// 旧版兼容字段：是否已在 Windows 凭据管理器中保存频道密码。
    pub has_saved_password: bool,
}

impl Default for ChannelEntry {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: "Local".to_owned(),
            eve_channel_id: Some("local".to_owned()),
            note: String::new(),
            password: None,
            share_across_slots: true,
            subscribe_logs: true,
            has_saved_password: false,
        }
    }
}

impl ChannelEntry {
    /// 判断该频道是否在配置中保存了非空密码。
    pub fn has_password(&self) -> bool {
        self.password
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
    }

    /// 内置默认订阅频道（严格不含私聊）。
    pub fn built_ins() -> Vec<Self> {
        vec![
            Self {
                id: "builtin-local".to_owned(),
                name: "Local（本地）".to_owned(),
                eve_channel_id: Some("local".to_owned()),
                note: "游戏内置公共频道（无需密码）".to_owned(),
                password: None,
                share_across_slots: true,
                subscribe_logs: true,
                has_saved_password: false,
            },
            Self {
                id: "builtin-corp".to_owned(),
                name: "Corp（军团）".to_owned(),
                eve_channel_id: Some("corp".to_owned()),
                note: "游戏内置军团频道（无需密码）".to_owned(),
                password: None,
                share_across_slots: true,
                subscribe_logs: true,
                has_saved_password: false,
            },
            Self {
                id: "builtin-alliance".to_owned(),
                name: "Alliance（联盟）".to_owned(),
                eve_channel_id: Some("alliance".to_owned()),
                note: "游戏内置联盟频道（无需密码，支持跨号汇总）".to_owned(),
                password: None,
                share_across_slots: true,
                subscribe_logs: true,
                has_saved_password: false,
            },
            Self {
                id: "builtin-fleet".to_owned(),
                name: "Fleet（舰队）".to_owned(),
                eve_channel_id: Some("fleet".to_owned()),
                note: "游戏内置舰队频道（无需密码，支持跨号汇总）".to_owned(),
                password: None,
                share_across_slots: true,
                subscribe_logs: true,
                has_saved_password: false,
            },
        ]
    }
}

/// DWM 角色缩略图底部可选 DPS 叠加模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThumbnailDpsMode {
    /// 关闭（不叠加任何 DPS 信息）。
    Off,
    /// 数字角标（仅左下角 `OUT / α / IN`）。
    #[default]
    Numeric,
    /// 迷你曲线 + 数字（45 秒双色实时波形 + 数值）。
    Sparkline,
}

impl ThumbnailDpsMode {
    /// 中文标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::Numeric => "数字角标",
            Self::Sparkline => "迷你曲线 + 数字",
        }
    }
}

fn default_true_flag() -> bool {
    true
}

/// 独立原生 Win32 实时 DPS 曲线浮窗配置（类 PyEveLiveDPS，零额外 GPU SwapChain）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DpsOverlaySettings {
    /// 是否显示独立 DPS 曲线浮窗。
    pub enabled: bool,
    /// 紧凑模式（单行数值 + 迷你 sparkline 曲线）。
    pub compact_mode: bool,
    /// 浮窗是否始终置顶。
    pub always_on_top: bool,
    /// 是否锁定位置与尺寸（防误拖）。
    pub lock_position: bool,
    /// 背景不透明度（0.35～1.0）。
    pub opacity: f32,
    /// 浮窗位置与尺寸（物理像素）。
    pub rect: PixelRect,
    /// 滑动平均窗口（秒，5～60）。
    pub avg_window_secs: u32,
    /// 曲线时间跨度（秒，30～300）。
    pub graph_span_secs: u32,
    /// 是否叠加远程维修 HPS 曲线。
    pub show_repairs: bool,
    /// 是否叠加电容传输/吸电毁电 GJ/s 曲线。
    pub show_cap: bool,
    /// 是否在每个 DWM 缩略图左下角显示精简 `OUT / IN` 数字（旧版兼容字段）。
    pub show_on_thumbnails: bool,
    /// 缩略图 DPS 叠加模式（`Off` / `Numeric` / `Sparkline`，为空时按 `show_on_thumbnails` 推断）。
    #[serde(default)]
    pub thumbnail_dps_mode: Option<ThumbnailDpsMode>,
    /// 没有打开任何 EVE 或前台不是 EVE 时自动隐藏 DPS 曲线浮窗（默认开启）。
    #[serde(default = "default_true_flag")]
    pub hide_when_eve_not_frontmost: bool,
    /// 角色筛选（`None` 表示全部在线角色汇总）。
    pub character_filter: Option<String>,
}

impl DpsOverlaySettings {
    /// 计算生效中的缩略图 DPS 叠加模式（100% 兼容旧 `config.json`）。
    pub fn effective_thumbnail_dps_mode(&self) -> ThumbnailDpsMode {
        self.thumbnail_dps_mode.unwrap_or(if self.show_on_thumbnails {
            ThumbnailDpsMode::Numeric
        } else {
            ThumbnailDpsMode::Off
        })
    }

    /// 切换缩略图 DPS 叠加模式并同步兼容字段。
    pub fn set_thumbnail_dps_mode(&mut self, mode: ThumbnailDpsMode) {
        self.thumbnail_dps_mode = Some(mode);
        self.show_on_thumbnails = mode != ThumbnailDpsMode::Off;
    }
}

impl Default for DpsOverlaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            compact_mode: false,
            always_on_top: true,
            lock_position: false,
            opacity: 0.90,
            rect: PixelRect::new(20, 220, 380, 175),
            avg_window_secs: 10,
            graph_span_secs: 60,
            show_repairs: false,
            show_cap: false,
            show_on_thumbnails: false,
            thumbnail_dps_mode: Some(ThumbnailDpsMode::Off),
            hide_when_eve_not_frontmost: true,
            character_filter: None,
        }
    }
}

/// 全局设置（跨预设共享）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// 界面主题。
    pub theme: ThemePreference,
    /// 自定义数据根目录（为空时使用 `%LOCALAPPDATA%\EXBuddy`）。
    pub custom_data_dir: Option<String>,
    /// 开机自启。
    pub autostart: bool,
    /// 中文输入法候选框显示修复（向默认 IME 窗补发 `WM_IME_SETCONTEXT`）。
    pub ime_fix_enabled: bool,
    /// 输入法候选框跟随上次单击位置。
    pub ime_follow_enabled: bool,
    /// WASAPI 智能音量跟随（前台有声，后台静音或降低音量）。
    pub volume_follow_enabled: bool,
    /// 后台客户端音量百分比（0 表示完全静音）。
    pub background_volume_percent: u8,
    /// 是否启用三卡非侵入显卡驱动限帧。
    pub frame_cap_enabled: bool,
    /// 目标帧率上限（30～240）。
    pub frame_cap_fps: u32,
    /// 是否对后台 EVE 客户端启用 Windows EcoQoS / 低优先级调度。
    pub eco_qos_background: bool,
    /// 是否启用本地 MCP 中转服务。
    pub mcp_enabled: bool,
    /// MCP 服务端口（仅监听 `127.0.0.1`）。
    pub mcp_port: u16,
    /// MCP Bearer 访问令牌。
    pub mcp_token: String,
    /// 是否允许外部 Agent 修改 EVE 设置或联合预设。
    pub mcp_allow_agent_write_settings: bool,
    /// 是否允许外部 Agent 请求切换窗口焦点。
    pub mcp_allow_agent_switch_window: bool,
    /// 通用浮窗不透明度（0.35～1.0）。
    pub overlay_opacity: f32,
    /// 通用浮窗字号（10～20）。
    pub overlay_font_size: f32,
    /// 通用浮窗是否显示。
    pub overlay_visible: bool,
    /// 实时 DPS 曲线浮窗配置（类 PyEveLiveDPS）。
    pub dps_overlay: DpsOverlaySettings,
    /// 频道清单与跨号共享规则。
    pub channels: Vec<ChannelEntry>,
    /// 全局 EVE 账号档案表（跨全部槽位预设共享，只需配置一次）。
    #[serde(default)]
    pub eve_accounts: Vec<EveAccountProfile>,
    /// 自动更新与 Cloudflare 镜像配置。
    #[serde(default)]
    pub update: crate::updater::UpdateSettings,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::Dark,
            custom_data_dir: None,
            autostart: false,
            ime_fix_enabled: true,
            ime_follow_enabled: true,
            volume_follow_enabled: false,
            background_volume_percent: 0,
            frame_cap_enabled: false,
            frame_cap_fps: 60,
            eco_qos_background: false,
            mcp_enabled: true,
            mcp_port: 17390,
            mcp_token: Uuid::new_v4().to_string(),
            mcp_allow_agent_write_settings: false,
            mcp_allow_agent_switch_window: true,
            overlay_opacity: 0.90,
            overlay_font_size: 12.0,
            overlay_visible: false,
            dps_overlay: DpsOverlaySettings::default(),
            channels: ChannelEntry::built_ins(),
            eve_accounts: Vec::new(),
            update: crate::updater::UpdateSettings::default(),
        }
    }
}

/// EXBuddy 顶层配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// 配置 Schema 版本。
    pub schema_version: u32,
    /// 当前激活预设的 ID。
    pub active_preset_id: String,
    /// 全部联合预设。
    pub presets: Vec<Preset>,
    /// 全局设置。
    pub general: GeneralSettings,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::new_default()
    }
}

impl AppConfig {
    /// 创建带 1 个默认预设（内含 3 个 `0px` 横排账号槽位）的初始配置。
    pub fn new_default() -> Self {
        let preset = Preset::default();
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            active_preset_id: preset.id.clone(),
            presets: vec![preset],
            general: GeneralSettings::default(),
        }
    }

    /// 归一化：确保至少有 1 个预设且 `active_preset_id` 有效，并夹取数值范围。
    pub fn normalize(&mut self) {
        if self.presets.is_empty() {
            let preset = Preset::default();
            self.active_preset_id = preset.id.clone();
            self.presets.push(preset);
        } else if !self.presets.iter().any(|p| p.id == self.active_preset_id) {
            self.active_preset_id = self.presets[0].id.clone();
        }
        for preset in &mut self.presets {
            preset.thumbnail_opacity = preset.thumbnail_opacity.clamp(0.25, 1.0);
            preset.hover_zoom_factor = preset.hover_zoom_factor.clamp(1.1, 3.0);
            preset.alert_duration_secs = preset.alert_duration_secs.clamp(0.5, 15.0);
            preset.border_thickness = preset.border_thickness.min(6);
            if preset.cycle_groups.is_empty() {
                preset.cycle_groups.push(CycleGroup {
                    slot_ids: preset.slots.iter().map(|s| s.id.clone()).collect(),
                    ..CycleGroup::default()
                });
            } else {
                let valid_ids: std::collections::HashSet<String> =
                    preset.slots.iter().map(|s| s.id.clone()).collect();
                for group in &mut preset.cycle_groups {
                    group.slot_ids.retain(|id| valid_ids.contains(id));
                    if group.slot_ids.is_empty() && !preset.slots.is_empty() {
                        group.slot_ids = preset.slots.iter().map(|s| s.id.clone()).collect();
                    }
                }
            }
        }
        self.general.background_volume_percent = self.general.background_volume_percent.min(100);
        self.general.frame_cap_fps = self.general.frame_cap_fps.clamp(15, 240);
        self.general.overlay_opacity = self.general.overlay_opacity.clamp(0.35, 1.0);
        self.general.overlay_font_size = self.general.overlay_font_size.clamp(10.0, 20.0);
        self.general.dps_overlay.opacity = self.general.dps_overlay.opacity.clamp(0.35, 1.0);
        self.general.dps_overlay.avg_window_secs =
            self.general.dps_overlay.avg_window_secs.clamp(5, 60);
        self.general.dps_overlay.graph_span_secs =
            self.general.dps_overlay.graph_span_secs.clamp(30, 300);
        self.general.dps_overlay.rect.width = self.general.dps_overlay.rect.width.clamp(220, 960);
        self.general.dps_overlay.rect.height = self.general.dps_overlay.rect.height.clamp(54, 480);
        if self.general.mcp_token.trim().is_empty() {
            self.general.mcp_token = Uuid::new_v4().to_string();
        }
        if self.general.channels.is_empty() {
            self.general.channels = ChannelEntry::built_ins();
        }
        self.general.update.mirror_base_url =
            crate::updater::normalize_mirror_base_url(&self.general.update.mirror_base_url);
    }

    /// 获取当前激活预设。
    pub fn active_preset(&self) -> Option<&Preset> {
        self.presets
            .iter()
            .find(|p| p.id == self.active_preset_id)
            .or_else(|| self.presets.first())
    }

    /// 获取当前激活预设的可变引用。
    pub fn active_preset_mut(&mut self) -> Option<&mut Preset> {
        if let Some(idx) = self.presets.iter().position(|p| p.id == self.active_preset_id) {
            self.presets.get_mut(idx)
        } else {
            self.presets.first_mut()
        }
    }

    /// 切换当前激活预设。若 ID 不存在返回 `false`。
    pub fn set_active_preset(&mut self, id: &str) -> bool {
        if self.presets.iter().any(|p| p.id == id) {
            self.active_preset_id = id.to_owned();
            true
        } else {
            false
        }
    }

    /// 将当前激活预设的「功能窗槽位」矩形同步到对应挂载的全局模块（如 DPS 浮窗）。
    pub fn sync_utility_slot_to_widget(&mut self) {
        let Some((enabled, widget, rect)) = self
            .active_preset()
            .map(|p| (p.utility_slot.enabled, p.utility_slot.widget, p.utility_slot.rect))
        else {
            return;
        };
        if enabled && widget == UtilityWidgetKind::DpsGraph {
            self.general.dps_overlay.rect = rect;
        }
    }

    /// 将全局 DPS 浮窗的当前矩形回写到当前激活预设的「功能窗槽位」。
    pub fn sync_dps_rect_to_utility_slot(&mut self) {
        let rect = self.general.dps_overlay.rect;
        if let Some(p) = self.active_preset_mut()
            && p.utility_slot.enabled
            && p.utility_slot.widget == UtilityWidgetKind::DpsGraph
        {
            p.utility_slot.rect = rect;
        }
    }

    /// 新建预设并自动切换为当前预设，返回新预设 ID。
    pub fn create_preset(&mut self, name: impl Into<String>) -> String {
        let preset = Preset::new_named(name);
        let id = preset.id.clone();
        self.active_preset_id = id.clone();
        self.presets.push(preset);
        id
    }

    /// 克隆指定预设并切换为新预设，返回新预设 ID。
    pub fn clone_preset(&mut self, id: &str, new_name: impl Into<String>) -> Option<String> {
        let source = self.presets.iter().find(|p| p.id == id)?.clone();
        let new_id = Uuid::new_v4().to_string();
        let mut id_map = std::collections::HashMap::new();
        let slots: Vec<AccountSlot> = source
            .slots
            .into_iter()
            .map(|mut s| {
                let new_slot_id = Uuid::new_v4().to_string();
                id_map.insert(s.id.clone(), new_slot_id.clone());
                s.id = new_slot_id;
                s
            })
            .collect();
        let cycle_groups = source
            .cycle_groups
            .into_iter()
            .map(|mut g| {
                g.id = Uuid::new_v4().to_string();
                g.slot_ids = g
                    .slot_ids
                    .into_iter()
                    .filter_map(|old| id_map.get(&old).cloned())
                    .collect();
                g
            })
            .collect();
        let cloned = Preset {
            id: new_id.clone(),
            name: new_name.into(),
            slots,
            cycle_groups,
            ..source
        };
        self.active_preset_id = new_id.clone();
        self.presets.push(cloned);
        Some(new_id)
    }

    /// 重命名指定预设。
    pub fn rename_preset(&mut self, id: &str, new_name: impl Into<String>) -> bool {
        let clean = new_name.into().trim().to_owned();
        if clean.is_empty() {
            return false;
        }
        if let Some(preset) = self.presets.iter_mut().find(|p| p.id == id) {
            preset.name = clean;
            true
        } else {
            false
        }
    }

    /// 删除指定预设（至少保留 1 个预设）。
    pub fn delete_preset(&mut self, id: &str) -> bool {
        if self.presets.len() <= 1 {
            return false;
        }
        let before = self.presets.len();
        self.presets.retain(|p| p.id != id);
        if self.presets.len() == before {
            return false;
        }
        self.normalize();
        true
    }

    /// 在当前预设末尾新增一个账号槽位（紧贴前一个槽位右侧，间距取 `snap_gap_px`）。
    pub fn add_slot(&mut self) -> Option<String> {
        let preset = self.active_preset_mut()?;
        let index = preset.slots.len();
        let rect = if let Some(last) = preset.slots.last() {
            PixelRect::new(
                last.thumbnail_rect
                    .x
                    .saturating_add(last.thumbnail_rect.width as i32 + preset.snap_gap_px.max(0)),
                last.thumbnail_rect.y,
                last.thumbnail_rect.width,
                last.thumbnail_rect.height,
            )
        } else {
            PixelRect::new(20, 20, 320, 180)
        };
        let slot = AccountSlot::new_indexed(index, rect);
        let id = slot.id.clone();
        preset.slots.push(slot);
        if let Some(group) = preset.cycle_groups.first_mut() {
            group.slot_ids.push(id.clone());
        }
        Some(id)
    }

    /// 从当前预设中删除指定槽位。
    pub fn remove_slot(&mut self, slot_id: &str) -> bool {
        let Some(preset) = self.active_preset_mut() else {
            return false;
        };
        let before = preset.slots.len();
        preset.slots.retain(|s| s.id != slot_id);
        for group in &mut preset.cycle_groups {
            group.slot_ids.retain(|id| id != slot_id);
        }
        preset.slots.len() != before
    }

    /// 在当前预设中查找绑定了指定角色名的槽位（支持全局账号 ID 归属）。
    pub fn resolve_slot_for_character(&self, character_name: &str) -> Option<&AccountSlot> {
        self.active_preset()?
            .slots
            .iter()
            .find(|s| s.matches_character_with_accounts(character_name, &self.general.eve_accounts))
    }

    /// 确保全局 EVE 账号档案中存在指定 `user_id` 并返回其可变引用。
    pub fn ensure_eve_account(&mut self, user_id: &str) -> &mut EveAccountProfile {
        let uid = user_id.trim();
        if let Some(pos) = self
            .general
            .eve_accounts
            .iter()
            .position(|a| a.user_id.trim() == uid)
        {
            return &mut self.general.eve_accounts[pos];
        }
        self.general.eve_accounts.push(EveAccountProfile {
            user_id: uid.to_owned(),
            label: format!("账号 {uid}"),
            characters: Vec::new(),
        });
        self.general.eve_accounts.last_mut().expect("just pushed")
    }

    /// 将角色绑定到指定 EVE 账号（自动从其他账号迁出保证单归属，上限 3 角色）。
    pub fn bind_character_to_account(&mut self, user_id: &str, character: &str) -> bool {
        let uid = user_id.trim();
        let ch = character.trim();
        if uid.is_empty() || ch.is_empty() {
            return false;
        }
        // 先检查目标账号是否已满且未包含该角色
        if let Some(target) = self
            .general
            .eve_accounts
            .iter()
            .find(|a| a.user_id.trim() == uid)
            && target.characters.len() >= 3
            && !target.matches_character(ch)
        {
            return false;
        }
        for acc in &mut self.general.eve_accounts {
            if acc.user_id.trim() != uid {
                acc.unbind_character(ch);
            }
        }
        self.ensure_eve_account(uid).bind_character(ch)
    }

    /// 从指定 EVE 账号解绑角色。
    pub fn unbind_character_from_account(&mut self, user_id: &str, character: &str) -> bool {
        let uid = user_id.trim();
        if let Some(acc) = self
            .general
            .eve_accounts
            .iter_mut()
            .find(|a| a.user_id.trim() == uid)
        {
            return acc.unbind_character(character);
        }
        false
    }

    /// 新增或更新一个联合预设（供 MCP 编排使用）。
    pub fn upsert_preset(&mut self, preset: Preset) -> String {
        let id = preset.id.clone();
        if let Some(existing) = self.presets.iter_mut().find(|p| p.id == id) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
        self.normalize();
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_three_adjacent_slots() {
        let cfg = AppConfig::new_default();
        let preset = cfg.active_preset().expect("active preset");
        assert_eq!(preset.slots.len(), 3);
        assert_eq!(preset.snap_gap_px, 0);
        assert_eq!(preset.slots[0].thumbnail_rect, PixelRect::new(20, 20, 320, 180));
        assert_eq!(preset.slots[1].thumbnail_rect, PixelRect::new(340, 20, 320, 180));
        assert_eq!(preset.slots[2].thumbnail_rect, PixelRect::new(660, 20, 320, 180));
        assert_eq!(cfg.general.channels.len(), 4);
    }

    #[test]
    fn config_round_trip_json() {
        let mut cfg = AppConfig::new_default();
        cfg.active_preset_mut().unwrap().slots[0].bind_character("Pilot One");
        let json = serde_json::to_string_pretty(&cfg).expect("serialize");
        let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, cfg);
    }

    #[test]
    fn preset_crud_and_guards() {
        let mut cfg = AppConfig::new_default();
        let first_id = cfg.active_preset_id.clone();
        assert!(!cfg.delete_preset(&first_id), "cannot delete last preset");

        let cloned_id = cfg.clone_preset(&first_id, "会战预设").expect("clone");
        assert_eq!(cfg.presets.len(), 2);
        assert_eq!(cfg.active_preset_id, cloned_id);
        assert!(cfg.rename_preset(&cloned_id, "会战三开"));
        assert_eq!(cfg.active_preset().unwrap().name, "会战三开");

        let created_id = cfg.create_preset("挖矿");
        assert_eq!(cfg.presets.len(), 3);
        assert!(cfg.set_active_preset(&first_id));
        assert!(cfg.delete_preset(&created_id));
        assert_eq!(cfg.presets.len(), 2);
    }

    #[test]
    fn slot_character_binding_is_case_insensitive_and_capped() {
        let mut cfg = AppConfig::new_default();
        let slot = &mut cfg.active_preset_mut().unwrap().slots[0];
        assert!(slot.bind_character("  Alpha  "));
        assert!(!slot.bind_character("alpha"));
        assert!(slot.bind_character("Beta"));
        assert!(slot.bind_character("Gamma"));
        assert!(!slot.bind_character("Delta"), "max 3 characters per slot");

        assert!(cfg.resolve_slot_for_character("ALPHA").is_some());
        assert!(cfg.resolve_slot_for_character("unknown").is_none());
    }

    #[test]
    fn align_slots_horizontally_snaps_with_zero_gap() {
        let mut preset = Preset::default();
        preset.slots[1].thumbnail_rect.x = 500;
        preset.slots[1].thumbnail_rect.y = 99;
        preset.slots[2].thumbnail_rect.width = 400;
        preset.snap_gap_px = 0;
        preset.align_slots_horizontally();

        assert_eq!(preset.slots[0].thumbnail_rect.x, 20);
        assert_eq!(preset.slots[1].thumbnail_rect.x, 340);
        assert_eq!(preset.slots[1].thumbnail_rect.y, 20);
        assert_eq!(preset.slots[2].thumbnail_rect.x, 660);
        assert_eq!(preset.slots[2].thumbnail_rect.width, 400);
    }

    #[test]
    fn repairs_stale_cycle_group_slot_ids_on_normalize() {
        let mut cfg = AppConfig::new_default();
        cfg.presets[0].cycle_groups[0].slot_ids =
            vec!["stale-id-1".to_owned(), "stale-id-2".to_owned()];
        cfg.normalize();
        let expected: Vec<String> = cfg.presets[0].slots.iter().map(|s| s.id.clone()).collect();
        assert_eq!(cfg.presets[0].cycle_groups[0].slot_ids, expected);
    }

    #[test]
    fn thumbnail_dps_mode_is_backward_compatible_and_switches_cleanly() {
        let mut s = DpsOverlaySettings {
            show_on_thumbnails: true,
            thumbnail_dps_mode: None,
            ..DpsOverlaySettings::default()
        };
        assert_eq!(s.effective_thumbnail_dps_mode(), ThumbnailDpsMode::Numeric);
        s.show_on_thumbnails = false;
        assert_eq!(s.effective_thumbnail_dps_mode(), ThumbnailDpsMode::Off);
        s.set_thumbnail_dps_mode(ThumbnailDpsMode::Sparkline);
        assert_eq!(s.effective_thumbnail_dps_mode(), ThumbnailDpsMode::Sparkline);
        assert!(s.show_on_thumbnails);
        s.set_thumbnail_dps_mode(ThumbnailDpsMode::Off);
        assert!(!s.show_on_thumbnails);
    }

    #[test]
    fn account_profile_binding_resolves_all_characters_to_same_slot() {
        let mut cfg = AppConfig::new_default();
        assert!(cfg.bind_character_to_account("28881532", "Vardal"));
        assert!(cfg.bind_character_to_account("28881532", "AltOne"));
        assert!(cfg.bind_character_to_account("28881532", "AltTwo"));
        assert!(!cfg.bind_character_to_account("28881532", "AltThree"));

        cfg.presets[0].slots[1].eve_user_id = Some("28881532".to_owned());
        assert_eq!(
            cfg.resolve_slot_for_character("vardal").map(|s| s.id.as_str()),
            Some(cfg.presets[0].slots[1].id.as_str())
        );
        assert_eq!(
            cfg.resolve_slot_for_character("AltTwo").map(|s| s.id.as_str()),
            Some(cfg.presets[0].slots[1].id.as_str())
        );
        // 迁出到另一账号后自动不再命中旧账号槽位
        assert!(cfg.bind_character_to_account("31375741", "AltTwo"));
        assert!(cfg.resolve_slot_for_character("AltTwo").is_none());
    }

    #[test]
    fn dps_hide_when_eve_not_frontmost_defaults_true_for_legacy_json() {
        let legacy = r#"{"enabled":true,"compact_mode":false,"always_on_top":true,"lock_position":false,"opacity":0.9,"rect":{"x":20,"y":220,"width":380,"height":175},"avg_window_secs":10,"graph_span_secs":60,"show_repairs":false,"show_cap":false,"show_on_thumbnails":false,"character_filter":null}"#;
        let parsed: DpsOverlaySettings = serde_json::from_str(legacy).expect("parse legacy dps");
        assert!(parsed.hide_when_eve_not_frontmost);
    }
}
