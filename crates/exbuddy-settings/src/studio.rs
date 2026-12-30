//! EVE 窗口与全量设置模拟器（EVE Studio）核心数据模型、碰撞检测与无损批量写入器。
//!
//! 将 `core_char_*.dat`（窗口/堆栈/Neocom/探针分离）、`core_user_*.dat`（总览/战斗特效/弹窗屏蔽/快捷键）
//! 与 `core_public__.yaml`（分辨率/UI缩放/字体/画质档位/音量）及 `prefs.ini`（客户端语言/分隔符）
//! 统一建模为可实时编辑、可回滚的文档。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue, json};

use crate::backup::create_snapshot;
use crate::inspect::decode_dat_json;
use crate::prefs_ini::{EvePrefsConfig, load_prefs_ini, update_prefs_ini_content};
use crate::public_yaml::{EvePublicConfig, load_public_yaml, update_public_yaml_content};

/// 模拟器预览场景。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SimSceneMode {
    /// 太空战斗/扫描态（显示选中目标、总览、无人机、扫描夹，隐藏空间站面板）。
    #[default]
    Space,
    /// 空间站停靠态（显示空间站服务面板 `lobbyWnd`，隐藏太空战术窗）。
    Station,
    /// 舰队作战态（太空态 + 舰队与关注列表）。
    Fleet,
    /// 全部已打开窗口同时叠加预览。
    All,
}

impl SimSceneMode {
    /// 中文场景名。
    pub fn label(self) -> &'static str {
        match self {
            Self::Space => "太空常驻",
            Self::Station => "进站常驻",
            Self::Fleet => "组队常驻",
            Self::All => "全部常驻",
        }
    }
}

/// 窗口在模拟器中的分层：区分长期常驻 HUD 窗口与按需临时功能窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SimWindowTier {
    /// 长期常驻在 HUD 上的核心战术/基础窗口。
    #[default]
    Core,
    /// 平时关闭、按需临时打开的功能窗口（市场/装配/钱包/合同等）。
    OnDemand,
}

fn default_true() -> bool {
    true
}

/// 窗口在 EVE 中的常见出现时机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SimWindowVisibility {
    /// 太空与空间站均可能打开（聊天、仓库、地点等）。
    Always,
    /// 仅太空显示（总览、选中目标、无人机、扫描器）。
    SpaceOnly,
    /// 仅进站显示（`lobbyWnd`、`InventoryStructure`）。
    StationOnly,
    /// 仅舰队时显示（舰队窗、关注列表）。
    FleetOnly,
}

impl SimWindowVisibility {
    /// 中文短标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "通用",
            Self::SpaceOnly => "太空",
            Self::StationOnly => "进站",
            Self::FleetOnly => "组队",
        }
    }
}

/// 模拟器里的单个 EVE 游戏内窗口条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimWindow {
    /// EVE 内部窗口 ID。
    pub window_id: String,
    /// 友好中文标题。
    pub label_zh: String,
    /// 类别标签（总览 / 扫描 / 聊天 / 空间站 / 舰队 / 物品 / 商业交易 / 舰船装配 等）。
    pub category: String,
    /// 典型可见场景。
    pub visibility: SimWindowVisibility,
    /// 窗口分层（常驻核心窗 / 按需临时窗）。
    #[serde(default)]
    pub tier: SimWindowTier,
    /// 模拟器画布显示开关（与 EVE 自身 `open` 解耦）。
    #[serde(default = "default_true")]
    pub preview_on_canvas: bool,
    /// 一句话中文说明。
    #[serde(default)]
    pub desc_zh: String,
    /// EVE 逻辑坐标 X。
    pub eve_x: i64,
    /// EVE 逻辑坐标 Y。
    pub eve_y: i64,
    /// EVE 逻辑宽度。
    pub eve_w: i64,
    /// EVE 逻辑高度。
    pub eve_h: i64,
    /// 是否打开。
    pub open: bool,
    /// 是否最小化。
    pub minimized: bool,
    /// 是否浅背景（无边框/半透明）。
    pub light_bg: bool,
    /// 是否紧凑模式。
    pub compact: bool,
    /// 是否锁定位置/尺寸防止误拖（对应 `windows.lockedWindows`）。
    #[serde(default)]
    pub locked: bool,
    /// 所属标签夹 ID（如 `"ChatWindowStack"` / `"777"`；`None` 表示独立窗口）。
    pub stack_id: Option<String>,
}

impl SimWindow {
    /// 判断该窗口在给定预览场景下是否应绘制（基于 EVE 自身 `open` 与场景）。
    pub fn is_visible_in_scene(&self, scene: SimSceneMode) -> bool {
        if !self.open || self.minimized {
            return false;
        }
        match scene {
            SimSceneMode::All => true,
            SimSceneMode::Space => {
                matches!(self.visibility, SimWindowVisibility::Always | SimWindowVisibility::SpaceOnly)
            }
            SimSceneMode::Station => {
                matches!(self.visibility, SimWindowVisibility::Always | SimWindowVisibility::StationOnly)
            }
            SimSceneMode::Fleet => !matches!(self.visibility, SimWindowVisibility::StationOnly),
        }
    }

    /// 判断该窗口当前是否应渲染在模拟器画布上（综合 `preview_on_canvas` 与分层规则）。
    pub fn is_shown_on_canvas(&self, scene: SimSceneMode) -> bool {
        if !self.preview_on_canvas {
            return false;
        }
        match self.tier {
            SimWindowTier::Core => self.is_visible_in_scene(scene),
            SimWindowTier::OnDemand => true,
        }
    }
}

/// 单个总览预设的可编辑模型（完整保留所有未知 GroupID / StateID）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewPresetModel {
    /// 预设键名（例如 `"DefaultPreset_639432"` 或自定义名）。
    pub name: String,
    /// 勾选的实体组 ID 列表。
    pub groups: Vec<i64>,
    /// 过滤（隐藏）的状态 ID 列表。
    pub filtered_states: Vec<i64>,
    /// 始终显示的状态 ID 列表。
    pub always_shown_states: Vec<i64>,
}

/// 单个总览标签页摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewTabModel {
    /// 标签整数 ID（`0..20`，与 `tabsettings_new` 的 `int:<id>` 及 `tabsByWindowInstanceID` 一一对应）。
    #[serde(default)]
    pub tab_id: i64,
    /// 标签索引键（如 `"int:0"`）。
    pub index: String,
    /// 标签名称。
    pub name: String,
    /// 关联总览预设。
    pub overview_preset: String,
    /// 关联图标（Bracket）预设。
    pub bracket_preset: String,
}

/// 解析多总览分窗 ID：`"overview_1" -> Some(1)`，`"overview_9" -> Some(9)`，主窗 `"overview"` 或非法串返回 `None`。
pub fn parse_extra_overview_index(win_id: &str) -> Option<usize> {
    let rest = win_id.strip_prefix("overview_")?;
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let idx: usize = rest.parse().ok()?;
    (idx >= 1).then_some(idx)
}

/// 按窗口序号生成 EVE 内部总览窗口 ID：`0 -> "overview"`，`k >= 1 -> "overview_{k}"`。
pub fn overview_window_id(window_idx: usize) -> String {
    if window_idx == 0 {
        "overview".to_owned()
    } else {
        format!("overview_{window_idx}")
    }
}

fn eve_str_val(s: &str) -> JsonValue {
    if s.is_ascii() {
        JsonValue::String(format!("bytes:{s}"))
    } else {
        JsonValue::String(format!("utf8:{s}"))
    }
}

/// 浮动消息框配置（对应 `ui.damageMessages_config` 与 `ui.generalMessages_config`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FloatingMessageConfig {
    /// 字号（常见 9..=20，默认 11）。
    pub font_size: i64,
    /// 对齐方式（`"left"` / `"center"` / `"right"`，默认 `"center"`）。
    pub align: String,
    /// 相对屏幕水平中心的偏移 X（像素）。
    pub offset_x: i64,
    /// 相对屏幕顶部的 Y 坐标（像素）。
    pub pos_y: i64,
}

impl Default for FloatingMessageConfig {
    fn default() -> Self {
        Self {
            font_size: 11,
            align: "center".to_owned(),
            offset_x: 0,
            pos_y: 520,
        }
    }
}

/// 账号级 `core_user_*.dat` 全量可编辑模型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettingsModel {
    /// 导弹特效。
    pub fx_missiles: bool,
    /// 炮塔特效。
    pub fx_turrets: bool,
    /// 通用特效。
    pub fx_effects: bool,
    /// 爆炸特效。
    pub fx_explosions: bool,
    /// 尾迹特效。
    pub fx_trails: bool,
    /// 镜头轻微晃动。
    pub cam_bobbing: bool,
    /// 镜头震动。
    pub cam_shake: bool,
    /// 小行星带雾效。
    pub asteroid_fog: bool,
    /// 小行星带体积光。
    pub asteroid_godrays: bool,
    /// 小行星带大气效果。
    pub asteroid_atmospherics: bool,
    /// 锁定装备槽位防止误拖。
    pub lock_modules: bool,
    /// 隐藏船体 HUD 空槽位。
    pub hide_empty_slots: bool,
    /// 船体 HUD 置于顶部。
    pub ship_ui_align_top: bool,
    /// 显示装备细分隔线。
    pub show_module_hairlines: bool,
    /// 渲染无人机 3D 模型。
    pub drone_models_enabled: bool,
    /// 动态镜头移动。
    pub cam_dynamic_movement: bool,
    /// 反转镜头垂直 Y 轴。
    pub cam_invert_y: bool,
    /// 反转鼠标滚轮缩放方向。
    pub cam_invert_zoom: bool,
    /// 镜头水平偏移（`-0.5..=0.5`）。
    pub cam_offset: f64,
    /// 界面跟随镜头偏移。
    pub offset_ui_with_camera: bool,
    /// 本地频道使用紧凑成员列表。
    pub chat_condensed_local: bool,
    /// 使用小号声望色标。
    pub use_small_color_tags: bool,
    /// 货舱/容器窗口自动适配大小。
    pub container_auto_size: bool,
    /// 进站默认视角（`"hangar"` 机库内 / `"station"` 站外省显卡）。
    pub default_docking_view: String,
    /// 镜头惯性（`0.0..=1.0`）。
    pub cam_inertia: f64,
    /// 镜头灵敏度（`0.0..=1.0`）。
    pub cam_sensitivity: f64,
    /// 高级追踪镜头开关。
    pub cam_advanced: bool,
    /// 锁定目标条锚点比例 `(x_ratio, y_ratio)`（`0.02..=0.98`，对应 `ui.targetOrigin`）。
    pub target_origin: (f64, f64),
    /// “不再提示”弹窗开关表（键为 `suppress.*`）。
    pub suppress_flags: BTreeMap<String, bool>,
    /// 总览目标十字准星。
    pub ov_target_crosshair: bool,
    /// 总览隐藏军团简称。
    pub ov_hide_corp_ticker: bool,
    /// 总览使用小号字体。
    pub ov_use_small_text: bool,
    /// 总览广播置顶。
    pub ov_broadcasts_to_top: bool,
    /// 战术视角显示。
    pub ov_view_tactical: bool,
    /// 射程内高亮显示。
    pub ov_show_in_target_range: bool,
    /// 显示最高伤害来源提示。
    pub ov_show_biggest_damage: bool,
    /// 当前启用列。
    pub ov_columns: Vec<String>,
    /// 列顺序。
    pub ov_column_order: Vec<String>,
    /// 全部总览预设。
    pub ov_presets: Vec<OverviewPresetModel>,
    /// 标签页摘要。
    pub ov_tabs: Vec<OverviewTabModel>,
    /// 多总览分窗映射（对应 `overview.tabsByWindowInstanceID`：`[bucket_0_tab_ids, bucket_1_tab_ids, ...]`）。
    #[serde(default)]
    pub ov_tabs_by_window: Vec<Vec<i64>>,
    /// 自定义快捷键映射（`命令名 -> Win32 VK 键码元组`）。
    pub custom_cmds: BTreeMap<String, Vec<i64>>,
}

impl Default for UserSettingsModel {
    fn default() -> Self {
        let mut suppress_flags = BTreeMap::new();
        for &(k, _) in KNOWN_SUPPRESS_KEYS {
            suppress_flags.insert(k.to_owned(), false);
        }
        Self {
            fx_missiles: true,
            fx_turrets: true,
            fx_effects: true,
            fx_explosions: true,
            fx_trails: false,
            cam_bobbing: false,
            cam_shake: false,
            asteroid_fog: true,
            asteroid_godrays: true,
            asteroid_atmospherics: false,
            lock_modules: false,
            hide_empty_slots: false,
            ship_ui_align_top: false,
            show_module_hairlines: true,
            drone_models_enabled: true,
            cam_dynamic_movement: true,
            cam_invert_y: false,
            cam_invert_zoom: false,
            cam_offset: 0.0,
            offset_ui_with_camera: false,
            chat_condensed_local: false,
            use_small_color_tags: false,
            container_auto_size: false,
            default_docking_view: "hangar".to_owned(),
            cam_inertia: 0.0,
            cam_sensitivity: 0.0,
            cam_advanced: false,
            target_origin: (0.694, 0.645),
            suppress_flags,
            ov_target_crosshair: true,
            ov_hide_corp_ticker: true,
            ov_use_small_text: false,
            ov_broadcasts_to_top: false,
            ov_view_tactical: false,
            ov_show_in_target_range: false,
            ov_show_biggest_damage: false,
            ov_columns: vec![
                "ICON".to_owned(),
                "DISTANCE".to_owned(),
                "TYPE".to_owned(),
                "NAME".to_owned(),
                "VELOCITY".to_owned(),
            ],
            ov_column_order: crate::groups_catalog::OVERVIEW_COLUMNS
                .iter()
                .map(|(k, _)| (*k).to_owned())
                .collect(),
            ov_presets: Vec::new(),
            ov_tabs: Vec::new(),
            ov_tabs_by_window: Vec::new(),
            custom_cmds: BTreeMap::new(),
        }
    }
}

/// 常见 EVE “不再提示”弹窗键与中文含义。
pub const KNOWN_SUPPRESS_KEYS: &[(&str, &str)] = &[
    ("suppress.WormholeJumpingFromHiSec", "从高安跳进虫洞时警告"),
    ("suppress.ConfirmJumpToUnsafeSS", "跳入低安/00星系时警告"),
    ("suppress.ConfirmJumpToTriglavianSS", "跳入三神裔星系时警告"),
    ("suppress.ConfirmJumpToEdencomSS", "跳入伊甸共同体星系时警告"),
    ("suppress.MapAutoPilotAvoidSystems", "自动导航避开星系提示"),
    ("suppress.RigFittingInfo", "装配改装件（不可拆）提示"),
    ("suppress.ConConfirmCreateContract", "创建合同确认提示"),
    ("suppress.ConNonEmptyContainer2", "合同含非空容器提示"),
    ("suppress.ConNonEmptyShip", "合同含非空舰船提示"),
    ("suppress.TradeShipWarning", "交易舰船警告"),
    ("suppress.AskLogoffToCharacterSelection", "退回角色选择界面确认"),
    ("suppress.AskQuitGame", "退出游戏确认弹窗"),
];

/// 返回 `suppress.*` 键的中文描述。
pub fn suppress_label_zh(key: &str) -> String {
    KNOWN_SUPPRESS_KEYS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| key.strip_prefix("suppress.").unwrap_or(key).to_owned())
}

/// 一体化「EVE 窗口与全量设置模拟器」内存文档。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EveStudioDocument {
    /// 源角色 `.dat` 路径。
    pub source_char_path: Option<PathBuf>,
    /// 源账号 `.dat` 路径。
    pub source_user_path: Option<PathBuf>,
    /// 全局 `core_public__.yaml` 路径。
    pub public_yaml_path: Option<PathBuf>,
    /// 全局 `prefs.ini` 路径（客户端语言与分隔符）。
    pub prefs_ini_path: Option<PathBuf>,
    /// Neocom 宽度（逻辑像素，通常 `45`）。
    pub neocom_width: i64,
    /// 探针扫描器是否嵌入星系图（`false` 时可与其他扫描窗合并成标签夹）。
    pub map_probe_embedded: bool,
    /// 定向扫描器是否嵌入星系图（`false` 时独立弹出或并入扫描夹）。
    pub map_direction_embedded: bool,
    /// 船体电容环 HUD 水平偏移（逻辑像素，`-600..=600`）。
    pub ship_ui_left_offset: i64,
    /// 通知栏气泡位置偏移 `(offset_from_right, offset_from_bottom)`（对应 `notifications.notification_badge_offset`）。
    pub notification_badge_offset: (i64, i64),
    /// 战斗伤害浮动消息配置（对应 `ui.damageMessages_config`）。
    pub damage_messages: FloatingMessageConfig,
    /// 系统提示浮动消息配置（对应 `ui.generalMessages_config`）。
    pub general_messages: FloatingMessageConfig,
    /// 窗口毛玻璃模糊（角色级 `enableWindowBlur`）。
    pub enable_window_blur: bool,
    /// 盾甲结构血量显示模式（`0`=百分比，`1`=数值）。
    pub health_display_mode: i64,
    /// 逻辑桌面宽（来自分辨率 ÷ UI 缩放）。
    pub desktop_w: i64,
    /// 逻辑桌面高（来自分辨率 ÷ UI 缩放）。
    pub desktop_h: i64,
    /// 全部受管窗口。
    pub windows: Vec<SimWindow>,
    /// 账号级总览、特效、弹窗屏蔽、快捷键。
    pub user: UserSettingsModel,
    /// 全局显示、画质、字体、音量。
    pub public: EvePublicConfig,
    /// 全局客户端语言与分隔符（`prefs.ini`）。
    pub prefs: EvePrefsConfig,
}

impl Default for EveStudioDocument {
    fn default() -> Self {
        let public = EvePublicConfig::default();
        let (dw, dh) = public.logical_desktop();
        let mut doc = Self {
            source_char_path: None,
            source_user_path: None,
            public_yaml_path: None,
            prefs_ini_path: None,
            neocom_width: 45,
            map_probe_embedded: false,
            map_direction_embedded: false,
            ship_ui_left_offset: 0,
            notification_badge_offset: (1327, 18),
            damage_messages: FloatingMessageConfig {
                font_size: 11,
                align: "center".to_owned(),
                offset_x: -7,
                pos_y: 519,
            },
            general_messages: FloatingMessageConfig {
                font_size: 11,
                align: "center".to_owned(),
                offset_x: -254,
                pos_y: 888,
            },
            enable_window_blur: true,
            health_display_mode: 0,
            desktop_w: dw,
            desktop_h: dh,
            windows: curated_template_windows(),
            user: UserSettingsModel::default(),
            public,
            prefs: EvePrefsConfig::default(),
        };
        doc.apply_recommended_template();
        doc
    }
}

impl EveStudioDocument {
    /// 根据当前 `public` 的分辨率与 UI 缩放刷新画布逻辑桌面尺寸。
    pub fn recompute_desktop(&mut self) {
        let (w, h) = self.public.logical_desktop();
        self.desktop_w = w;
        self.desktop_h = h;
    }

    /// 套用 EXBuddy 推荐的无重叠模板布局（保留 `user` 与 `public` 设置）。
    pub fn apply_recommended_template(&mut self) {
        self.neocom_width = 45;
        self.map_probe_embedded = false;
        self.map_direction_embedded = false;
        self.windows = curated_template_windows();
        self.sync_overview_windows();
    }

    /// 根据 `user.ov_tabs` 与 `user.ov_tabs_by_window` 同步画布上的多总览窗口（`overview` + `overview_1..N`）。
    pub fn sync_overview_windows(&mut self) {
        let valid_ids: HashSet<i64> = self.user.ov_tabs.iter().map(|t| t.tab_id).collect();
        if valid_ids.is_empty() {
            self.user.ov_tabs_by_window.clear();
            return;
        }

        let mut assigned: HashSet<i64> = HashSet::new();
        let mut buckets: Vec<Vec<i64>> = Vec::new();
        for bucket in &self.user.ov_tabs_by_window {
            let mut clean = Vec::new();
            for &tid in bucket {
                if valid_ids.contains(&tid) && assigned.insert(tid) {
                    clean.push(tid);
                }
            }
            buckets.push(clean);
        }
        if buckets.is_empty() {
            buckets.push(Vec::new());
        }
        for tab in &self.user.ov_tabs {
            if assigned.insert(tab.tab_id) {
                buckets[0].push(tab.tab_id);
            }
        }
        // 移除第 2 个及以后的空分窗；若主窗为空但后面有窗，则提升第一个非空窗为主窗
        let mut non_empty: Vec<Vec<i64>> = Vec::new();
        for (idx, b) in buckets.into_iter().enumerate() {
            if idx == 0 || !b.is_empty() {
                non_empty.push(b);
            }
        }
        if non_empty.first().is_some_and(Vec::is_empty) && non_empty.len() > 1 {
            non_empty.remove(0);
        }
        self.user.ov_tabs_by_window = non_empty;

        let active_count = self.user.ov_tabs_by_window.len();
        let tab_name_map: BTreeMap<i64, String> = self
            .user
            .ov_tabs
            .iter()
            .map(|t| (t.tab_id, t.name.clone()))
            .collect();

        for idx in 0..active_count {
            let win_id = overview_window_id(idx);
            let names: Vec<String> = self.user.ov_tabs_by_window[idx]
                .iter()
                .filter_map(|tid| tab_name_map.get(tid).cloned())
                .collect();
            let short = match names.len() {
                0 => String::new(),
                1 => names[0].clone(),
                2 => format!("{}/{}", names[0], names[1]),
                n => format!("{}/{}/+{}", names[0], names[1], n - 2),
            };
            let label = if idx == 0 {
                if short.is_empty() {
                    "总览".to_owned()
                } else {
                    format!("总览 · {short}")
                }
            } else if short.is_empty() {
                format!("总览 #{}", idx + 1)
            } else {
                format!("总览 #{} · {short}", idx + 1)
            };

            if let Some(w) = self.windows.iter_mut().find(|w| w.window_id == win_id) {
                w.label_zh = label;
                w.tier = SimWindowTier::Core;
                w.category = "总览".to_owned();
                w.visibility = SimWindowVisibility::SpaceOnly;
                w.open = true;
                w.minimized = false;
                w.preview_on_canvas = true;
            } else {
                let (bx, by, bw, bh) = self
                    .windows
                    .iter()
                    .find(|w| w.window_id == "overview")
                    .map(|w| (w.eve_x, w.eve_y, w.eve_w.min(360), 220))
                    .unwrap_or((1476, 190, 320, 220));
                let step = (idx as i64 - 1).max(0);
                let col = step % 3;
                let row = step / 3;
                let nx = (bx - col * (bw + 4)).clamp(45, (self.desktop_w - bw).max(45));
                let ny = (by + 240 + row * (bh + 4)).clamp(16, (self.desktop_h - bh - 16).max(16));
                self.windows.push(SimWindow {
                    window_id: win_id,
                    label_zh: label,
                    category: "总览".to_owned(),
                    visibility: SimWindowVisibility::SpaceOnly,
                    tier: SimWindowTier::Core,
                    preview_on_canvas: true,
                    desc_zh: "大团战/多总览独立分窗（与 tabsByWindowInstanceID 对应）".to_owned(),
                    eve_x: nx,
                    eve_y: ny,
                    eve_w: bw,
                    eve_h: bh,
                    open: true,
                    minimized: false,
                    light_bg: true,
                    compact: false,
                    locked: false,
                    stack_id: None,
                });
            }
        }

        // 将已合并回主窗的旧 overview_{k} 标为关闭并从画布隐藏（保留位置以便日后再拆）
        for w in &mut self.windows {
            if let Some(k) = parse_extra_overview_index(&w.window_id)
                && k >= active_count
            {
                w.open = false;
                w.preview_on_canvas = false;
                w.label_zh = format!("总览 #{} (已合回)", k + 1);
            }
        }
    }

    /// 把指定总览标签移动到某个总览窗；`target_window_idx == None` 表示拆成独立新窗（最多 20 窗）。
    pub fn move_overview_tab_to_window(&mut self, tab_id: i64, target_window_idx: Option<usize>) {
        if !self.user.ov_tabs.iter().any(|t| t.tab_id == tab_id) {
            return;
        }
        self.sync_overview_windows();
        for b in &mut self.user.ov_tabs_by_window {
            b.retain(|&id| id != tab_id);
        }
        match target_window_idx {
            Some(idx) if idx < self.user.ov_tabs_by_window.len() => {
                self.user.ov_tabs_by_window[idx].push(tab_id);
            }
            Some(_) => {
                self.user.ov_tabs_by_window[0].push(tab_id);
            }
            None => {
                if self.user.ov_tabs_by_window.len() < 20 {
                    self.user.ov_tabs_by_window.push(vec![tab_id]);
                } else {
                    self.user.ov_tabs_by_window[0].push(tab_id);
                }
            }
        }
        self.sync_overview_windows();
    }

    /// 将全部总览标签各拆为一个独立总览窗口并在画布自动铺排。
    pub fn split_all_tabs_to_individual_windows(&mut self) {
        if self.user.ov_tabs.is_empty() {
            return;
        }
        let mut sorted = self.user.ov_tabs.clone();
        sorted.sort_by_key(|t| t.tab_id);
        self.user.ov_tabs_by_window = sorted.into_iter().take(20).map(|t| vec![t.tab_id]).collect();
        self.sync_overview_windows();
        self.tile_overview_windows_on_canvas(0);
    }

    /// 将全部独立总览窗口合并回主总览窗（`overview`）。
    pub fn merge_all_overview_windows_to_main(&mut self) {
        let mut ids: Vec<i64> = self.user.ov_tabs.iter().map(|t| t.tab_id).collect();
        ids.sort_unstable();
        self.user.ov_tabs_by_window = if ids.is_empty() {
            Vec::new()
        } else {
            vec![ids]
        };
        self.sync_overview_windows();
    }

    /// 新增总览标签（遵守 EVE 最多 20 个标签的上限）；`in_new_window` 为真时自动拆为独立窗口。
    pub fn add_overview_tab(
        &mut self,
        name: String,
        preset_name: String,
        bracket_preset: String,
        in_new_window: bool,
    ) -> Result<i64, String> {
        if self.user.ov_tabs.len() >= 20 {
            return Err("EVE 最多支持 20 个总览标签页".to_owned());
        }
        let used: HashSet<i64> = self.user.ov_tabs.iter().map(|t| t.tab_id).collect();
        let next_id = (0..20)
            .find(|id| !used.contains(id))
            .ok_or_else(|| "无可用总览标签槽位".to_owned())?;
        self.user.ov_tabs.push(OverviewTabModel {
            tab_id: next_id,
            index: format!("int:{next_id}"),
            name,
            overview_preset: preset_name,
            bracket_preset,
        });
        self.user.ov_tabs.sort_by_key(|t| t.tab_id);
        if self.user.ov_tabs_by_window.is_empty()
            || (in_new_window && self.user.ov_tabs_by_window.len() < 20)
        {
            self.user.ov_tabs_by_window.push(vec![next_id]);
        } else {
            self.user.ov_tabs_by_window[0].push(next_id);
        }
        self.sync_overview_windows();
        Ok(next_id)
    }

    /// 删除指定总览标签（至少保留 1 个标签）。
    pub fn remove_overview_tab(&mut self, tab_id: i64) -> bool {
        if self.user.ov_tabs.len() <= 1 {
            return false;
        }
        let before = self.user.ov_tabs.len();
        self.user.ov_tabs.retain(|t| t.tab_id != tab_id);
        if self.user.ov_tabs.len() == before {
            return false;
        }
        for b in &mut self.user.ov_tabs_by_window {
            b.retain(|&id| id != tab_id);
        }
        self.sync_overview_windows();
        true
    }

    /// 在画布右侧安全区将全部启用中的多总览窗口按列 0px 紧凑铺排（`requested_cols == 0` 自动选列数）。
    pub fn tile_overview_windows_on_canvas(&mut self, requested_cols: usize) {
        let active_count = self.user.ov_tabs_by_window.len().max(1);
        let ids: Vec<String> = (0..active_count)
            .map(overview_window_id)
            .filter(|id| self.windows.iter().any(|w| &w.window_id == id))
            .collect();
        let n = ids.len();
        if n == 0 {
            return;
        }
        let cols = if requested_cols > 0 {
            requested_cols.clamp(1, 5).min(n)
        } else {
            match n {
                1..=2 => 1,
                3..=6 => 2,
                7..=12 => 3,
                _ => 4,
            }
        };
        let rows = n.div_ceil(cols);
        let right_edge = self.desktop_w - 6;
        let top_right_y = 190_i64; // 避开右上角 selecteditemview
        let other_col_y = 16_i64;
        let bottom_margin = if cols >= 3 { 196_i64 } else { 16_i64 }; // 多列时避开底部船体 HUD

        let col_w = match cols {
            1 => 420_i64,
            2 => 330_i64,
            3 => 280_i64,
            _ => 240_i64,
        }
        .max(220);

        for (i, win_id) in ids.iter().enumerate() {
            let col = i / rows; // 第 0 列靠最右，依次向左展开
            let row = i % rows;
            let items_in_col = (n - col * rows).min(rows) as i64;
            let col_top = if col == 0 { top_right_y } else { other_col_y };
            let col_bottom = self.desktop_h - bottom_margin;
            let avail_h = (col_bottom - col_top).max(items_in_col * 140);
            let h = (avail_h / items_in_col).max(140);
            let x = (right_edge - (col as i64 + 1) * col_w).max(self.neocom_width + 4);
            let y = col_top + row as i64 * h;

            if let Some(w) = self.windows.iter_mut().find(|w| &w.window_id == win_id) {
                w.eve_x = x;
                w.eve_y = y;
                w.eve_w = col_w;
                w.eve_h = h;
                w.open = true;
                w.minimized = false;
                w.preview_on_canvas = true;
            }
        }
    }

    /// 套用「大团战 10 窗专盯目标」多总览预设模板（保留用户原有全部自定义预设），并在画布按 3 列铺排。
    pub fn apply_fleet_warfare_multi_overview_template(&mut self) {
        type FleetOvTpl<'a> = (&'a str, &'a str, &'a [i64], &'a [i64], &'a [i64]);
        let templates: &[FleetOvTpl<'_>] = &[
            (
                "旗舰超旗",
                "会战·旗舰超旗",
                &[30, 485, 513, 547, 659, 883, 902, 1538, 1972, 4594],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "敌方主力",
                "会战·敌方主力",
                &[26, 27, 324, 358, 381, 419, 420, 540, 834, 898, 900, 963, 1201, 1305],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "敌方后勤",
                "会战·敌方后勤",
                &[832, 1527, 1538],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "电子侦察",
                "会战·电子战侦察",
                &[830, 833, 893, 906, 1534],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "轻拦重拦",
                "会战·轻拦重拦",
                &[361, 541, 894, 1249, 1275],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "截击反跳",
                "会战·截击反跳",
                &[25, 237, 831],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "己方舰队",
                "会战·己方舰队",
                &[
                    25, 26, 27, 29, 30, 237, 324, 358, 381, 419, 420, 485, 540, 541, 547, 659,
                    830, 831, 832, 833, 834, 893, 894, 898, 900, 906, 963, 1201, 1305, 1527,
                    1534, 1538, 4594,
                ],
                &[],
                &[11],
            ),
            (
                "无人铁骑",
                "会战·无人机铁骑",
                &[100, 101, 299, 544, 545, 549, 639, 640, 641, 1159, 1537, 1652, 1653],
                &[11, 12, 13, 14, 15, 45, 52],
                &[],
            ),
            (
                "航行跳灯",
                "会战·航行跳灯",
                &[6, 7, 8, 9, 10, 15, 366, 988, 1023, 1276, 1404, 1406, 1408, 1548, 1657],
                &[],
                &[],
            ),
            (
                "逃跑救蛋",
                "会战·逃跑救蛋",
                &[6, 7, 8, 9, 10, 15, 988, 1023, 1548, 1657],
                &[],
                &[],
            ),
        ];

        let mut new_tabs = Vec::with_capacity(templates.len());
        let mut new_buckets = Vec::with_capacity(templates.len());
        for (idx, &(tab_name, preset_name, groups, filt, show)) in templates.iter().enumerate() {
            let mut g_vec = groups.to_vec();
            g_vec.sort_unstable();
            let model = OverviewPresetModel {
                name: preset_name.to_owned(),
                groups: g_vec,
                filtered_states: filt.to_vec(),
                always_shown_states: show.to_vec(),
            };
            if let Some(existing) = self.user.ov_presets.iter_mut().find(|p| p.name == preset_name) {
                *existing = model;
            } else {
                self.user.ov_presets.push(model);
            }
            new_tabs.push(OverviewTabModel {
                tab_id: idx as i64,
                index: format!("int:{idx}"),
                name: tab_name.to_owned(),
                overview_preset: preset_name.to_owned(),
                bracket_preset: "_BracketFilterShowAll".to_owned(),
            });
            new_buckets.push(vec![idx as i64]);
        }
        self.user.ov_tabs = new_tabs;
        self.user.ov_tabs_by_window = new_buckets;
        self.sync_overview_windows();
        self.tile_overview_windows_on_canvas(3);
    }
}

fn curated_template_windows() -> Vec<SimWindow> {
    vec![
        SimWindow {
            window_id: "selecteditemview".to_owned(),
            label_zh: "选中目标".to_owned(),
            category: "总览".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "右上角快捷操作栏（跃迁/环绕/锁定/接近）".to_owned(),
            eve_x: 1476,
            eve_y: 16,
            eve_w: 566,
            eve_h: 174,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "overview".to_owned(),
            label_zh: "总览".to_owned(),
            category: "总览".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "太空物体与敌我舰船主列表".to_owned(),
            eve_x: 1476,
            eve_y: 190,
            eve_w: 566,
            eve_h: 700,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "droneview".to_owned(),
            label_zh: "无人机".to_owned(),
            category: "总览".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "无人机释放、攻击、召回控制窗".to_owned(),
            eve_x: 1476,
            eve_y: 890,
            eve_w: 320,
            eve_h: 298,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "lobbyWnd".to_owned(),
            label_zh: "空间站面板".to_owned(),
            category: "空间站".to_owned(),
            visibility: SimWindowVisibility::StationOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "停靠空间站/建筑后的右侧服务与离站面板".to_owned(),
            eve_x: 1476,
            eve_y: 16,
            eve_w: 566,
            eve_h: 1172,
            open: true,
            minimized: false,
            light_bg: true,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "locations".to_owned(),
            label_zh: "地点 / 搜索".to_owned(),
            category: "导航".to_owned(),
            visibility: SimWindowVisibility::Always,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "个人/军团/虫洞坐标与星系搜索窗".to_owned(),
            eve_x: 1042,
            eve_y: 16,
            eve_w: 434,
            eve_h: 340,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "directionalScannerWindow".to_owned(),
            label_zh: "定向扫描器".to_owned(),
            category: "扫描".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "D-Scan 近程防抓/探敌扫描窗".to_owned(),
            eve_x: 652,
            eve_y: 16,
            eve_w: 390,
            eve_h: 340,
            open: true,
            minimized: false,
            light_bg: true,
            compact: false,
            locked: false,
            stack_id: Some("777".to_owned()),
        },
        SimWindow {
            window_id: "probeScannerWindow".to_owned(),
            label_zh: "探针扫描器".to_owned(),
            category: "扫描".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "宇宙信号、异常空间与虫洞探针扫描窗".to_owned(),
            eve_x: 652,
            eve_y: 16,
            eve_w: 390,
            eve_h: 340,
            open: true,
            minimized: false,
            light_bg: true,
            compact: false,
            locked: false,
            stack_id: Some("777".to_owned()),
        },
        SimWindow {
            window_id: "chatchannel_local".to_owned(),
            label_zh: "本地频道".to_owned(),
            category: "聊天".to_owned(),
            visibility: SimWindowVisibility::Always,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "当前星系本地人员监控频道".to_owned(),
            eve_x: 272,
            eve_y: 16,
            eve_w: 380,
            eve_h: 340,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "InventorySpace".to_owned(),
            label_zh: "太空仓库 / 货舱".to_owned(),
            category: "物品".to_owned(),
            visibility: SimWindowVisibility::SpaceOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "太空中的舰船货舱、无人机舱与残骸拾取".to_owned(),
            eve_x: 45,
            eve_y: 480,
            eve_w: 480,
            eve_h: 344,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "InventoryStructure".to_owned(),
            label_zh: "建筑仓库".to_owned(),
            category: "物品".to_owned(),
            visibility: SimWindowVisibility::StationOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "停靠昇威建筑时的机库与仓库主窗口".to_owned(),
            eve_x: 45,
            eve_y: 480,
            eve_w: 480,
            eve_h: 344,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "ChatWindowStack".to_owned(),
            label_zh: "多频道聊天夹".to_owned(),
            category: "聊天".to_owned(),
            visibility: SimWindowVisibility::Always,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "收纳军团/联盟/预警等频道的组合标签夹".to_owned(),
            eve_x: 45,
            eve_y: 824,
            eve_w: 480,
            eve_h: 364,
            open: true,
            minimized: false,
            light_bg: true,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "fleetwindow".to_owned(),
            label_zh: "舰队窗口".to_owned(),
            category: "舰队".to_owned(),
            visibility: SimWindowVisibility::FleetOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "舰队编队、广播与跳桥历史".to_owned(),
            eve_x: 525,
            eve_y: 362,
            eve_w: 340,
            eve_h: 336,
            open: true,
            minimized: false,
            light_bg: true,
            compact: false,
            locked: false,
            stack_id: None,
        },
        SimWindow {
            window_id: "watchlistpanel".to_owned(),
            label_zh: "关注列表".to_owned(),
            category: "舰队".to_owned(),
            visibility: SimWindowVisibility::FleetOnly,
            tier: SimWindowTier::Core,
            preview_on_canvas: true,
            desc_zh: "后勤/指挥盯防队友血量的关注窗".to_owned(),
            eve_x: 865,
            eve_y: 362,
            eve_w: 240,
            eve_h: 240,
            open: true,
            minimized: false,
            light_bg: false,
            compact: false,
            locked: false,
            stack_id: None,
        },
    ]
}

struct WindowCatalogSpec {
    label_zh: &'static str,
    category: &'static str,
    visibility: SimWindowVisibility,
    tier: SimWindowTier,
    desc_zh: &'static str,
}

fn lookup_window_spec(win_id: &str) -> Option<WindowCatalogSpec> {
    use SimWindowTier::{Core, OnDemand};
    use SimWindowVisibility::{Always, FleetOnly, SpaceOnly, StationOnly};

    let (label_zh, category, visibility, tier, desc_zh) = match win_id {
        // 13 个常驻核心窗 (Core)
        "selecteditemview" => ("选中目标", "总览", SpaceOnly, Core, "右上角快捷操作栏（跃迁/环绕/锁定/接近）"),
        "overview" => ("总览", "总览", SpaceOnly, Core, "太空物体与敌我舰船主列表"),
        "droneview" => ("无人机", "总览", SpaceOnly, Core, "无人机释放、攻击、召回控制窗"),
        "lobbyWnd" => ("空间站面板", "空间站", StationOnly, Core, "停靠空间站/建筑后的右侧服务与离站面板"),
        "locations" => ("地点 / 搜索", "导航", Always, Core, "个人/军团/虫洞坐标与星系搜索窗"),
        "directionalScannerWindow" => ("定向扫描器", "扫描", SpaceOnly, Core, "D-Scan 近程防抓/探敌扫描窗"),
        "probeScannerWindow" => ("探针扫描器", "扫描", SpaceOnly, Core, "宇宙信号、异常空间与虫洞探针扫描窗"),
        "chatchannel_local" => ("本地频道", "聊天", Always, Core, "当前星系本地人员监控频道"),
        "InventorySpace" => ("太空仓库 / 货舱", "物品", SpaceOnly, Core, "太空中的舰船货舱、无人机舱与残骸拾取"),
        "InventoryStructure" => ("建筑仓库", "物品", StationOnly, Core, "停靠昇威建筑时的机库与仓库主窗口"),
        "ChatWindowStack" => ("多频道聊天夹", "聊天", Always, Core, "收纳军团/联盟/预警等频道的组合标签夹"),
        "fleetwindow" => ("舰队窗口", "舰队", FleetOnly, Core, "舰队编队、广播与跳桥历史"),
        "watchlistpanel" => ("关注列表", "舰队", FleetOnly, Core, "后勤/指挥盯防队友血量的关注窗"),

        // 39 个按需临时功能窗 (OnDemand)
        // 物品
        "InventoryStation" => ("空间站仓库 (NPC站)", "物品", StationOnly, OnDemand, "停靠 NPC 空间站时的仓库与机库窗"),
        "ActiveShipCargo" => ("独立舰船货舱", "物品", Always, OnDemand, "单独分离出来的当前舰船主货舱窗口"),
        "ActiveShipDroneBay" => ("独立无人机挂舱", "物品", Always, OnDemand, "单独分离出来的无人机挂舱窗口"),
        "InventoryPrimary" => ("主仓库", "物品", Always, OnDemand, "通用主仓库视图窗口"),
        "StationItems" => ("空间站物品机库", "物品", StationOnly, OnDemand, "独立打开的空间站物品机库视图"),
        // 商业交易
        "market" => ("市场", "商业交易", Always, OnDemand, "星域市场买卖单与价格历史窗口"),
        "RegionalMarket" => ("区域市场", "商业交易", Always, OnDemand, "区域市场商品浏览与快速检索"),
        "MultiBuy" => ("批量购买", "商业交易", Always, OnDemand, "一次性批量下单采购列表窗口"),
        "walletWindow" => ("钱包", "商业交易", Always, OnDemand, "ISK 余额、收支记录与 PLEX 市场"),
        "contracts" => ("合同", "商业交易", Always, OnDemand, "搜索、接收与管理物品/快递合同"),
        "tradeWnd" => ("交易窗口", "商业交易", Always, OnDemand, "与玩家面对面交易物品与 ISK"),
        "lpstore" => ("LP 忠诚点商店", "商业交易", StationOnly, OnDemand, "兑换军团忠诚点奖励物品"),
        // 舰船装配
        "fittingWnd" => ("装配窗口", "舰船装配", Always, OnDemand, "当前舰船装配、模拟与属性面板"),
        "multiFitWnd" => ("批量装配", "舰船装配", StationOnly, OnDemand, "为多艘同型舰船一键套用装配方案"),
        "FittingManagement" => ("装配管理", "舰船装配", Always, OnDemand, "浏览、导入与分类管理保存的装配方案"),
        "ShipTree" => ("舰船树", "舰船装配", Always, OnDemand, "各族舰船科技树与精通等级预览"),
        "compareTool" => ("属性对比", "舰船装配", Always, OnDemand, "横向对比多种装备或舰船的参数"),
        // 工业资产
        "industryWnd" => ("工业制造", "工业资产", Always, OnDemand, "蓝图制造、研究、发明与反应作业"),
        "assets" => ("个人资产", "工业资产", Always, OnDemand, "跨星系资产清单、估值与检索"),
        "StructureBrowser" => ("建筑浏览器", "工业资产", Always, OnDemand, "查找附近可用的玩家建筑与服务费率"),
        // 角色社交
        "SkillPlanner" => ("技能规划", "角色社交", Always, OnDemand, "技能队列、训练计划与技能树"),
        "charactersheet" => ("人物表单", "角色社交", Always, OnDemand, "角色属性、植入体、声望与战斗记录"),
        "corporation" => ("军团", "角色社交", Always, OnDemand, "军团成员、架构、招募与财务面板"),
        "mail" => ("邮件", "角色社交", Always, OnDemand, "EVE 站内邮件与联盟/军团群发邮件"),
        "calendar" => ("日历", "角色社交", Always, OnDemand, "军团集结、活动提醒与日程表"),
        "clone_state_window" => ("克隆状态", "角色社交", Always, OnDemand, "欧米茄/阿尔法状态与技能说明"),
        // 探索任务
        "AgencyWndNew" => ("星际代理处", "探索任务", Always, OnDemand, "任务代理人、探索、深渊与活动入口"),
        "job_board" => ("机遇 / 任务", "探索任务", Always, OnDemand, "日常机遇目标与当前追踪任务"),
        "careerPortal" => ("AIR 职业计划", "探索任务", Always, OnDemand, "四大职业路线里程碑与奖励"),
        "ProjectDiscovery" => ("探索计划", "探索任务", Always, OnDemand, "科研标注小游戏窗口"),
        // 星图工具
        "primary_map_panel" => ("星图", "星图工具", Always, OnDemand, "3D 宇宙星图与导航路线规划"),
        "solar_system_map_panel" => ("星系图", "星图工具", Always, OnDemand, "星系内探针定位与定向扫描球体"),
        "notepad" => ("记事本", "星图工具", Always, OnDemand, "游戏内备忘录与常用链接笔记"),
        "fpsMonitor2" => ("帧率监控", "星图工具", Always, OnDemand, "实时 FPS 与帧时间小监控面板"),
        "calculator" => ("计算器", "星图工具", Always, OnDemand, "游戏内简易数值计算器"),
        "help" => ("帮助窗口", "星图工具", Always, OnDemand, "快捷键帮助、客服工单与教程入口"),
        // 常用弹窗
        "infowindow" => ("信息详情", "常用弹窗", Always, OnDemand, "查看角色、舰船、星系与物品详情弹窗"),
        "shipInfoWindow" => ("舰船信息", "常用弹窗", Always, OnDemand, "查看舰船属性、加成与外观信息弹窗"),
        "KillReportWnd" => ("击毁报告 (KM)", "常用弹窗", Always, OnDemand, "展示击毁与损失明细的战报窗口"),

        _ => return None,
    };

    Some(WindowCatalogSpec {
        label_zh,
        category,
        visibility,
        tier,
        desc_zh,
    })
}

fn strip_key_prefix(key: &str) -> &str {
    key.strip_prefix("bytes:")
        .or_else(|| key.strip_prefix("utf8:"))
        .unwrap_or(key)
}

fn find_key_variant(map: &Map<String, JsonValue>, name: &str) -> String {
    for prefix in ["bytes:", "utf8:", ""] {
        let candidate = format!("{prefix}{name}");
        if map.contains_key(&candidate) {
            return candidate;
        }
    }
    if name.is_ascii() {
        format!("bytes:{name}")
    } else {
        format!("utf8:{name}")
    }
}

fn unwrap_tuple_val(v: &JsonValue) -> &JsonValue {
    if let Some(arr) = v.get("tuple").and_then(JsonValue::as_array)
        && arr.len() == 2
        && arr[0].as_str().is_some_and(|s| s.starts_with("long:"))
    {
        return &arr[1];
    }
    v
}

fn find_section<'a>(root: &'a Map<String, JsonValue>, name: &str) -> Option<&'a Map<String, JsonValue>> {
    for prefix in ["bytes:", "utf8:", ""] {
        let key = format!("{prefix}{name}");
        if let Some(m) = root.get(&key).and_then(JsonValue::as_object) {
            return Some(m);
        }
    }
    None
}

fn find_unwrapped<'a>(section: &'a Map<String, JsonValue>, name: &str) -> Option<&'a JsonValue> {
    for prefix in ["bytes:", "utf8:", ""] {
        let key = format!("{prefix}{name}");
        if let Some(v) = section.get(&key) {
            return Some(unwrap_tuple_val(v));
        }
    }
    None
}

fn as_bool_loose(v: &JsonValue) -> Option<bool> {
    match v {
        JsonValue::Bool(b) => Some(*b),
        JsonValue::Number(n) => n.as_i64().map(|x| x != 0),
        _ => None,
    }
}

fn read_bool_map(v: Option<&JsonValue>) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.and_then(JsonValue::as_object) {
        for (k, val) in obj {
            if let Some(b) = as_bool_loose(val) {
                out.insert(strip_key_prefix(k).to_owned(), b);
            }
        }
    }
    out
}

fn read_i64_vec(v: Option<&JsonValue>) -> Vec<i64> {
    v.and_then(JsonValue::as_array)
        .map(|arr| arr.iter().filter_map(JsonValue::as_i64).collect())
        .unwrap_or_default()
}

fn read_str_vec(v: Option<&JsonValue>) -> Vec<String> {
    v.and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(|s| strip_key_prefix(s).to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_floating_msg(v: Option<&JsonValue>) -> Option<FloatingMessageConfig> {
    let arr = v
        .and_then(|x| x.get("tuple").and_then(JsonValue::as_array).or_else(|| x.as_array()))?;
    if arr.len() < 4 {
        return None;
    }
    let font_size = arr[0].as_i64().unwrap_or(11).clamp(8, 28);
    let align_raw = arr[1].as_str().map(strip_key_prefix).unwrap_or("center");
    let align = match align_raw {
        "left" | "center" | "right" => align_raw.to_owned(),
        _ => "center".to_owned(),
    };
    let offset_x = arr[2]
        .as_i64()
        .or_else(|| arr[2].as_f64().map(|f| f.round() as i64))
        .unwrap_or(0);
    let pos_y = arr[3]
        .as_i64()
        .or_else(|| arr[3].as_f64().map(|f| f.round() as i64))
        .unwrap_or(520);
    Some(FloatingMessageConfig {
        font_size,
        align,
        offset_x,
        pos_y,
    })
}

/// 从本机角色 `.dat`、账号 `.dat` 和 `core_public__.yaml` 加载一体化模拟器文档。
pub fn load_studio_document(
    char_path: Option<&Path>,
    user_path: Option<&Path>,
    public_yaml_path: Option<&Path>,
) -> Result<EveStudioDocument, String> {
    let mut doc = EveStudioDocument {
        source_char_path: char_path.map(Path::to_path_buf),
        source_user_path: user_path.map(Path::to_path_buf),
        public_yaml_path: public_yaml_path.map(Path::to_path_buf),
        ..EveStudioDocument::default()
    };

    if let Some(yp) = public_yaml_path
        && yp.is_file()
    {
        doc.public = load_public_yaml(yp)?;
        doc.recompute_desktop();
    }

    let candidate_prefs = public_yaml_path
        .and_then(Path::parent)
        .or_else(|| char_path.and_then(Path::parent))
        .or_else(|| user_path.and_then(Path::parent))
        .map(|dir| dir.join("prefs.ini"));
    if let Some(pp) = candidate_prefs
        && pp.is_file()
    {
        doc.prefs = load_prefs_ini(&pp)?;
        doc.prefs_ini_path = Some(pp);
    }

    if let Some(cp) = char_path
        && cp.is_file()
    {
        let raw = decode_dat_json(cp)?;
        if let Some(root) = raw.as_object() {
            if let Some(ui) = find_section(root, "ui") {
                if let Some(nw) = find_unwrapped(ui, "neocomWidth").and_then(JsonValue::as_i64) {
                    doc.neocom_width = nw.clamp(32, 96);
                }
                if let Some(emb) = find_unwrapped(ui, "mapProbePanelEmbedded").and_then(as_bool_loose)
                {
                    doc.map_probe_embedded = emb;
                }
                if let Some(demb) = find_unwrapped(ui, "mapDirectionPanelEmbedded").and_then(as_bool_loose)
                {
                    doc.map_direction_embedded = demb;
                }
                if let Some(off) = find_unwrapped(ui, "shipuialignleftoffset").and_then(|v| {
                    v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))
                }) {
                    doc.ship_ui_left_offset = off.clamp(-600, 600);
                }
                if let Some(dm) = parse_floating_msg(find_unwrapped(ui, "damageMessages_config")) {
                    doc.damage_messages = dm;
                }
                if let Some(gm) = parse_floating_msg(find_unwrapped(ui, "generalMessages_config")) {
                    doc.general_messages = gm;
                }
                if let Some(blur) = find_unwrapped(ui, "enableWindowBlur").and_then(as_bool_loose) {
                    doc.enable_window_blur = blur;
                }
            if let Some(hm) = find_unwrapped(ui, "shipHudNew_healthDisplayMode") {
                    if let Some(s) = hm.as_str() {
                        doc.health_display_mode = match strip_key_prefix(s) {
                            "exact" | "numeric" | "absolute" => 1,
                            _ => 0,
                        };
                    } else if let Some(n) = hm.as_i64() {
                        doc.health_display_mode = n.clamp(0, 1);
                    }
                }
            }
            if let Some(notif) = find_section(root, "notifications")
                && let Some(arr) = find_unwrapped(notif, "notification_badge_offset")
                    .and_then(|v| v.get("tuple").and_then(JsonValue::as_array).or_else(|| v.as_array()))
                && arr.len() >= 2
                && let (Some(ox), Some(oy)) = (
                    arr[0].as_i64().or_else(|| arr[0].as_f64().map(|f| f.round() as i64)),
                    arr[1].as_i64().or_else(|| arr[1].as_f64().map(|f| f.round() as i64)),
                )
            {
                doc.notification_badge_offset = (ox.max(0), oy.max(0));
            }
            if let Some(win_sec) = find_section(root, "windows") {
                let open_map = read_bool_map(find_unwrapped(win_sec, "openWindows"));
                let min_map = read_bool_map(find_unwrapped(win_sec, "minimizedWindows"));
                let light_map = read_bool_map(find_unwrapped(win_sec, "isLightBackgroundWindows"));
                let compact_map = read_bool_map(find_unwrapped(win_sec, "compactWindows"));
                let locked_map = read_bool_map(find_unwrapped(win_sec, "lockedWindows"));
                let mut stack_map: BTreeMap<String, String> = BTreeMap::new();
                if let Some(obj) = find_unwrapped(win_sec, "stacksWindows").and_then(JsonValue::as_object) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            let sid = strip_key_prefix(s).to_owned();
                            if !sid.is_empty() {
                                stack_map.insert(strip_key_prefix(k).to_owned(), sid);
                            }
                        }
                    }
                }
                let pos_obj = find_unwrapped(win_sec, "windowSizesAndPositions_1")
                    .and_then(JsonValue::as_object);

                let mut seen_ids: HashSet<String> = HashSet::new();
                // 1. 更新核心受管窗口
                for win in &mut doc.windows {
                    seen_ids.insert(win.window_id.clone());
                    let stack_id = stack_map.get(&win.window_id).cloned();
                    let rect_entry = pos_obj
                        .and_then(|m| {
                            m.get(&find_key_variant(m, &win.window_id))
                                .or_else(|| {
                                    stack_id
                                        .as_ref()
                                        .and_then(|sid| m.get(&find_key_variant(m, sid)))
                                })
                        })
                        .and_then(|v| v.get("tuple"))
                        .and_then(JsonValue::as_array);
                    if let Some(arr) = rect_entry
                        && arr.len() >= 4
                    {
                        win.eve_x = arr[0].as_i64().unwrap_or(win.eve_x);
                        win.eve_y = arr[1].as_i64().unwrap_or(win.eve_y);
                        win.eve_w = arr[2].as_i64().unwrap_or(win.eve_w).max(80);
                        win.eve_h = arr[3].as_i64().unwrap_or(win.eve_h).max(60);
                        if public_yaml_path.is_none()
                            && let (Some(dw), Some(dh)) = (
                                arr.get(4).and_then(JsonValue::as_i64),
                                arr.get(5).and_then(JsonValue::as_i64),
                            )
                        {
                            doc.desktop_w = dw.max(800);
                            doc.desktop_h = dh.max(600);
                        }
                    }
                    if let Some(&o) = open_map.get(&win.window_id) {
                        win.open = o;
                    }
                    if let Some(&m) = min_map.get(&win.window_id) {
                        win.minimized = m;
                    }
                    if let Some(&l) = light_map.get(&win.window_id) {
                        win.light_bg = l;
                    }
                    if let Some(&c) = compact_map.get(&win.window_id) {
                        win.compact = c;
                    }
                    if let Some(&lk) = locked_map.get(&win.window_id) {
                        win.locked = lk;
                    }
                    // 若某个窗口归属纯数字单窗堆栈（如 110），保留在 stack_id 以便回写容器坐标
                    win.stack_id = stack_id;
                }

                // 2. 补充多总览分窗（overview_1..N）及白名单中的按需临时功能窗（彻底过滤一次性模态/垃圾弹窗）
                //    按需临时窗无论当前 EVE open 状态是 true 还是 false 都导入以便排版，但默认不上画布。
                let extra_ov_start = doc.windows.len();
                let mut extra_ov_wins = Vec::new();
                if let Some(m) = pos_obj {
                    for (raw_k, val) in m {
                        let id = strip_key_prefix(raw_k);
                        if seen_ids.contains(id) {
                            continue;
                        }
                        if let Some(ov_idx) = parse_extra_overview_index(id) {
                            let Some(arr) = val.get("tuple").and_then(JsonValue::as_array) else {
                                continue;
                            };
                            if arr.len() < 4 {
                                continue;
                            }
                            seen_ids.insert(id.to_owned());
                            let is_open = open_map.get(id).copied().unwrap_or(true);
                            extra_ov_wins.push((
                                ov_idx,
                                SimWindow {
                                    window_id: id.to_owned(),
                                    label_zh: format!("总览 #{}", ov_idx + 1),
                                    category: "总览".to_owned(),
                                    visibility: SimWindowVisibility::SpaceOnly,
                                    tier: SimWindowTier::Core,
                                    preview_on_canvas: is_open,
                                    desc_zh: "大团战/多总览独立分窗（与 tabsByWindowInstanceID 对应）".to_owned(),
                                    eve_x: arr[0].as_i64().unwrap_or(1476),
                                    eve_y: arr[1].as_i64().unwrap_or(850),
                                    eve_w: arr[2].as_i64().unwrap_or(420).max(160),
                                    eve_h: arr[3].as_i64().unwrap_or(280).max(100),
                                    open: is_open,
                                    minimized: min_map.get(id).copied().unwrap_or(false),
                                    light_bg: light_map.get(id).copied().unwrap_or(true),
                                    compact: compact_map.get(id).copied().unwrap_or(false),
                                    locked: locked_map.get(id).copied().unwrap_or(false),
                                    stack_id: stack_map.get(id).cloned(),
                                },
                            ));
                            continue;
                        }
                        let Some(spec) = lookup_window_spec(id) else {
                            continue;
                        };
                        if spec.tier != SimWindowTier::OnDemand {
                            continue;
                        }
                        let Some(arr) = val.get("tuple").and_then(JsonValue::as_array) else {
                            continue;
                        };
                        if arr.len() < 4 {
                            continue;
                        }
                        seen_ids.insert(id.to_owned());
                        doc.windows.push(SimWindow {
                            window_id: id.to_owned(),
                            label_zh: spec.label_zh.to_owned(),
                            category: spec.category.to_owned(),
                            visibility: spec.visibility,
                            tier: SimWindowTier::OnDemand,
                            preview_on_canvas: false,
                            desc_zh: spec.desc_zh.to_owned(),
                            eve_x: arr[0].as_i64().unwrap_or(100),
                            eve_y: arr[1].as_i64().unwrap_or(100),
                            eve_w: arr[2].as_i64().unwrap_or(320).max(80),
                            eve_h: arr[3].as_i64().unwrap_or(240).max(60),
                            open: open_map.get(id).copied().unwrap_or(false),
                            minimized: min_map.get(id).copied().unwrap_or(false),
                            light_bg: light_map.get(id).copied().unwrap_or(false),
                            compact: compact_map.get(id).copied().unwrap_or(false),
                            locked: locked_map.get(id).copied().unwrap_or(false),
                            stack_id: stack_map.get(id).cloned(),
                        });
                    }
                }
                doc.windows[extra_ov_start..].sort_by(|a, b| {
                    a.category
                        .cmp(&b.category)
                        .then_with(|| a.label_zh.cmp(&b.label_zh))
                });
                extra_ov_wins.sort_by_key(|(idx, _)| *idx);
                if !extra_ov_wins.is_empty() {
                    let insert_at = doc
                        .windows
                        .iter()
                        .position(|w| w.window_id == "overview")
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    for (offset, (_, win)) in extra_ov_wins.into_iter().enumerate() {
                        doc.windows.insert(insert_at + offset, win);
                    }
                }
            }
        }
    }

    if let Some(up) = user_path
        && up.is_file()
    {
        let raw = decode_dat_json(up)?;
        if let Some(root) = raw.as_object() {
            if let Some(ui) = find_section(root, "ui") {
                if let Some(b) = find_unwrapped(ui, "missilesEnabled").and_then(as_bool_loose) {
                    doc.user.fx_missiles = b;
                }
                if let Some(b) = find_unwrapped(ui, "turretsEnabled").and_then(as_bool_loose) {
                    doc.user.fx_turrets = b;
                }
                if let Some(b) = find_unwrapped(ui, "effectsEnabled").and_then(as_bool_loose) {
                    doc.user.fx_effects = b;
                }
                if let Some(b) = find_unwrapped(ui, "explosionEffectsEnabled").and_then(as_bool_loose) {
                    doc.user.fx_explosions = b;
                }
                if let Some(b) = find_unwrapped(ui, "trailsEnabled").and_then(as_bool_loose) {
                    doc.user.fx_trails = b;
                }
                if let Some(b) = find_unwrapped(ui, "cameraBobbingEnabled").and_then(as_bool_loose) {
                    doc.user.cam_bobbing = b;
                }
                if let Some(b) = find_unwrapped(ui, "cameraShakeEnabled").and_then(as_bool_loose) {
                    doc.user.cam_shake = b;
                }
                if let Some(b) = find_unwrapped(ui, "UI_ASTEROID_FOG").and_then(as_bool_loose) {
                    doc.user.asteroid_fog = b;
                }
                if let Some(b) = find_unwrapped(ui, "UI_ASTEROID_GODRAYS").and_then(as_bool_loose) {
                    doc.user.asteroid_godrays = b;
                }
                if let Some(b) = find_unwrapped(ui, "UI_ASTEROID_ATMOSPHERICS").and_then(as_bool_loose) {
                    doc.user.asteroid_atmospherics = b;
                }
                if let Some(b) = find_unwrapped(ui, "lockModules").and_then(as_bool_loose) {
                    doc.user.lock_modules = b;
                }
                if let Some(b) = find_unwrapped(ui, "shipHudNew_hideEmptySlots").and_then(as_bool_loose) {
                    doc.user.hide_empty_slots = b;
                }
                if let Some(b) = find_unwrapped(ui, "shipuialigntop").and_then(as_bool_loose) {
                    doc.user.ship_ui_align_top = b;
                }
                if let Some(b) = find_unwrapped(ui, "showModuleHairlines").and_then(as_bool_loose) {
                    doc.user.show_module_hairlines = b;
                }
                if let Some(b) = find_unwrapped(ui, "droneModelsEnabled").and_then(as_bool_loose) {
                    doc.user.drone_models_enabled = b;
                }
                if let Some(b) = find_unwrapped(ui, "cameraDynamicMovement").and_then(as_bool_loose) {
                    doc.user.cam_dynamic_movement = b;
                }
                if let Some(b) = find_unwrapped(ui, "cameraInvertY").and_then(as_bool_loose) {
                    doc.user.cam_invert_y = b;
                }
                if let Some(b) = find_unwrapped(ui, "invertCameraZoom").and_then(as_bool_loose) {
                    doc.user.cam_invert_zoom = b;
                }
                if let Some(v) = find_unwrapped(ui, "cameraOffset").and_then(JsonValue::as_f64) {
                    doc.user.cam_offset = v.clamp(-0.5, 0.5);
                }
                if let Some(b) = find_unwrapped(ui, "offsetUIwithCamera").and_then(as_bool_loose) {
                    doc.user.offset_ui_with_camera = b;
                }
                if let Some(b) = find_unwrapped(ui, "chatCondensedUserList_local").and_then(as_bool_loose) {
                    doc.user.chat_condensed_local = b;
                }
                if let Some(b) = find_unwrapped(ui, "useSmallColorTags").and_then(as_bool_loose) {
                    doc.user.use_small_color_tags = b;
                }
                if let Some(b) = find_unwrapped(ui, "ContainerAutoSize").and_then(as_bool_loose) {
                    doc.user.container_auto_size = b;
                }
                if let Some(s) = find_unwrapped(ui, "defaultDockingView").and_then(JsonValue::as_str) {
                    let clean = strip_key_prefix(s);
                    if matches!(clean, "hangar" | "station") {
                        doc.user.default_docking_view = clean.to_owned();
                    }
                }
                if let Some(v) = find_unwrapped(ui, "cameraInertia").and_then(JsonValue::as_f64) {
                    doc.user.cam_inertia = v.clamp(0.0, 1.0);
                }
                if let Some(v) = find_unwrapped(ui, "cameraSensitivity").and_then(JsonValue::as_f64) {
                    doc.user.cam_sensitivity = v.clamp(0.0, 1.0);
                }
                if let Some(b) = find_unwrapped(ui, "advancedCamera").and_then(as_bool_loose) {
                    doc.user.cam_advanced = b;
                }
                if let Some(arr) = find_unwrapped(ui, "targetOrigin")
                    .and_then(|v| v.get("tuple").and_then(JsonValue::as_array).or_else(|| v.as_array()))
                    && arr.len() >= 2
                    && let (Some(tx), Some(ty)) = (arr[0].as_f64(), arr[1].as_f64())
                {
                    doc.user.target_origin = (tx.clamp(0.02, 0.98), ty.clamp(0.02, 0.98));
                }
            }

            if let Some(sup) = find_section(root, "suppress") {
                for (k, v) in sup {
                    let clean_k = strip_key_prefix(k).to_owned();
                    if let Some(b) = as_bool_loose(unwrap_tuple_val(v)) {
                        doc.user.suppress_flags.insert(clean_k, b);
                    }
                }
            }

            if let Some(ov) = find_section(root, "overview") {
                if let Some(b) = find_unwrapped(ov, "targetCrosshair").and_then(as_bool_loose) {
                    doc.user.ov_target_crosshair = b;
                }
                if let Some(b) = find_unwrapped(ov, "hideCorpTicker").and_then(as_bool_loose) {
                    doc.user.ov_hide_corp_ticker = b;
                }
                if let Some(b) = find_unwrapped(ov, "useSmallText").and_then(as_bool_loose) {
                    doc.user.ov_use_small_text = b;
                }
                if let Some(b) = find_unwrapped(ov, "overviewBroadcastsToTop").and_then(as_bool_loose) {
                    doc.user.ov_broadcasts_to_top = b;
                }
                if let Some(b) = find_unwrapped(ov, "viewTactical").and_then(as_bool_loose) {
                    doc.user.ov_view_tactical = b;
                }
                if let Some(b) = find_unwrapped(ov, "showInTargetRange").and_then(as_bool_loose) {
                    doc.user.ov_show_in_target_range = b;
                }
                if let Some(b) = find_unwrapped(ov, "showBiggestDamageDealers").and_then(as_bool_loose) {
                    doc.user.ov_show_biggest_damage = b;
                }
                let cols = read_str_vec(find_unwrapped(ov, "overviewColumns"));
                if !cols.is_empty() {
                    doc.user.ov_columns = cols;
                }
                let col_ord = read_str_vec(find_unwrapped(ov, "overviewColumnOrder"));
                if !col_ord.is_empty() {
                    doc.user.ov_column_order = col_ord;
                }
                if let Some(presets) = find_unwrapped(ov, "overviewProfilePresets").and_then(JsonValue::as_object) {
                    let mut list = Vec::with_capacity(presets.len());
                    for (raw_name, val) in presets {
                        let Some(obj) = val.as_object() else {
                            continue;
                        };
                        let name = strip_key_prefix(raw_name).to_owned();
                        let groups = read_i64_vec(find_unwrapped(obj, "groups"));
                        let filtered_states = read_i64_vec(find_unwrapped(obj, "filteredStates"));
                        let always_shown_states = read_i64_vec(find_unwrapped(obj, "alwaysShownStates"));
                        list.push(OverviewPresetModel {
                            name,
                            groups,
                            filtered_states,
                            always_shown_states,
                        });
                    }
                    list.sort_by(|a, b| a.name.cmp(&b.name));
                    doc.user.ov_presets = list;
                }
                if let Some(tabs) = find_unwrapped(ov, "tabsettings_new").and_then(JsonValue::as_object) {
                    let mut tlist = Vec::new();
                    for (k, val) in tabs {
                        if let Some(obj) = val.as_object() {
                            let tab_id = k
                                .strip_prefix("int:")
                                .unwrap_or_else(|| strip_key_prefix(k))
                                .parse::<i64>()
                                .unwrap_or(tlist.len() as i64);
                            let name = find_unwrapped(obj, "name")
                                .and_then(JsonValue::as_str)
                                .map(|s| strip_key_prefix(s).to_owned())
                                .unwrap_or_else(|| strip_key_prefix(k).to_owned());
                            let ovp = find_unwrapped(obj, "overview")
                                .and_then(JsonValue::as_str)
                                .map(|s| strip_key_prefix(s).to_owned())
                                .unwrap_or_default();
                            let brp = find_unwrapped(obj, "bracket")
                                .and_then(JsonValue::as_str)
                                .map(|s| strip_key_prefix(s).to_owned())
                                .unwrap_or_default();
                            tlist.push(OverviewTabModel {
                                tab_id,
                                index: strip_key_prefix(k).to_owned(),
                                name,
                                overview_preset: ovp,
                                bracket_preset: brp,
                            });
                        }
                    }
                    tlist.sort_by_key(|t| t.tab_id);
                    doc.user.ov_tabs = tlist;
                }
                if let Some(buckets) =
                    find_unwrapped(ov, "tabsByWindowInstanceID").and_then(JsonValue::as_array)
                {
                    let parsed: Vec<Vec<i64>> = buckets
                        .iter()
                        .filter_map(|b| {
                            b.as_array()
                                .map(|arr| arr.iter().filter_map(JsonValue::as_i64).collect())
                        })
                        .collect();
                    if !parsed.is_empty() {
                        doc.user.ov_tabs_by_window = parsed;
                    }
                }
            }

            if let Some(cmd) = find_section(root, "cmd")
                && let Some(custom) = find_unwrapped(cmd, "customCmds").and_then(JsonValue::as_object)
            {
                for (k, v) in custom {
                    let key_name = strip_key_prefix(k).to_owned();
                    let vks: Vec<i64> = v
                        .get("tuple")
                        .and_then(JsonValue::as_array)
                        .or_else(|| v.as_array())
                        .map(|arr| arr.iter().filter_map(JsonValue::as_i64).collect())
                        .unwrap_or_default();
                    if !vks.is_empty() {
                        doc.user.custom_cmds.insert(key_name, vks);
                    }
                }
            }
        }
    }

    if !doc.user.ov_tabs.is_empty() {
        doc.sync_overview_windows();
    }

    Ok(doc)
}

/// 碰撞检测结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioCollision {
    /// 对象 A 名称。
    pub a_label: String,
    /// 对象 B 名称。
    pub b_label: String,
    /// 重叠面积（逻辑像素²）。
    pub overlap_area: i64,
}

fn overlap_area(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> i64 {
    let x1 = a.0.max(b.0);
    let y1 = a.1.max(b.1);
    let x2 = (a.0 + a.2).min(b.0 + b.2);
    let y2 = (a.1 + a.3).min(b.1 + b.3);
    if x2 > x1 && y2 > y1 {
        (x2 - x1) * (y2 - y1)
    } else {
        0
    }
}

/// 带标签的逻辑矩形 `(名称, (x, y, w, h))`。
pub type LogicalRectEntry = (String, (i64, i64, i64, i64));

/// 在指定场景下检测可见 EVE 窗口、HUD 安全避让区与 EXBuddy 浮窗之间的碰撞。
/// 同一标签夹（相同非空 `stack_id`）内的多个窗口视为刻意合并，不报碰撞。
pub fn detect_studio_collisions(
    doc: &EveStudioDocument,
    scene: SimSceneMode,
    exbuddy_logical_rects: &[LogicalRectEntry],
    include_hud: bool,
) -> Vec<StudioCollision> {
    let mut out = Vec::new();
    let vis_wins: Vec<&SimWindow> = doc
        .windows
        .iter()
        .filter(|w| w.tier == SimWindowTier::Core && w.is_shown_on_canvas(scene))
        .collect();

    // 1. EVE 窗口两两碰撞（跳过同一堆栈）
    for i in 0..vis_wins.len() {
        for j in (i + 1)..vis_wins.len() {
            let a = vis_wins[i];
            let b = vis_wins[j];
            if let (Some(sa), Some(sb)) = (&a.stack_id, &b.stack_id)
                && !sa.is_empty()
                && sa == sb
            {
                continue;
            }
            let area = overlap_area(
                (a.eve_x, a.eve_y, a.eve_w, a.eve_h),
                (b.eve_x, b.eve_y, b.eve_w, b.eve_h),
            );
            if area > 16 {
                out.push(StudioCollision {
                    a_label: a.label_zh.clone(),
                    b_label: b.label_zh.clone(),
                    overlap_area: area,
                });
            }
        }
    }

    // 2. HUD 参考安全区
    let mut hud_zones: Vec<(String, (i64, i64, i64, i64))> = Vec::new();
    if include_hud {
        hud_zones.push(("Neocom 侧边栏".to_owned(), (0, 0, doc.neocom_width, doc.desktop_h)));
        if !matches!(scene, SimSceneMode::Station) {
            hud_zones.push((
                "信息/活动栏".to_owned(),
                (doc.neocom_width, 0, 220, 470),
            ));
            let hud_w = (doc.desktop_w as f64 * 0.345).round() as i64;
            let hud_h = 192;
            let hud_x = ((doc.desktop_w as f64 * 0.367).round() as i64 + doc.ship_ui_left_offset)
                .clamp(doc.neocom_width, (doc.desktop_w - hud_w).max(0));
            hud_zones.push((
                "船体 HUD + 装备栏".to_owned(),
                (hud_x, (doc.desktop_h - hud_h).max(0), hud_w, hud_h),
            ));
        }
    }

    // 3. 窗口 vs HUD
    for w in &vis_wins {
        for (hname, hrect) in &hud_zones {
            let area = overlap_area((w.eve_x, w.eve_y, w.eve_w, w.eve_h), *hrect);
            if area > 200 {
                out.push(StudioCollision {
                    a_label: w.label_zh.clone(),
                    b_label: hname.clone(),
                    overlap_area: area,
                });
            }
        }
    }

    // 4. EXBuddy 浮窗 vs EVE 窗口 & HUD
    for (ename, erect) in exbuddy_logical_rects {
        for w in &vis_wins {
            let area = overlap_area(*erect, (w.eve_x, w.eve_y, w.eve_w, w.eve_h));
            if area > 16 {
                out.push(StudioCollision {
                    a_label: ename.clone(),
                    b_label: w.label_zh.clone(),
                    overlap_area: area,
                });
            }
        }
        for (hname, hrect) in &hud_zones {
            let area = overlap_area(*erect, *hrect);
            if area > 200 {
                out.push(StudioCollision {
                    a_label: ename.clone(),
                    b_label: hname.clone(),
                    overlap_area: area,
                });
            }
        }
    }

    out
}

/// 批量应用选项。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StudioApplyOptions {
    /// 目标角色 `core_char_*.dat` 列表。
    pub char_targets: Vec<PathBuf>,
    /// 目标账号 `core_user_*.dat` 列表。
    pub user_targets: Vec<PathBuf>,
    /// 是否写回 `core_public__.yaml`。
    pub apply_public_yaml: bool,
    /// 是否写回 `prefs.ini`（客户端语言与分隔符）。
    pub apply_prefs_ini: bool,
    /// 是否写入窗口布局与标签夹。
    pub apply_window_layout: bool,
    /// 是否自动收纳所有公共频道进 `ChatWindowStack`。
    pub apply_stack_public_chats: bool,
    /// 是否写入总览设置。
    pub apply_overview: bool,
    /// 是否写入战斗特效/镜头开关。
    pub apply_combat_fx: bool,
    /// 是否写入弹窗屏蔽开关。
    pub apply_suppress: bool,
    /// 是否将当前编辑器里的 EVE 游戏内快捷键写入目标账号 `cmd.customCmds`。
    pub apply_shortcuts: bool,
    /// 是否写入 HUD / 镜头 / 本地紧凑列表等操控与体验设置。
    pub apply_hud_camera_qol: bool,
    /// 是否从 `doc.source_user_path` 原样克隆自定义快捷键（当 `apply_shortcuts` 为 false 时生效）。
    pub clone_shortcuts_from_source: bool,
    /// 是否从 `doc.source_char_path` 原样克隆 Neocom 侧边栏按钮顺序（`ui.neocomButtonRawData`）。
    pub clone_neocom_from_source: bool,
    /// 是否从 `doc.source_char_path` 原样克隆战斗伤害消息设置（`ui.damageMessages_config`）。
    pub clone_damage_msg_from_source: bool,
    /// 是否从 `doc.source_char_path` 原样克隆左上角信息栏折叠状态（`ui.InfoPanelModes_*`）。
    pub clone_info_panels_from_source: bool,
}

/// 批量应用结果报告。
#[derive(Debug, Clone)]
pub struct StudioApplyReport {
    /// 自动快照备份目录名。
    pub backup_name: String,
    /// 成功更新的角色 `.dat` 数量。
    pub char_updated: usize,
    /// 成功更新的账号 `.dat` 数量。
    pub user_updated: usize,
    /// 是否成功更新 `core_public__.yaml`。
    pub public_updated: bool,
    /// 是否成功更新 `prefs.ini`。
    pub prefs_updated: bool,
    /// 跳过的条目及原因。
    pub skipped: Vec<String>,
}

fn get_or_create_tuple_dict<'a>(
    sec: &'a mut Map<String, JsonValue>,
    field: &str,
) -> Option<&'a mut Map<String, JsonValue>> {
    let key = find_key_variant(sec, field);
    if !sec.contains_key(&key) {
        sec.insert(
            key.clone(),
            json!({ "tuple": ["long:134429433263547062", {}] }),
        );
    }
    let entry = sec.get_mut(&key)?;
    let is_tuple_dict = entry
        .get("tuple")
        .and_then(JsonValue::as_array)
        .is_some_and(|arr| arr.len() == 2 && arr[1].is_object());
    if is_tuple_dict {
        entry
            .get_mut("tuple")
            .and_then(JsonValue::as_array_mut)?[1]
            .as_object_mut()
    } else {
        entry.as_object_mut()
    }
}

fn set_ui_flag_preserve_type(ui_sec: &mut Map<String, JsonValue>, field: &str, value: bool) {
    let key = find_key_variant(ui_sec, field);
    if let Some(entry) = ui_sec.get_mut(&key) {
        if let Some(arr) = entry.get_mut("tuple").and_then(JsonValue::as_array_mut)
            && arr.len() == 2
        {
            match &mut arr[1] {
                JsonValue::Bool(b) => *b = value,
                v => *v = JsonValue::from(i64::from(value)),
            }
            return;
        }
        match entry {
            JsonValue::Bool(b) => *b = value,
            v => *v = JsonValue::from(i64::from(value)),
        }
        return;
    }
    ui_sec.insert(
        key,
        json!({ "tuple": ["long:134429433263547062", i64::from(value)] }),
    );
}

fn set_section_bool_tuple(sec: &mut Map<String, JsonValue>, field: &str, value: bool) {
    let key = find_key_variant(sec, field);
    if let Some(arr) = sec
        .get_mut(&key)
        .and_then(|v| v.get_mut("tuple"))
        .and_then(JsonValue::as_array_mut)
        && arr.len() == 2
    {
        arr[1] = JsonValue::Bool(value);
        return;
    }
    sec.insert(key, json!({ "tuple": ["long:134429433263547062", value] }));
}

fn set_suppress_flag(sec: &mut Map<String, JsonValue>, field: &str, value: bool) {
    let key = find_key_variant(sec, field);
    if !value {
        sec.remove(&key);
        return;
    }
    let clean = strip_key_prefix(field);
    let default_code: i64 = match clean {
        "suppress.AskLogoffToCharacterSelection"
        | "suppress.AskQuitGame"
        | "suppress.ConConfirmCreateContract"
        | "suppress.ConNonEmptyContainer2"
        | "suppress.ConNonEmptyShip"
        | "suppress.WormholeJumpingFromHiSec" => 6, // Win32 IDYES
        _ => 1,                                    // Win32 IDOK
    };
    if let Some(arr) = sec
        .get_mut(&key)
        .and_then(|v| v.get_mut("tuple"))
        .and_then(JsonValue::as_array_mut)
        && arr.len() == 2
    {
        if let Some(existing_code) = arr[1].as_i64()
            && existing_code != 0
        {
            return;
        }
        arr[1] = JsonValue::from(default_code);
        return;
    }
    sec.insert(
        key,
        json!({ "tuple": ["long:134429433263547062", default_code] }),
    );
}

fn round_trip_encode(json: &JsonValue) -> Result<Vec<u8>, String> {
    let val = blue_marshal::from_json(json).map_err(|e| format!("JSON 回转失败: {e}"))?;
    if let blue_marshal::Value::Dict(pairs) = &val {
        for (k, v) in pairs {
            if !matches!(v, blue_marshal::Value::Dict(_)) {
                let key_name = match k {
                    blue_marshal::Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
                    blue_marshal::Value::Str(s) => s.clone(),
                    other => format!("{other:?}"),
                };
                return Err(format!(
                    "拒绝写入损坏的 .dat 顶层结构：键 '{key_name}' 的值不是字典对象"
                ));
            }
        }
    }
    let encoded = blue_marshal::encode(&val, &blue_marshal::EncodeOptions::default())
        .map_err(|e| format!("重新编码失败: {e}"))?;
    blue_marshal::decode(&encoded).map_err(|e| format!("回编校验解码失败: {e}"))?;
    Ok(encoded)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_file_name(format!(".exbuddy-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换 {} 失败: {e}", path.display())
        })?;
    }
    Ok(())
}

/// 安全将 [`EveStudioDocument`] 批量写回选中的角色 `.dat`、账号 `.dat` 与 `core_public__.yaml`。
/// 强制进程安全锁、单一统一回滚快照与 `blue-marshal` 回编校验。
pub fn apply_studio_document(
    doc: &EveStudioDocument,
    opts: &StudioApplyOptions,
    backup_root: &Path,
    eve_running: bool,
) -> Result<StudioApplyReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截全部设置写入（请先完全关闭所有客户端）".to_owned());
    }

    let mut all_backup_files: Vec<PathBuf> = Vec::new();
    let need_char = opts.apply_window_layout
        || opts.apply_hud_camera_qol
        || opts.clone_neocom_from_source
        || opts.clone_damage_msg_from_source
        || opts.clone_info_panels_from_source
        || (opts.apply_overview && !opts.char_targets.is_empty());
    let need_user = opts.apply_overview
        || opts.apply_combat_fx
        || opts.apply_suppress
        || opts.apply_shortcuts
        || opts.apply_hud_camera_qol
        || opts.clone_shortcuts_from_source
        || (opts.apply_window_layout && !opts.user_targets.is_empty());
    if need_char {
        all_backup_files.extend(opts.char_targets.iter().cloned());
    }
    if need_user {
        all_backup_files.extend(opts.user_targets.iter().cloned());
    }
    if opts.apply_public_yaml
        && let Some(ref yp) = doc.public_yaml_path
        && yp.is_file()
    {
        all_backup_files.push(yp.clone());
    }

    let resolved_prefs_path: Option<PathBuf> = if opts.apply_prefs_ini {
        doc.prefs_ini_path
            .as_deref()
            .filter(|p| p.is_file())
            .map(Path::to_path_buf)
            .or_else(|| {
                doc.public_yaml_path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(|d| d.join("prefs.ini"))
                    .filter(|p| p.is_file())
            })
            .or_else(|| {
                opts.char_targets
                    .first()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("prefs.ini"))
                    .filter(|p| p.is_file())
            })
            .or_else(|| {
                opts.user_targets
                    .first()
                    .and_then(|p| p.parent())
                    .map(|d| d.join("prefs.ini"))
                    .filter(|p| p.is_file())
            })
    } else {
        None
    };
    if let Some(ref pp) = resolved_prefs_path {
        all_backup_files.push(pp.clone());
    }

    if all_backup_files.is_empty() {
        return Err("请至少勾选一个写入模块与目标文件".to_owned());
    }

    let snap = create_snapshot(backup_root, "EVE Studio 批量写入前自动备份", &all_backup_files)?;
    let mut skipped = Vec::new();
    let mut char_updated = 0usize;
    let mut user_updated = 0usize;
    let mut public_updated = false;
    let mut prefs_updated = false;

    // 1. 写入角色级 core_char_*.dat
    if need_char {
        let src_char_ui: Option<Map<String, JsonValue>> = if (opts.clone_neocom_from_source
            || opts.clone_damage_msg_from_source
            || opts.clone_info_panels_from_source)
            && let Some(ref src_c) = doc.source_char_path
            && src_c.is_file()
        {
            decode_dat_json(src_c)
                .ok()
                .and_then(|j| j.as_object().and_then(|r| find_section(r, "ui")).cloned())
        } else {
            None
        };

        for target in &opts.char_targets {
            let mut root = match decode_dat_json(target) {
                Ok(v) => v,
                Err(e) => {
                    skipped.push(format!("{}: {e}", target.display()));
                    continue;
                }
            };
            let Some(root_map) = root.as_object_mut() else {
                skipped.push(format!("{}: 根节点非对象", target.display()));
                continue;
            };
            // 仅勾了总览与多窗分屏（未勾整套窗口布局）时，只同步 overview / overview_1..N 分窗矩形与开关
            if !opts.apply_window_layout && opts.apply_overview {
                let win_key = find_key_variant(root_map, "windows");
                if !root_map.contains_key(&win_key) {
                    root_map.insert(win_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(win_sec) = root_map.get_mut(&win_key).and_then(JsonValue::as_object_mut)
                {
                    for w in &doc.windows {
                        let is_ov = w.window_id == "overview"
                            || parse_extra_overview_index(&w.window_id).is_some();
                        if !is_ov {
                            continue;
                        }
                        if let Some(pos_map) =
                            get_or_create_tuple_dict(win_sec, "windowSizesAndPositions_1")
                        {
                            let k = find_key_variant(pos_map, &w.window_id);
                            pos_map.insert(
                                k,
                                json!({ "tuple": [w.eve_x, w.eve_y, w.eve_w, w.eve_h, doc.desktop_w, doc.desktop_h] }),
                            );
                        }
                        if let Some(open_map) = get_or_create_tuple_dict(win_sec, "openWindows") {
                            let k = find_key_variant(open_map, &w.window_id);
                            open_map.insert(k, JsonValue::Bool(w.open));
                        }
                        if let Some(min_map) = get_or_create_tuple_dict(win_sec, "minimizedWindows")
                        {
                            let k = find_key_variant(min_map, &w.window_id);
                            min_map.insert(k, JsonValue::Bool(w.minimized));
                        }
                        if let Some(light_map) =
                            get_or_create_tuple_dict(win_sec, "isLightBackgroundWindows")
                        {
                            let k = find_key_variant(light_map, &w.window_id);
                            light_map.insert(k, JsonValue::Bool(w.light_bg));
                        }
                        if let Some(lock_map) = get_or_create_tuple_dict(win_sec, "lockedWindows") {
                            let k = find_key_variant(lock_map, &w.window_id);
                            lock_map.insert(k, JsonValue::Bool(w.locked));
                        }
                    }
                }
            }

            if opts.apply_window_layout {
                let win_key = find_key_variant(root_map, "windows");
                if !root_map.contains_key(&win_key) {
                    root_map.insert(win_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(win_sec) = root_map.get_mut(&win_key).and_then(JsonValue::as_object_mut) {
                for w in &doc.windows {
                    if let Some(pos_map) = get_or_create_tuple_dict(win_sec, "windowSizesAndPositions_1") {
                        let k = find_key_variant(pos_map, &w.window_id);
                        pos_map.insert(
                            k,
                            json!({ "tuple": [w.eve_x, w.eve_y, w.eve_w, w.eve_h, doc.desktop_w, doc.desktop_h] }),
                        );
                    }
                    if let Some(light_map) = get_or_create_tuple_dict(win_sec, "isLightBackgroundWindows") {
                        let k = find_key_variant(light_map, &w.window_id);
                        light_map.insert(k, JsonValue::Bool(w.light_bg));
                    }
                    if let Some(compact_map) = get_or_create_tuple_dict(win_sec, "compactWindows") {
                        let k = find_key_variant(compact_map, &w.window_id);
                        compact_map.insert(k, JsonValue::Bool(w.compact));
                    }
                    // 按需临时窗仅同步位置/尺寸与视觉偏好，不改写 open/min/stack，避免登录自动弹满屏窗
                    if w.tier != SimWindowTier::Core {
                        continue;
                    }
                    if let Some(open_map) = get_or_create_tuple_dict(win_sec, "openWindows") {
                        let k = find_key_variant(open_map, &w.window_id);
                        open_map.insert(k, JsonValue::Bool(w.open));
                    }
                    if let Some(min_map) = get_or_create_tuple_dict(win_sec, "minimizedWindows") {
                        let k = find_key_variant(min_map, &w.window_id);
                        min_map.insert(k, JsonValue::Bool(w.minimized));
                    }
                    if let Some(lock_map) = get_or_create_tuple_dict(win_sec, "lockedWindows") {
                        let k = find_key_variant(lock_map, &w.window_id);
                        lock_map.insert(k, JsonValue::Bool(w.locked));
                    }
                    if let Some(stack_map) = get_or_create_tuple_dict(win_sec, "stacksWindows") {
                        let k = find_key_variant(stack_map, &w.window_id);
                        if let Some(ref sid) = w.stack_id {
                            if !sid.is_empty() {
                                stack_map.insert(k, JsonValue::String(format!("bytes:{sid}")));
                            } else {
                                stack_map.insert(k, JsonValue::Null);
                            }
                        } else if stack_map.contains_key(&k) {
                            stack_map.insert(k, JsonValue::Null);
                        }
                    }
                    if let Some(ref sid) = w.stack_id
                        && !sid.is_empty()
                    {
                        if let Some(pos_map) = get_or_create_tuple_dict(win_sec, "windowSizesAndPositions_1") {
                            let sk = find_key_variant(pos_map, sid);
                            pos_map.insert(
                                sk,
                                json!({ "tuple": [w.eve_x, w.eve_y, w.eve_w, w.eve_h, doc.desktop_w, doc.desktop_h] }),
                            );
                        }
                        if w.open
                            && let Some(open_map) = get_or_create_tuple_dict(win_sec, "openWindows")
                        {
                            let sk = find_key_variant(open_map, sid);
                            open_map.insert(sk, JsonValue::Bool(true));
                        }
                        if !w.minimized
                            && let Some(min_map) = get_or_create_tuple_dict(win_sec, "minimizedWindows")
                        {
                            let sk = find_key_variant(min_map, sid);
                            min_map.insert(sk, JsonValue::Bool(false));
                        }
                    }
                }

                if opts.apply_stack_public_chats {
                    let chat_rect = get_or_create_tuple_dict(win_sec, "windowSizesAndPositions_1")
                        .and_then(|pos_map| {
                            let ck = find_key_variant(pos_map, "ChatWindowStack");
                            pos_map.get(&ck).cloned()
                        });
                    let mut chat_keys: Vec<String> = Vec::new();
                    for field in ["stacksWindows", "openWindows", "windowSizesAndPositions_1"] {
                        if let Some(m) = get_or_create_tuple_dict(win_sec, field) {
                            for k in m.keys() {
                                let stripped = strip_key_prefix(k);
                                let lower = stripped.to_ascii_lowercase();
                                if lower.starts_with("chatchannel_")
                                    && lower != "chatchannel_local"
                                    && !lower.starts_with("chatchannel_private_")
                                    && !chat_keys.iter().any(|x| strip_key_prefix(x) == stripped)
                                {
                                    chat_keys.push(k.clone());
                                }
                            }
                        }
                    }
                    if let Some(stack_map) = get_or_create_tuple_dict(win_sec, "stacksWindows") {
                        for ck in &chat_keys {
                            stack_map.insert(ck.clone(), JsonValue::String("bytes:ChatWindowStack".to_owned()));
                        }
                    }
                    if let Some(rect_val) = chat_rect
                        && let Some(pos_map) = get_or_create_tuple_dict(win_sec, "windowSizesAndPositions_1")
                    {
                        for ck in &chat_keys {
                            pos_map.insert(ck.clone(), rect_val.clone());
                        }
                    }
                }
                }
            }

            // 写入 Neocom 宽度、探针嵌入状态、HUD 血量模式、模糊与可选克隆项
            let ui_key = find_key_variant(root_map, "ui");
            if !root_map.contains_key(&ui_key) {
                root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
            }
            if let Some(ui_sec) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
                if opts.apply_window_layout {
                    let nw_key = find_key_variant(ui_sec, "neocomWidth");
                    let nw_updated = ui_sec
                        .get_mut(&nw_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = JsonValue::from(doc.neocom_width.clamp(32, 96));
                                true
                            } else {
                                false
                            }
                        });
                    if !nw_updated {
                        ui_sec.insert(
                            nw_key,
                            json!({ "tuple": ["long:134429433263547062", doc.neocom_width.clamp(32, 96)] }),
                        );
                    }
                    set_section_bool_tuple(ui_sec, "mapProbePanelEmbedded", doc.map_probe_embedded);
                    set_section_bool_tuple(ui_sec, "mapDirectionPanelEmbedded", doc.map_direction_embedded);
                    let off_key = find_key_variant(ui_sec, "shipuialignleftoffset");
                    let off_v = JsonValue::from(doc.ship_ui_left_offset.clamp(-600, 600));
                    let off_updated = ui_sec
                        .get_mut(&off_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = off_v.clone();
                                true
                            } else {
                                false
                            }
                        });
                    if !off_updated {
                        ui_sec.insert(off_key, json!({ "tuple": ["long:134429433263547062", off_v] }));
                    }
                    for (field, cfg) in [
                        ("damageMessages_config", &doc.damage_messages),
                        ("generalMessages_config", &doc.general_messages),
                    ] {
                        let align_str = match cfg.align.as_str() {
                            "left" | "center" | "right" => cfg.align.as_str(),
                            _ => "center",
                        };
                        let tuple_val = json!({
                            "tuple": [
                                cfg.font_size.clamp(8, 28),
                                format!("bytes:{align_str}"),
                                cfg.offset_x,
                                cfg.pos_y,
                            ]
                        });
                        let fk = find_key_variant(ui_sec, field);
                        let updated = ui_sec
                            .get_mut(&fk)
                            .and_then(|v| v.get_mut("tuple"))
                            .and_then(JsonValue::as_array_mut)
                            .is_some_and(|arr| {
                                if arr.len() == 2 {
                                    arr[1] = tuple_val.clone();
                                    true
                                } else {
                                    false
                                }
                            });
                        if !updated {
                            ui_sec.insert(fk, json!({ "tuple": ["long:134429433263547062", tuple_val] }));
                        }
                    }
                }
                if opts.apply_hud_camera_qol {
                    set_section_bool_tuple(ui_sec, "enableWindowBlur", doc.enable_window_blur);
                    let hm_key = find_key_variant(ui_sec, "shipHudNew_healthDisplayMode");
                    let hm_val = JsonValue::String(
                        if doc.health_display_mode == 1 {
                            "bytes:exact"
                        } else {
                            "bytes:proportional"
                        }
                        .to_owned(),
                    );
                    let hm_updated = ui_sec
                        .get_mut(&hm_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = hm_val.clone();
                                true
                            } else {
                                false
                            }
                        });
                    if !hm_updated {
                        ui_sec.insert(
                            hm_key,
                            json!({ "tuple": ["long:134429433263547062", hm_val] }),
                        );
                    }
                }
                if let Some(ref sui) = src_char_ui {
                    if opts.clone_neocom_from_source {
                        let k = find_key_variant(sui, "neocomButtonRawData");
                        if let Some(val) = sui.get(&k) {
                            ui_sec.insert(find_key_variant(ui_sec, "neocomButtonRawData"), val.clone());
                        }
                    }
                    if opts.clone_damage_msg_from_source && !opts.apply_window_layout {
                        let k = find_key_variant(sui, "damageMessages_config");
                        if let Some(val) = sui.get(&k) {
                            ui_sec.insert(find_key_variant(ui_sec, "damageMessages_config"), val.clone());
                        }
                    }
                    if opts.clone_info_panels_from_source {
                        for (sk, sv) in sui {
                            if strip_key_prefix(sk).starts_with("InfoPanelModes_") {
                                ui_sec.insert(sk.clone(), sv.clone());
                            }
                        }
                    }
                }
            }
            if opts.apply_window_layout {
                let notif_key = find_key_variant(root_map, "notifications");
                if !root_map.contains_key(&notif_key) {
                    root_map.insert(notif_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(notif_sec) = root_map.get_mut(&notif_key).and_then(JsonValue::as_object_mut) {
                    let nk = find_key_variant(notif_sec, "notification_badge_offset");
                    let inner = json!({
                        "tuple": [
                            doc.notification_badge_offset.0.max(0),
                            doc.notification_badge_offset.1.max(0),
                        ]
                    });
                    let updated = notif_sec
                        .get_mut(&nk)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = inner.clone();
                                true
                            } else {
                                false
                            }
                        });
                    if !updated {
                        notif_sec.insert(nk, json!({ "tuple": ["long:134429433263547062", inner] }));
                    }
                }
            }
            // 不再写入顶层 root_map["enableWindowBlur"]：EVE 原生顶层键必须始终为分节字典 {}。

            match round_trip_encode(&root) {
                Ok(bytes) => {
                    atomic_write(target, &bytes)?;
                    char_updated += 1;
                }
                Err(e) => skipped.push(format!("{}: {e}", target.display())),
            }
        }
    }

    // 2. 写入账号级 core_user_*.dat
    if need_user {
        let src_custom_cmds: Option<JsonValue> = if opts.clone_shortcuts_from_source
            && !opts.apply_shortcuts
            && let Some(ref src_u) = doc.source_user_path
            && src_u.is_file()
        {
            decode_dat_json(src_u).ok().and_then(|j| {
                j.as_object()
                    .and_then(|r| find_section(r, "cmd"))
                    .and_then(|c| c.get(&find_key_variant(c, "customCmds")).cloned())
            })
        } else {
            None
        };

        for target in &opts.user_targets {
            let mut root = match decode_dat_json(target) {
                Ok(v) => v,
                Err(e) => {
                    skipped.push(format!("{}: {e}", target.display()));
                    continue;
                }
            };
            let Some(root_map) = root.as_object_mut() else {
                skipped.push(format!("{}: 根节点非对象", target.display()));
                continue;
            };

            if opts.apply_combat_fx {
                let ui_key = find_key_variant(root_map, "ui");
                if !root_map.contains_key(&ui_key) {
                    root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(ui_sec) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
                    set_ui_flag_preserve_type(ui_sec, "missilesEnabled", doc.user.fx_missiles);
                    set_ui_flag_preserve_type(ui_sec, "turretsEnabled", doc.user.fx_turrets);
                    set_ui_flag_preserve_type(ui_sec, "effectsEnabled", doc.user.fx_effects);
                    set_ui_flag_preserve_type(ui_sec, "explosionEffectsEnabled", doc.user.fx_explosions);
                    set_ui_flag_preserve_type(ui_sec, "trailsEnabled", doc.user.fx_trails);
                    set_ui_flag_preserve_type(ui_sec, "cameraBobbingEnabled", doc.user.cam_bobbing);
                    set_ui_flag_preserve_type(ui_sec, "cameraShakeEnabled", doc.user.cam_shake);
                    set_ui_flag_preserve_type(ui_sec, "UI_ASTEROID_FOG", doc.user.asteroid_fog);
                    set_ui_flag_preserve_type(ui_sec, "UI_ASTEROID_GODRAYS", doc.user.asteroid_godrays);
                    set_ui_flag_preserve_type(ui_sec, "UI_ASTEROID_ATMOSPHERICS", doc.user.asteroid_atmospherics);
                }
            }

            if opts.apply_window_layout || opts.apply_hud_camera_qol {
                let ui_key = find_key_variant(root_map, "ui");
                if !root_map.contains_key(&ui_key) {
                    root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(ui_sec) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
                    let to_key = find_key_variant(ui_sec, "targetOrigin");
                    let tx = doc.user.target_origin.0.clamp(0.02, 0.98);
                    let ty = doc.user.target_origin.1.clamp(0.02, 0.98);
                    let inner_val = json!({ "tuple": [tx, ty] });
                    let updated_to = ui_sec
                        .get_mut(&to_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = inner_val.clone();
                                true
                            } else {
                                false
                            }
                        });
                    if !updated_to {
                        ui_sec.insert(
                            to_key,
                            json!({ "tuple": ["long:134429433263547062", inner_val] }),
                        );
                    }
                }
            }

            if opts.apply_hud_camera_qol {
                let ui_key = find_key_variant(root_map, "ui");
                if !root_map.contains_key(&ui_key) {
                    root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(ui_sec) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
                    set_ui_flag_preserve_type(ui_sec, "lockModules", doc.user.lock_modules);
                    set_ui_flag_preserve_type(ui_sec, "shipHudNew_hideEmptySlots", doc.user.hide_empty_slots);
                    set_ui_flag_preserve_type(ui_sec, "shipuialigntop", doc.user.ship_ui_align_top);
                    set_ui_flag_preserve_type(ui_sec, "showModuleHairlines", doc.user.show_module_hairlines);
                    set_ui_flag_preserve_type(ui_sec, "droneModelsEnabled", doc.user.drone_models_enabled);
                    set_ui_flag_preserve_type(ui_sec, "cameraDynamicMovement", doc.user.cam_dynamic_movement);
                    set_ui_flag_preserve_type(ui_sec, "cameraInvertY", doc.user.cam_invert_y);
                    set_ui_flag_preserve_type(ui_sec, "invertCameraZoom", doc.user.cam_invert_zoom);
                    set_ui_flag_preserve_type(ui_sec, "offsetUIwithCamera", doc.user.offset_ui_with_camera);
                    set_ui_flag_preserve_type(ui_sec, "chatCondensedUserList_local", doc.user.chat_condensed_local);
                    set_ui_flag_preserve_type(ui_sec, "useSmallColorTags", doc.user.use_small_color_tags);
                    set_ui_flag_preserve_type(ui_sec, "ContainerAutoSize", doc.user.container_auto_size);
                    set_ui_flag_preserve_type(ui_sec, "advancedCamera", doc.user.cam_advanced);
                    let dv_val = JsonValue::String(format!(
                        "bytes:{}",
                        if doc.user.default_docking_view == "station" {
                            "station"
                        } else {
                            "hangar"
                        }
                    ));
                    let dv_key = find_key_variant(ui_sec, "defaultDockingView");
                    let updated_dv = ui_sec
                        .get_mut(&dv_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = dv_val.clone();
                                true
                            } else {
                                false
                            }
                        });
                    if !updated_dv {
                        ui_sec.insert(dv_key, json!({ "tuple": ["long:134429433263547062", dv_val] }));
                    }
                    for (field, raw_v) in [
                        ("cameraInertia", doc.user.cam_inertia.clamp(0.0, 1.0)),
                        ("cameraSensitivity", doc.user.cam_sensitivity.clamp(0.0, 1.0)),
                    ] {
                        let fk = find_key_variant(ui_sec, field);
                        let fv = JsonValue::from(raw_v);
                        let updated = ui_sec
                            .get_mut(&fk)
                            .and_then(|v| v.get_mut("tuple"))
                            .and_then(JsonValue::as_array_mut)
                            .is_some_and(|arr| {
                                if arr.len() == 2 {
                                    arr[1] = fv.clone();
                                    true
                                } else {
                                    false
                                }
                            });
                        if !updated {
                            ui_sec.insert(fk, json!({ "tuple": ["long:134429433263547062", fv] }));
                        }
                    }
                    let off_key = find_key_variant(ui_sec, "cameraOffset");
                    let clamped_off = doc.user.cam_offset.clamp(-0.5, 0.5);
                    let updated_off = ui_sec
                        .get_mut(&off_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                if clamped_off.abs() < 1e-6 && arr[1].is_i64() {
                                    arr[1] = JsonValue::from(0);
                                } else {
                                    arr[1] = JsonValue::from(clamped_off);
                                }
                                true
                            } else {
                                false
                            }
                        });
                    if !updated_off {
                        let off_val = if clamped_off.abs() < 1e-6 {
                            JsonValue::from(0)
                        } else {
                            JsonValue::from(clamped_off)
                        };
                        ui_sec.insert(
                            off_key,
                            json!({ "tuple": ["long:134429433263547062", off_val] }),
                        );
                    }
                }
            }

            if opts.apply_suppress {
                let sup_key = find_key_variant(root_map, "suppress");
                if !root_map.contains_key(&sup_key) {
                    root_map.insert(sup_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(sup_sec) = root_map.get_mut(&sup_key).and_then(JsonValue::as_object_mut) {
                    for (k, &val) in &doc.user.suppress_flags {
                        set_suppress_flag(sup_sec, k, val);
                    }
                }
            }

            if opts.apply_overview {
                let ov_key = find_key_variant(root_map, "overview");
                if !root_map.contains_key(&ov_key) {
                    root_map.insert(ov_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(ov_sec) = root_map.get_mut(&ov_key).and_then(JsonValue::as_object_mut) {
                    set_section_bool_tuple(ov_sec, "targetCrosshair", doc.user.ov_target_crosshair);
                    set_section_bool_tuple(ov_sec, "hideCorpTicker", doc.user.ov_hide_corp_ticker);
                    set_section_bool_tuple(ov_sec, "useSmallText", doc.user.ov_use_small_text);
                    set_section_bool_tuple(ov_sec, "overviewBroadcastsToTop", doc.user.ov_broadcasts_to_top);
                    set_section_bool_tuple(ov_sec, "viewTactical", doc.user.ov_view_tactical);
                    set_section_bool_tuple(ov_sec, "showInTargetRange", doc.user.ov_show_in_target_range);
                    set_section_bool_tuple(ov_sec, "showBiggestDamageDealers", doc.user.ov_show_biggest_damage);

                    let cols_key = find_key_variant(ov_sec, "overviewColumns");
                    let cols_arr: Vec<JsonValue> = doc
                        .user
                        .ov_columns
                        .iter()
                        .map(|c| JsonValue::String(format!("bytes:{c}")))
                        .collect();
                    let updated_cols = ov_sec
                        .get_mut(&cols_key)
                        .and_then(|v| v.get_mut("tuple"))
                        .and_then(JsonValue::as_array_mut)
                        .is_some_and(|arr| {
                            if arr.len() == 2 {
                                arr[1] = JsonValue::Array(cols_arr.clone());
                                true
                            } else {
                                false
                            }
                        });
                    if !updated_cols {
                        ov_sec.insert(
                            cols_key,
                            json!({ "tuple": ["long:134429433263547062", cols_arr] }),
                        );
                    }

                    if !doc.user.ov_presets.is_empty()
                        && let Some(preset_map) = get_or_create_tuple_dict(ov_sec, "overviewProfilePresets")
                    {
                        for pm in &doc.user.ov_presets {
                            let pk = find_key_variant(preset_map, &pm.name);
                            let groups_v: Vec<JsonValue> =
                                pm.groups.iter().copied().map(JsonValue::from).collect();
                            let filt_v: Vec<JsonValue> =
                                pm.filtered_states.iter().copied().map(JsonValue::from).collect();
                            let show_v: Vec<JsonValue> =
                                pm.always_shown_states.iter().copied().map(JsonValue::from).collect();
                            let entry_obj = preset_map
                                .entry(pk)
                                .or_insert_with(|| JsonValue::Object(Map::new()));
                            if let Some(m) = entry_obj.as_object_mut() {
                                let gk = find_key_variant(m, "groups");
                                let fk = find_key_variant(m, "filteredStates");
                                let ak = find_key_variant(m, "alwaysShownStates");
                                m.insert(gk, JsonValue::Array(groups_v));
                                m.insert(fk, JsonValue::Array(filt_v));
                                m.insert(ak, JsonValue::Array(show_v));
                            }
                        }
                    }

                    // 写回总览标签页定义（tabsettings_new，保留未编辑的 color/tabColumns/tabColumnOrder）
                    if !doc.user.ov_tabs.is_empty()
                        && let Some(tabs_map) = get_or_create_tuple_dict(ov_sec, "tabsettings_new")
                    {
                        let keep_keys: HashSet<String> = doc
                            .user
                            .ov_tabs
                            .iter()
                            .map(|t| format!("int:{}", t.tab_id))
                            .collect();
                        tabs_map.retain(|k, _| keep_keys.contains(k));
                        for tab in &doc.user.ov_tabs {
                            let tk = format!("int:{}", tab.tab_id);
                            let entry = tabs_map
                                .entry(tk)
                                .or_insert_with(|| JsonValue::Object(Map::new()));
                            if let Some(obj) = entry.as_object_mut() {
                                let nk = find_key_variant(obj, "name");
                                let ok = find_key_variant(obj, "overview");
                                let bk = find_key_variant(obj, "bracket");
                                obj.insert(nk, eve_str_val(&tab.name));
                                obj.insert(ok, eve_str_val(&tab.overview_preset));
                                obj.insert(bk, eve_str_val(&tab.bracket_preset));
                            }
                        }
                    }

                    // 写回多总览分窗映射（tabsByWindowInstanceID）
                    if !doc.user.ov_tabs_by_window.is_empty() {
                        let tw_key = find_key_variant(ov_sec, "tabsByWindowInstanceID");
                        let buckets_json = JsonValue::Array(
                            doc.user
                                .ov_tabs_by_window
                                .iter()
                                .map(|b| {
                                    JsonValue::Array(
                                        b.iter().copied().map(JsonValue::from).collect(),
                                    )
                                })
                                .collect(),
                        );
                        let updated = ov_sec
                            .get_mut(&tw_key)
                            .and_then(|v| v.get_mut("tuple"))
                            .and_then(JsonValue::as_array_mut)
                            .is_some_and(|arr| {
                                if arr.len() == 2 {
                                    arr[1] = buckets_json.clone();
                                    true
                                } else {
                                    false
                                }
                            });
                        if !updated {
                            ov_sec.insert(
                                tw_key,
                                json!({ "tuple": ["long:134430331998478272", buckets_json] }),
                            );
                        }
                    }
                }
            }

            if opts.apply_shortcuts {
                let cmd_key = find_key_variant(root_map, "cmd");
                if !root_map.contains_key(&cmd_key) {
                    root_map.insert(cmd_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(cmd_sec) = root_map.get_mut(&cmd_key).and_then(JsonValue::as_object_mut)
                    && let Some(custom_map) = get_or_create_tuple_dict(cmd_sec, "customCmds")
                {
                    custom_map.clear();
                    for (cmd_name, vks) in &doc.user.custom_cmds {
                        if !vks.is_empty() {
                            let vk_arr: Vec<JsonValue> = vks.iter().copied().map(JsonValue::from).collect();
                            custom_map.insert(format!("bytes:{cmd_name}"), json!({ "tuple": vk_arr }));
                        }
                    }
                }
            } else if let Some(ref cmds_val) = src_custom_cmds {
                let cmd_key = find_key_variant(root_map, "cmd");
                if !root_map.contains_key(&cmd_key) {
                    root_map.insert(cmd_key.clone(), JsonValue::Object(Map::new()));
                }
                if let Some(cmd_sec) = root_map.get_mut(&cmd_key).and_then(JsonValue::as_object_mut) {
                    let ck = find_key_variant(cmd_sec, "customCmds");
                    cmd_sec.insert(ck, cmds_val.clone());
                }
            }

            match round_trip_encode(&root) {
                Ok(bytes) => {
                    atomic_write(target, &bytes)?;
                    user_updated += 1;
                }
                Err(e) => skipped.push(format!("{}: {e}", target.display())),
            }
        }
    }

    // 3. 写入全局 core_public__.yaml（已包含在统一快照内）
    if opts.apply_public_yaml
        && let Some(ref yp) = doc.public_yaml_path
        && yp.is_file()
    {
        let raw = fs::read_to_string(yp).map_err(|e| format!("读取 {} 失败: {e}", yp.display()))?;
        let updated = update_public_yaml_content(&raw, &doc.public);
        atomic_write(yp, updated.as_bytes())?;
        public_updated = true;
    }

    // 4. 写入全局 prefs.ini（已包含在统一快照内）
    if let Some(ref pp) = resolved_prefs_path {
        let raw = fs::read_to_string(pp).map_err(|e| format!("读取 {} 失败: {e}", pp.display()))?;
        let updated = update_prefs_ini_content(&raw, &doc.prefs);
        atomic_write(pp, updated.as_bytes())?;
        prefs_updated = true;
    }

    Ok(StudioApplyReport {
        backup_name: snap.name,
        char_updated,
        user_updated,
        public_updated,
        prefs_updated,
        skipped,
    })
}

/// 将当前 Studio 快照绑定保存到指定联合预设（`studio-presets/<preset_id>.json`）。
pub fn save_studio_preset_snapshot(
    dir: &Path,
    preset_id: &str,
    doc: &EveStudioDocument,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建联合预设目录失败: {e}"))?;
    let safe_id: String = preset_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let path = dir.join(format!("{safe_id}.json"));
    let body = serde_json::to_string_pretty(doc).map_err(|e| format!("序列化预设快照失败: {e}"))?;
    atomic_write(&path, body.as_bytes())
}

/// 读取指定联合预设绑定的 Studio 快照（不存在时返回 `Ok(None)`）。
pub fn load_studio_preset_snapshot(
    dir: &Path,
    preset_id: &str,
) -> Result<Option<EveStudioDocument>, String> {
    let safe_id: String = preset_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let path = dir.join(format!("{safe_id}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取预设快照失败: {e}"))?;
    let mut doc: EveStudioDocument =
        serde_json::from_str(&raw).map_err(|e| format!("解析预设快照失败: {e}"))?;
    // 兼容旧快照：剔除白名单外的未知残留模态弹窗，补齐中文元数据，且按需临时窗默认不上画布。
    sanitize_studio_document(&mut doc);
    Ok(Some(doc))
}

fn sanitize_studio_document(doc: &mut EveStudioDocument) {
    doc.windows.retain_mut(|w| {
        let Some(spec) = lookup_window_spec(&w.window_id) else {
            return false;
        };
        w.label_zh = spec.label_zh.to_owned();
        w.category = spec.category.to_owned();
        w.visibility = spec.visibility;
        w.tier = spec.tier;
        if w.desc_zh.is_empty() {
            w.desc_zh = spec.desc_zh.to_owned();
        }
        if spec.tier == SimWindowTier::OnDemand {
            w.preview_on_canvas = false;
        }
        true
    });
}

/// 独立 EVE 配置方案元数据（松耦合于 EXBuddy 外壳槽位预设）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveProfileMeta {
    /// 方案唯一 ID。
    pub id: String,
    /// 方案中文名称。
    pub name: String,
    /// 最后修改时间摘要。
    pub modified_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EveProfileFile {
    id: String,
    name: String,
    doc: EveStudioDocument,
}

fn sanitize_profile_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

/// 列出独立目录 `eve-profiles/*.json` 下的全部 EVE 配置方案。
pub fn list_eve_profiles(dir: &Path) -> Vec<EveProfileMeta> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<EveProfileFile>(&raw) else {
            continue;
        };
        let modified_text = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: chrono::DateTime<chrono::Local> = t.into();
                dt.format("%m-%d %H:%M").to_string()
            })
            .unwrap_or_default();
        out.push(EveProfileMeta {
            id: parsed.id,
            name: parsed.name,
            modified_text,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 原子保存一份独立的 EVE 配置方案（`eve-profiles/<id>.json`）。
pub fn save_eve_profile(
    dir: &Path,
    id: &str,
    name: &str,
    doc: &EveStudioDocument,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建 EVE 配置方案目录失败: {e}"))?;
    let safe_id = sanitize_profile_id(id);
    if safe_id.is_empty() {
        return Err("无效的方案 ID".to_owned());
    }
    let file = EveProfileFile {
        id: safe_id.clone(),
        name: name.trim().to_owned(),
        doc: doc.clone(),
    };
    let body = serde_json::to_string_pretty(&file).map_err(|e| format!("序列化方案失败: {e}"))?;
    atomic_write(&dir.join(format!("{safe_id}.json")), body.as_bytes())
}

/// 读取一份独立的 EVE 配置方案（不存在返回 `Ok(None)`）。
pub fn load_eve_profile(
    dir: &Path,
    id: &str,
) -> Result<Option<(String, EveStudioDocument)>, String> {
    let safe_id = sanitize_profile_id(id);
    if safe_id.is_empty() {
        return Ok(None);
    }
    let path = dir.join(format!("{safe_id}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取方案失败: {e}"))?;
    let mut parsed: EveProfileFile =
        serde_json::from_str(&raw).map_err(|e| format!("解析方案失败: {e}"))?;
    sanitize_studio_document(&mut parsed.doc);
    Ok(Some((parsed.name, parsed.doc)))
}

/// 删除一份独立的 EVE 配置方案。
pub fn delete_eve_profile(dir: &Path, id: &str) -> Result<(), String> {
    let safe_id = sanitize_profile_id(id);
    if safe_id.is_empty() {
        return Ok(());
    }
    let path = dir.join(format!("{safe_id}.json"));
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("删除方案失败: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_collision_skips_same_stack_and_catches_real_overlap() {
        let mut doc = EveStudioDocument::default();
        // 默认推荐模板里 directionalScannerWindow 和 probeScannerWindow 都在 777 夹内
        let cols_space = detect_studio_collisions(&doc, SimSceneMode::Space, &[], true);
        assert!(
            !cols_space
                .iter()
                .any(|c| c.a_label == "定向扫描器" && c.b_label == "探针扫描器"),
            "same-stack tabs must not be reported as colliding"
        );
        // 把地点挪到总览头上，应立刻报碰撞
        if let Some(loc) = doc.windows.iter_mut().find(|w| w.window_id == "locations") {
            loc.eve_x = 1500;
            loc.eve_y = 200;
        }
        let cols2 = detect_studio_collisions(&doc, SimSceneMode::Space, &[], true);
        assert!(
            cols2.iter().any(|c| (c.a_label.contains("地点") && c.b_label.contains("总览"))
                || (c.a_label.contains("总览") && c.b_label.contains("地点")))
        );
    }

    #[test]
    fn studio_round_trips_char_user_and_preserves_unknown_group_ids() {
        let dir = std::env::temp_dir().join(format!("exbuddy-studio-test-{}", uuid::Uuid::new_v4()));
        let backups = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();

        let char_path = dir.join("core_char_1.dat");
        let user_path = dir.join("core_user_1.dat");
        let yaml_path = dir.join("core_public__.yaml");

        let char_j = json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": { "tuple": ["long:134429433263547062", {}] },
                "bytes:openWindows": { "tuple": ["long:134429433263547062", {}] },
                "bytes:stacksWindows": { "tuple": ["long:134429433263547062", {}] }
            },
            "bytes:ui": {
                "bytes:neocomWidth": { "tuple": ["long:134429433263547062", 45] },
                "bytes:mapProbePanelEmbedded": { "tuple": ["long:134429433263547062", true] },
                "bytes:mapDirectionPanelEmbedded": { "tuple": ["long:134429433263547062", true] },
                "bytes:InfoPanelModes_inflight": { "tuple": ["long:134429433263547062", {}] }
            }
        });
        let user_j = json!({
            "bytes:overview": {
                "bytes:useSmallText": { "tuple": ["long:134429433263547062", false] },
                "bytes:overviewProfilePresets": {
                    "tuple": [
                        "long:134429433263547062",
                        {
                            "bytes:TestPreset": {
                                "bytes:groups": [25, 999888],
                                "bytes:filteredStates": [11],
                                "bytes:alwaysShownStates": [13]
                            }
                        }
                    ]
                }
            },
            "bytes:ui": {
                "bytes:missilesEnabled": 0,
                "bytes:targetOrigin": { "tuple": ["long:134429433263547062", { "tuple": [0.694, 0.645] }] }
            },
            "bytes:suppress": {
                "bytes:suppress.WormholeJumpingFromHiSec": { "tuple": ["long:134429433263547062", false] }
            }
        });
        let yaml_raw = "device:\n  WindowMode: [1, 1]\n  WindowedSettings:\n  - 1\n  - {height: 1506, width: 2560}\n  UIScaleWindowed: [1, 1.25]\nui:\n  clientFontSize: [1, 3]\n";

        fs::write(&char_path, round_trip_encode(&char_j).unwrap()).unwrap();
        fs::write(&user_path, round_trip_encode(&user_j).unwrap()).unwrap();
        fs::write(&yaml_path, yaml_raw).unwrap();

        let mut doc = load_studio_document(Some(&char_path), Some(&user_path), Some(&yaml_path))
            .expect("load studio doc");
        assert!(!doc.user.fx_missiles);
        assert!((doc.user.target_origin.0 - 0.694).abs() < 1e-6);
        assert!((doc.user.target_origin.1 - 0.645).abs() < 1e-6);
        assert_eq!(doc.user.ov_presets[0].groups, vec![25, 999888]);

        doc.neocom_width = 50;
        doc.map_probe_embedded = false;
        doc.map_direction_embedded = false;
        doc.ship_ui_left_offset = -120;
        doc.notification_badge_offset = (1180, 26);
        doc.damage_messages = FloatingMessageConfig {
            font_size: 13,
            align: "left".to_owned(),
            offset_x: -40,
            pos_y: 480,
        };
        doc.general_messages = FloatingMessageConfig {
            font_size: 12,
            align: "right".to_owned(),
            offset_x: -254,
            pos_y: 860,
        };
        if let Some(ov) = doc.windows.iter_mut().find(|w| w.window_id == "overview") {
            ov.locked = true;
        }
        doc.enable_window_blur = false;
        doc.user.fx_missiles = true;
        doc.user.lock_modules = true;
        doc.user.chat_condensed_local = true;
        doc.user.drone_models_enabled = false;
        doc.user.default_docking_view = "station".to_owned();
        doc.user.cam_inertia = 0.5;
        doc.user.cam_sensitivity = 0.75;
        doc.user.cam_advanced = true;
        doc.user.cam_offset = -0.25;
        doc.user.target_origin = (0.62, 0.55);
        doc.user.ov_use_small_text = true;
        doc.user.ov_show_biggest_damage = true;
        doc.user.suppress_flags.insert("suppress.WormholeJumpingFromHiSec".to_owned(), true);
        doc.user.custom_cmds.insert("CmdTagItem_X".to_owned(), vec![48]);
        doc.user.custom_cmds.insert("CmdRefreshDirectionalScan".to_owned(), vec![86]);
        doc.user.custom_cmds.insert("CmdReloadAmmo".to_owned(), vec![17, 82]);
        doc.public.client_font_size = 2;

        let rep = apply_studio_document(
            &doc,
            &StudioApplyOptions {
                char_targets: vec![char_path.clone()],
                user_targets: vec![user_path.clone()],
                apply_public_yaml: true,
                apply_prefs_ini: false,
                apply_window_layout: true,
                apply_stack_public_chats: true,
                apply_overview: true,
                apply_combat_fx: true,
                apply_suppress: true,
                apply_shortcuts: true,
                apply_hud_camera_qol: true,
                clone_shortcuts_from_source: false,
                clone_neocom_from_source: false,
                clone_damage_msg_from_source: false,
                clone_info_panels_from_source: true,
            },
            &backups,
            false,
        )
        .expect("apply studio");
        assert_eq!(rep.char_updated, 1);
        assert_eq!(rep.user_updated, 1);
        assert!(rep.public_updated);
        assert!(rep.skipped.is_empty());

        let reloaded = load_studio_document(Some(&char_path), Some(&user_path), Some(&yaml_path))
            .expect("reload studio");
        assert_eq!(reloaded.neocom_width, 50);
        assert!(!reloaded.map_probe_embedded);
        assert!(!reloaded.map_direction_embedded);
        assert_eq!(reloaded.ship_ui_left_offset, -120);
        assert_eq!(reloaded.notification_badge_offset, (1180, 26));
        assert_eq!(
            reloaded.damage_messages,
            FloatingMessageConfig {
                font_size: 13,
                align: "left".to_owned(),
                offset_x: -40,
                pos_y: 480,
            }
        );
        assert_eq!(
            reloaded.general_messages,
            FloatingMessageConfig {
                font_size: 12,
                align: "right".to_owned(),
                offset_x: -254,
                pos_y: 860,
            }
        );
        assert!(
            reloaded
                .windows
                .iter()
                .find(|w| w.window_id == "overview")
                .is_some_and(|w| w.locked)
        );
        assert!(!reloaded.enable_window_blur);
        assert!(reloaded.user.fx_missiles);
        assert!(reloaded.user.lock_modules);
        assert!(reloaded.user.chat_condensed_local);
        assert!(!reloaded.user.drone_models_enabled);
        assert_eq!(reloaded.user.default_docking_view, "station");
        assert!((reloaded.user.cam_inertia - 0.5).abs() < 1e-6);
        assert!((reloaded.user.cam_sensitivity - 0.75).abs() < 1e-6);
        assert!(reloaded.user.cam_advanced);
        assert!((reloaded.user.cam_offset - (-0.25)).abs() < 1e-6);
        assert!((reloaded.user.target_origin.0 - 0.62).abs() < 1e-6);
        assert!((reloaded.user.target_origin.1 - 0.55).abs() < 1e-6);
        assert!(reloaded.user.ov_use_small_text);
        assert!(reloaded.user.ov_show_biggest_damage);
        assert_eq!(
            reloaded.user.suppress_flags.get("suppress.WormholeJumpingFromHiSec").copied(),
            Some(true)
        );
        assert_eq!(reloaded.user.custom_cmds.get("CmdTagItem_X"), Some(&vec![48]));
        assert_eq!(reloaded.user.custom_cmds.get("CmdRefreshDirectionalScan"), Some(&vec![86]));
        assert_eq!(reloaded.user.custom_cmds.get("CmdReloadAmmo"), Some(&vec![17, 82]));
        assert!(reloaded.user.ov_presets[0].groups.contains(&999888));
        assert_eq!(reloaded.public.client_font_size, 2);

        // 联合预设快照 round-trip
        let snap_dir = dir.join("studio-presets");
        save_studio_preset_snapshot(&snap_dir, "preset-abc", &reloaded).expect("save preset snap");
        let loaded_snap = load_studio_preset_snapshot(&snap_dir, "preset-abc")
            .expect("load preset snap")
            .expect("exists");
        assert_eq!(loaded_snap.user.custom_cmds.get("CmdReloadAmmo"), Some(&vec![17, 82]));
        assert!(loaded_snap.user.lock_modules);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_filters_modal_junk_and_classifies_ondemand_windows() {
        let dir = std::env::temp_dir().join(format!("exbuddy-studio-filter-{}", uuid::Uuid::new_v4()));
        let backups = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();
        let char_path = dir.join("core_char_9.dat");

        let char_j = json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": {
                    "tuple": [
                        "long:134429433263547062",
                        {
                            "bytes:overview": { "tuple": [1476, 190, 566, 700, 2048, 1205] },
                            "bytes:locations": { "tuple": [1042, 16, 434, 340, 2048, 1205] },
                            "bytes:market": { "tuple": [200, 120, 800, 600, 2048, 1205] },
                            "bytes:fittingWnd": { "tuple": [300, 150, 720, 540, 2048, 1205] },
                            "bytes:walletWindow": { "tuple": [400, 200, 650, 500, 2048, 1205] },
                            "bytes:marketbuyaction": { "tuple": [500, 300, 300, 200, 2048, 1205] },
                            "bytes:bookmarkSubfolderWindow_newSub_16379745": { "tuple": [510, 310, 300, 200, 2048, 1205] },
                            "bytes:EditMemberDialog": { "tuple": [520, 320, 300, 200, 2048, 1205] },
                            "bytes:Save_ViewFitting_24698": { "tuple": [530, 330, 300, 200, 2048, 1205] },
                            "bytes:StationItems_60012391": { "tuple": [540, 340, 300, 200, 2048, 1205] }
                        }
                    ]
                },
                "bytes:openWindows": {
                    "tuple": [
                        "long:134429433263547062",
                        {
                            "bytes:overview": true,
                            "bytes:locations": true,
                            "bytes:market": true,
                            "bytes:fittingWnd": false,
                            "bytes:walletWindow": true,
                            "bytes:marketbuyaction": true,
                            "bytes:bookmarkSubfolderWindow_newSub_16379745": true,
                            "bytes:EditMemberDialog": true,
                            "bytes:Save_ViewFitting_24698": true,
                            "bytes:StationItems_60012391": true
                        }
                    ]
                },
                "bytes:stacksWindows": { "tuple": ["long:134429433263547062", {}] }
            }
        });
        fs::write(&char_path, round_trip_encode(&char_j).unwrap()).unwrap();

        let mut doc = load_studio_document(Some(&char_path), None, None).expect("load doc");
        for junk in [
            "marketbuyaction",
            "bookmarkSubfolderWindow_newSub_16379745",
            "EditMemberDialog",
            "Save_ViewFitting_24698",
            "StationItems_60012391",
        ] {
            assert!(
                !doc.windows.iter().any(|w| w.window_id == junk),
                "modal junk window {junk} must be filtered out"
            );
        }

        for (id, expected_zh) in [
            ("market", "市场"),
            ("fittingWnd", "装配窗口"),
            ("walletWindow", "钱包"),
        ] {
            let w = doc
                .windows
                .iter()
                .find(|w| w.window_id == id)
                .unwrap_or_else(|| panic!("expected OnDemand window {id}"));
            assert_eq!(w.label_zh, expected_zh);
            assert_eq!(w.tier, SimWindowTier::OnDemand);
            assert!(!w.preview_on_canvas, "{id} must default to hidden on canvas");
        }

        // 即使把 market 放到 overview 上并上画布预览，也不应触发常驻 HUD 碰撞
        if let Some(m) = doc.windows.iter_mut().find(|w| w.window_id == "market") {
            m.eve_x = 1480;
            m.eve_y = 200;
            m.preview_on_canvas = true;
        }
        let cols = detect_studio_collisions(&doc, SimSceneMode::Space, &[], true);
        assert!(
            !cols.iter().any(|c| c.a_label == "市场" || c.b_label == "市场"),
            "OnDemand preview windows must not pollute core collision checks"
        );

        // 调整 fittingWnd 位置并写回：位置更新，但 openWindows 保持 false 且不删除原有模态键
        if let Some(f) = doc.windows.iter_mut().find(|w| w.window_id == "fittingWnd") {
            f.eve_x = 360;
            f.eve_y = 180;
            f.open = true; // 模拟内存值被设为 true，但写入时应忽略 OnDemand 的 openWindows
        }
        apply_studio_document(
            &doc,
            &StudioApplyOptions {
                char_targets: vec![char_path.clone()],
                apply_window_layout: true,
                ..StudioApplyOptions::default()
            },
            &backups,
            false,
        )
        .expect("apply doc");

        let raw_after = decode_dat_json(&char_path).expect("decode after");
        let win_sec = find_section(raw_after.as_object().unwrap(), "windows").unwrap();
        let pos_map = find_unwrapped(win_sec, "windowSizesAndPositions_1")
            .and_then(JsonValue::as_object)
            .unwrap();
        let open_map = read_bool_map(find_unwrapped(win_sec, "openWindows"));

        let fit_pos = pos_map
            .get("bytes:fittingWnd")
            .and_then(|v| v.get("tuple"))
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(fit_pos[0].as_i64(), Some(360));
        assert_eq!(fit_pos[1].as_i64(), Some(180));
        assert_eq!(open_map.get("fittingWnd").copied(), Some(false));
        assert!(pos_map.contains_key("bytes:marketbuyaction"));
        assert!(open_map.contains_key("marketbuyaction"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn eve_profiles_crud_is_independent_and_lossless() {
        let dir = std::env::temp_dir().join(format!("exbuddy-eve-profiles-{}", uuid::Uuid::new_v4()));
        let doc = EveStudioDocument {
            neocom_width: 52,
            notification_badge_offset: (1200, 24),
            ..EveStudioDocument::default()
        };
        save_eve_profile(&dir, "prof-1", "虫洞扫描方案", &doc).expect("save");
        let list = list_eve_profiles(&dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "prof-1");
        assert_eq!(list[0].name, "虫洞扫描方案");
        let (name, loaded) = load_eve_profile(&dir, "prof-1")
            .expect("load")
            .expect("exists");
        assert_eq!(name, "虫洞扫描方案");
        assert_eq!(loaded.neocom_width, 52);
        assert_eq!(loaded.notification_badge_offset, (1200, 24));
        delete_eve_profile(&dir, "prof-1").expect("delete");
        assert!(list_eve_profiles(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_overview_split_and_round_trip_preserves_tabs_by_window_instance_id() {
        let dir =
            std::env::temp_dir().join(format!("exbuddy-multi-ov-test-{}", uuid::Uuid::new_v4()));
        let backups = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();
        let char_path = dir.join("core_char_1.dat");
        let user_path = dir.join("core_user_1.dat");

        let base_char = json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": {
                    "tuple": ["long:134429433263547062", {
                        "bytes:overview": { "tuple": [1476, 190, 566, 700, 2048, 1204] }
                    }]
                },
                "bytes:openWindows": { "tuple": ["long:134429433263547062", { "bytes:overview": true }] }
            }
        });
        let base_user = json!({
            "bytes:overview": {
                "bytes:overviewProfilePresets": { "tuple": ["long:134429433263547062", {}] },
                "bytes:tabsettings_new": {
                    "tuple": ["long:134429433263547062", {
                        "int:0": {
                            "bytes:name": "utf8:航行",
                            "bytes:overview": "utf8:航行",
                            "bytes:bracket": "bytes:_BracketFilterShowAll",
                            "bytes:color": { "tuple": [0.5, 0.9, 0.9] }
                        }
                    }]
                }
            }
        });
        fs::write(&char_path, round_trip_encode(&base_char).unwrap()).unwrap();
        fs::write(&user_path, round_trip_encode(&base_user).unwrap()).unwrap();

        let mut doc = load_studio_document(Some(&char_path), Some(&user_path), None).unwrap();
        doc.apply_fleet_warfare_multi_overview_template();
        assert_eq!(doc.user.ov_tabs.len(), 10);
        assert_eq!(doc.user.ov_tabs_by_window.len(), 10);
        for k in 1..10 {
            let id = overview_window_id(k);
            assert!(
                doc.windows.iter().any(|w| w.window_id == id && w.open),
                "expected active window {id}"
            );
        }

        apply_studio_document(
            &doc,
            &StudioApplyOptions {
                char_targets: vec![char_path.clone()],
                user_targets: vec![user_path.clone()],
                apply_overview: true,
                ..StudioApplyOptions::default()
            },
            &backups,
            false,
        )
        .expect("apply multi-overview");

        let reloaded = load_studio_document(Some(&char_path), Some(&user_path), None).unwrap();
        assert_eq!(reloaded.user.ov_tabs.len(), 10);
        assert_eq!(
            reloaded.user.ov_tabs_by_window,
            (0..10).map(|i| vec![i]).collect::<Vec<_>>()
        );
        for k in 1..10 {
            let id = overview_window_id(k);
            assert!(reloaded.windows.iter().any(|w| w.window_id == id && w.open));
        }
        assert_eq!(reloaded.user.ov_tabs[0].name, "旗舰超旗");
        assert_eq!(reloaded.user.ov_tabs[0].overview_preset, "会战·旗舰超旗");

        // 验证保留原有 tabsettings_new 里的 color 字段
        let raw_user = decode_dat_json(&user_path).unwrap();
        let ov_sec = find_section(raw_user.as_object().unwrap(), "overview").unwrap();
        let tab0 = find_unwrapped(ov_sec, "tabsettings_new")
            .and_then(|v| v.get("int:0"))
            .and_then(JsonValue::as_object)
            .unwrap();
        assert!(tab0.contains_key("bytes:color"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trip_encode_rejects_non_dict_top_level_key() {
        let corrupted = json!({
            "bytes:ui": {},
            "bytes:enableWindowBlur": { "tuple": ["long:134429433263547062", true] }
        });
        let err = round_trip_encode(&corrupted).expect_err("must reject non-dict top-level key");
        assert!(err.contains("enableWindowBlur"));
    }

    #[test]
    fn apply_hud_qol_and_suppress_preserve_native_eve_types() {
        let dir =
            std::env::temp_dir().join(format!("exbuddy-types-test-{}", uuid::Uuid::new_v4()));
        let backups = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();
        let char_path = dir.join("core_char_1.dat");
        let user_path = dir.join("core_user_1.dat");

        let base_char = json!({
            "bytes:ui": {
                "bytes:shipHudNew_healthDisplayMode": { "tuple": ["long:134429433263547062", "bytes:proportional"] }
            },
            "bytes:enableWindowBlur": {},
            "bytes:windows": {}
        });
        let base_user = json!({
            "bytes:ui": {
                "bytes:cameraOffset": { "tuple": ["long:134429433263547062", 0] }
            },
            "bytes:suppress": {
                "bytes:suppress.AskQuitGame": { "tuple": ["long:134429433263547062", 6] },
                "bytes:suppress.TradeShipWarning": { "tuple": ["long:134429433263547062", 1] }
            }
        });
        fs::write(&char_path, round_trip_encode(&base_char).unwrap()).unwrap();
        fs::write(&user_path, round_trip_encode(&base_user).unwrap()).unwrap();

        let mut doc = load_studio_document(Some(&char_path), Some(&user_path), None).unwrap();
        assert_eq!(doc.health_display_mode, 0);
        doc.enable_window_blur = true;
        doc.health_display_mode = 1;
        doc.user.cam_offset = 0.0;
        doc.user
            .suppress_flags
            .insert("suppress.AskQuitGame".to_owned(), true);
        doc.user
            .suppress_flags
            .insert("suppress.TradeShipWarning".to_owned(), true);
        doc.user
            .suppress_flags
            .insert("suppress.ConConfirmCreateContract".to_owned(), true);

        let rep = apply_studio_document(
            &doc,
            &StudioApplyOptions {
                char_targets: vec![char_path.clone()],
                user_targets: vec![user_path.clone()],
                apply_hud_camera_qol: true,
                apply_suppress: true,
                ..StudioApplyOptions::default()
            },
            &backups,
            false,
        )
        .expect("apply should succeed without corrupting types");
        assert_eq!(rep.char_updated, 1);
        assert_eq!(rep.user_updated, 1);
        assert!(rep.skipped.is_empty());

        let c_raw = decode_dat_json(&char_path).unwrap();
        assert!(
            c_raw["bytes:enableWindowBlur"].is_object(),
            "top-level enableWindowBlur must stay a dict"
        );
        assert_eq!(
            c_raw["bytes:ui"]["bytes:shipHudNew_healthDisplayMode"]["tuple"][1].as_str(),
            Some("bytes:exact")
        );

        let u_raw = decode_dat_json(&user_path).unwrap();
        assert_eq!(
            u_raw["bytes:ui"]["bytes:cameraOffset"]["tuple"][1].as_i64(),
            Some(0)
        );
        assert_eq!(
            u_raw["bytes:suppress"]["bytes:suppress.AskQuitGame"]["tuple"][1].as_i64(),
            Some(6)
        );
        assert_eq!(
            u_raw["bytes:suppress"]["bytes:suppress.TradeShipWarning"]["tuple"][1].as_i64(),
            Some(1)
        );
        assert_eq!(
            u_raw["bytes:suppress"]["bytes:suppress.ConConfirmCreateContract"]["tuple"][1].as_i64(),
            Some(6)
        );

        let reloaded = load_studio_document(Some(&char_path), Some(&user_path), None).unwrap();
        assert_eq!(reloaded.health_display_mode, 1);
        assert!(reloaded.enable_window_blur);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_load_and_apply_round_trips_prefs_ini_with_backup() {
        let dir =
            std::env::temp_dir().join(format!("exbuddy-studio-prefs-{}", uuid::Uuid::new_v4()));
        let backups = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();
        let prefs_path = dir.join("prefs.ini");
        let orig = "clusterMode=LOCAL\r\nclusterName=RIVENDELL@RIVENDELL\r\ndebug=0\r\ndecimal=.\r\ndigit=,\r\neulaagreed=0\r\nhost=0\r\ninputhost=localhost\r\nlanguageID=EN\r\nmachoNet.acceptThreadCount=20\r\nnewbie=1\r\nport=26000";
        fs::write(&prefs_path, orig).unwrap();

        let char_path = dir.join("core_char_1.dat");
        fs::write(&char_path, round_trip_encode(&json!({"bytes:windows": {}})).unwrap()).unwrap();

        let mut doc = load_studio_document(Some(&char_path), None, None).unwrap();
        assert_eq!(doc.prefs_ini_path.as_deref(), Some(prefs_path.as_path()));
        assert_eq!(doc.prefs.language_id, "EN");

        doc.prefs.language_id = "ZH".to_owned();
        let rep = apply_studio_document(
            &doc,
            &StudioApplyOptions {
                apply_prefs_ini: true,
                ..StudioApplyOptions::default()
            },
            &backups,
            false,
        )
        .expect("apply prefs.ini only");
        assert_eq!(rep.char_updated, 0);
        assert_eq!(rep.user_updated, 0);
        assert!(!rep.public_updated);
        assert!(rep.prefs_updated);
        assert!(rep.skipped.is_empty());

        let updated = fs::read_to_string(&prefs_path).unwrap();
        assert_eq!(updated, orig.replace("languageID=EN", "languageID=ZH"));

        let snap_dir = backups.join(&rep.backup_name);
        let restored = crate::backup::restore_snapshot(&snap_dir, &dir, false)
            .expect("restore snapshot with prefs.ini");
        assert_eq!(restored, 1);
        assert_eq!(fs::read_to_string(&prefs_path).unwrap(), orig);

        let _ = fs::remove_dir_all(&dir);
    }
}
