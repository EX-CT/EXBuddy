//! EXBuddy 主控制台窗口视图：延续 EXFA 的顶栏 + 三栏战术驾驶舱 + 底栏布局。

use std::sync::mpsc::Sender;

use exbuddy_bridge::PerfMetricView;
use exbuddy_core::{
    AppConfig, ChannelEntry, ConfigStore, DataPaths, EnvironmentReport, SlotAssignment,
};
use exbuddy_logs::{ChatMessage, CombatEvent, DiscoveredChatChannel, ScannedChatChannel};
use exbuddy_settings::{
    BackupSnapshot, EveGroupsCache, EveProfileMeta, EveServerCatalog, EveStudioDocument,
    OverviewFile, SimSceneMode, StudioApplyOptions, build_vk_tuple, delete_eve_profile,
    eve_cmd_label_zh, list_eve_profiles, load_eve_profile, save_eve_profile, vk_tuple_to_label,
};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::{
    brand_lockup, kv_row, mini, section, severity_color, slot_minimap, status_tag,
};
use crate::pages::{Page, environment, sections, slots_presets, studio};
use crate::theme::{self, colors};

const LEFT_RAIL_W: f32 = 204.;
const RIGHT_RAIL_W: f32 = 280.;

/// 主界面触发的运行时指令（由 `exbuddy-app` 消费执行）。
#[derive(Debug, Clone)]
pub enum UiCommand {
    /// 配置已更新，请重新同步 DWM 缩略图、热键、输入法修复、音量跟随与 MCP 状态。
    ConfigChanged,
    /// 打开或隐藏通用透明浮窗。
    ToggleOverlay,
    /// 打开或隐藏独立实时 DPS 曲线浮窗（类 PyEveLiveDPS）。
    ToggleDpsOverlay,
    /// 重置实时 DPS 曲线与峰值统计。
    ResetDpsStats,
    /// 向实时 DPS 曲线注入 30 秒模拟波形用于预览。
    DemoDpsBurst,
    /// 向通用浮窗推送一条测试消息。
    PushTestOverlay,
    /// 触发第一个在线槽位或默认槽位的测试闪烁。
    TriggerTestAlert,
    /// 立即应用或还原显卡驱动限帧。
    ApplyFrameCap {
        /// 是否启用。
        enabled: bool,
        /// 目标帧率。
        fps: u32,
    },
    /// 刷新 EVE Settings `.dat` 扫描、备份快照与总览清单。
    RefreshSettingsCatalog,
    /// 请求通过公开 ESI 解析角色 ID 对应名称。
    ResolveEsiNames,
    /// 执行全量克隆或精细同步。
    RunSettingsSync {
        /// 源 `.dat` 文件路径。
        source: std::path::PathBuf,
        /// 目标 `.dat` 文件路径列表。
        targets: Vec<std::path::PathBuf>,
        /// 是否使用 `blue-marshal` 精细模块同步。
        selective: bool,
    },
    /// 对选中账号 `core_user_*.dat` 套用土豆画质预设。
    ApplyPotatoGraphics {
        /// 目标 `core_user_*.dat` 文件路径列表。
        targets: Vec<std::path::PathBuf>,
    },
    /// 一键回滚指定快照。
    RestoreSnapshot {
        /// 快照目录路径。
        snapshot_dir: std::path::PathBuf,
        /// 目标 EVE 配置目录。
        target_profile_dir: std::path::PathBuf,
    },
    /// 将当前战斗日志会话导出副本打开所在目录。
    OpenUnifiedDir,
    /// 从 CCP 官方 ESI 动态同步总览实体组中文词典。
    SyncEveGroupsEsi {
        /// 当前总览预设中未命中的未知实体组 ID（优先拉取）。
        extra_unknown_ids: Vec<i64>,
    },
    /// 安全备份并批量写入 EVE Studio 文档（角色 `.dat` / 账号 `.dat` / `core_public__.yaml`）。
    ApplyEveStudio {
        /// 模拟器完整文档。
        doc: Box<EveStudioDocument>,
        /// 目标文件与模块勾选选项。
        opts: StudioApplyOptions,
    },
    /// 立即检查远端更新（Cloudflare 镜像优先，失败回退 GitHub）。
    CheckForUpdates,
    /// 开始下载并校验指定 Release 的单文件更新包，成功后自动热替换重启。
    StartUpdateDownload(exbuddy_core::ReleaseInfo),
    /// 使用系统默认浏览器打开外部 HTTP/HTTPS 链接。
    OpenExternalUrl(String),
}

/// 当前正在按键录入的热键目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCaptureTarget {
    /// EVE 游戏内命令（写入 `studio.doc.user.custom_cmds`）。
    EveCommand(String),
    /// EXBuddy 主循环组向前切窗。
    ExBuddyCycleForward,
    /// EXBuddy 主循环组向后切窗。
    ExBuddyCycleBackward,
    /// EXBuddy 指定槽位直达热键。
    ExBuddySlotDirect(String),
    /// EXBuddy 显示/隐藏全部缩略图。
    ExBuddyToggleHide,
    /// EXBuddy 最小化全部客户端。
    ExBuddyMinimizeAll,
    /// EXBuddy 唤起回复中转输入条。
    ExBuddyReplyBar,
    /// EXBuddy 拉回主屏重置位置。
    ExBuddyResetPositions,
}

/// 模拟器内部子页签（总览与多窗分屏已整合回配置工作台，可随独立 EVE 方案一键保存与下发）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StudioTab {
    /// 交互式桌面布局画布。
    #[default]
    Canvas,
    /// 总览与多总览分窗（支持大团战十几个独立总览窗）。
    Overview,
    /// 画质、分辨率、UI 缩放与音量。
    DisplayAudio,
    /// 弹窗屏蔽与快捷键。
    SuppressShortcuts,
    /// 三步下发到游戏与历史快照回滚。
    BatchApply,
}

/// 画布当前选中的对象。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioSelectedTarget {
    /// EVE 游戏内窗口。
    EveWindow(String),
    /// EXBuddy 账号槽位缩略图。
    ExBuddySlot(String),
    /// EXBuddy 功能窗槽位（第 4 格）。
    ExBuddyUtility,
    /// EVE 锁定目标条锚点（`ui.targetOrigin`）。
    TargetAnchor,
    /// EVE 通知栏气泡位置（`notifications.notification_badge_offset`）。
    NotificationBadge,
    /// EVE 战斗伤害浮动消息框（`ui.damageMessages_config`）。
    DamageMessages,
    /// EVE 系统提示浮动消息框（`ui.generalMessages_config`）。
    GeneralMessages,
}

/// 右侧窗口快选清单的分页标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StudioWindowListTab {
    /// 常驻核心窗。
    #[default]
    Core,
    /// 按需临时窗。
    OnDemand,
}

/// 画布拖拽模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioDragMode {
    /// 整体平移。
    Move,
    /// 右下角缩放。
    ResizeBR,
}

/// 画布进行中的拖拽状态。
#[derive(Debug, Clone)]
pub struct StudioDragState {
    /// 被拖拽对象。
    pub target: StudioSelectedTarget,
    /// 平移或缩放。
    pub mode: StudioDragMode,
    /// 按下时鼠标窗口坐标 X。
    pub start_mouse_x: f32,
    /// 按下时鼠标窗口坐标 Y。
    pub start_mouse_y: f32,
    /// 按下时目标矩形（EVE 逻辑坐标）。
    pub start_rect: (i64, i64, i64, i64),
    /// 本次拖拽是否实际移动。
    pub moved: bool,
}

/// 「窗口与设置模拟器」完整 UI 状态。
pub struct StudioUiState {
    /// 当前子页签。
    pub tab: StudioTab,
    /// 当前预览场景（太空 / 进站 / 组队 / 全部）。
    pub scene: SimSceneMode,
    /// 是否显示 HUD 安全避让区。
    pub show_hud_zones: bool,
    /// 是否在画布叠加 EXBuddy 浮窗。
    pub show_exbuddy_overlays: bool,
    /// 是否显示通知栏与浮动消息锚点（通知气泡 / 伤害消息 / 系统消息）。
    pub show_message_anchors: bool,
    /// 是否启用 0px 磁吸。
    pub snap_enabled: bool,
    /// 是否高亮显示碰撞。
    pub show_collisions: bool,
    /// 当前画布选中对象。
    pub selected: Option<StudioSelectedTarget>,
    /// 右侧窗口快选清单分页。
    pub window_list_tab: StudioWindowListTab,
    /// 进行中的鼠标拖拽。
    pub drag: Option<StudioDragState>,
    /// 当前编辑的文档。
    pub doc: EveStudioDocument,
    /// 已保存的独立 EVE 配置方案列表（与 EXBuddy 外壳槽位预设松耦合）。
    pub eve_profiles: Vec<EveProfileMeta>,
    /// 当前加载的 EVE 配置方案 ID（`None` 表示尚未另存）。
    pub active_eve_profile_id: Option<String>,
    /// 当前加载的 EVE 配置方案显示名。
    pub active_eve_profile_name: String,
    /// 是否已从磁盘加载真实数据。
    pub loaded: bool,
    /// 是否有未写入磁盘的改动。
    pub dirty: bool,
    /// 动态实体组中文词典（支持 ESI 同步）。
    pub groups_cache: EveGroupsCache,
    /// 是否正在同步 ESI。
    pub esi_syncing: bool,
    /// 当前总览子页选中的预设索引。
    pub selected_ov_preset_idx: usize,
    /// 当前总览工坊选中的实体分类（`0` 表示「未知/其他 ID」）。
    pub selected_ov_category_id: i64,
    /// 是否展开游戏内置的 `DefaultPreset_*` 总览预设（默认隐藏噪音）。
    pub show_default_ov_presets: bool,
    /// 顶栏是否展开「从本机导入」抽屉（只读吸取，不与下发目标混淆）。
    pub show_import_drawer: bool,
    /// 总览工坊独立写回的目标账号 `.dat` 列表。
    pub ov_apply_user_targets: Vec<std::path::PathBuf>,
    /// 当前快捷键子页选中的分类。
    pub shortcut_category: &'static str,
    /// 批量写入目标角色 `.dat` 列表。
    pub apply_char_targets: Vec<std::path::PathBuf>,
    /// 批量写入目标账号 `.dat` 列表。
    pub apply_user_targets: Vec<std::path::PathBuf>,
    /// 批量写入：窗口布局与界面。
    pub apply_window_layout: bool,
    /// 批量写入：随带自动收纳公共频道。
    pub apply_stack_public_chats: bool,
    /// 批量写入：总览设置。
    pub apply_overview: bool,
    /// 批量写入：操控、特效与弹窗静默（合并大项）。
    pub apply_controls_fx_suppress: bool,
    /// 批量写入：战斗特效。
    pub apply_combat_fx: bool,
    /// 批量写入：弹窗屏蔽。
    pub apply_suppress: bool,
    /// 批量写入：EVE 游戏内快捷键。
    pub apply_shortcuts: bool,
    /// 批量写入：HUD / 镜头 / 本地紧凑等体验设置。
    pub apply_hud_camera_qol: bool,
    /// 批量写入克隆源账号快捷键。
    pub clone_shortcuts: bool,
    /// 批量写入克隆源角色 Neocom 按钮顺序。
    pub clone_neocom: bool,
    /// 批量写入克隆源角色战斗伤害消息配置。
    pub clone_damage_msg: bool,
    /// 批量写入克隆源角色信息栏折叠状态（`ui.InfoPanelModes_*`）。
    pub clone_info_panels: bool,
    /// 批量写入 `core_public__.yaml`。
    pub apply_public_yaml: bool,
    /// 批量写入 `prefs.ini`（客户端语言与分隔符）。
    pub apply_prefs_ini: bool,
    /// 只读检测到的 EVE 启动器语言（如 `ZH` / `EN`）。
    pub launcher_language_hint: Option<String>,
}

impl StudioUiState {
    /// 创建初始状态并读取本地实体组缓存。
    pub fn new(groups_cache_path: &std::path::Path) -> Self {
        Self {
            tab: StudioTab::Canvas,
            scene: SimSceneMode::Space,
            show_hud_zones: true,
            show_exbuddy_overlays: true,
            show_message_anchors: true,
            snap_enabled: true,
            show_collisions: true,
            selected: Some(StudioSelectedTarget::EveWindow("locations".to_owned())),
            window_list_tab: StudioWindowListTab::Core,
            drag: None,
            doc: EveStudioDocument::default(),
            eve_profiles: Vec::new(),
            active_eve_profile_id: None,
            active_eve_profile_name: "本机实时配置".to_owned(),
            loaded: false,
            dirty: false,
            groups_cache: EveGroupsCache::load_or_builtin(groups_cache_path),
            esi_syncing: false,
            selected_ov_preset_idx: 0,
            selected_ov_category_id: 6,
            show_default_ov_presets: false,
            show_import_drawer: false,
            ov_apply_user_targets: Vec::new(),
            shortcut_category: "装备与超载",
            apply_char_targets: Vec::new(),
            apply_user_targets: Vec::new(),
            apply_window_layout: true,
            apply_stack_public_chats: true,
            apply_overview: true,
            apply_controls_fx_suppress: false,
            apply_combat_fx: false,
            apply_suppress: false,
            apply_shortcuts: false,
            apply_hud_camera_qol: false,
            clone_shortcuts: false,
            clone_neocom: false,
            clone_damage_msg: false,
            clone_info_panels: false,
            apply_public_yaml: false,
            apply_prefs_ini: false,
            launcher_language_hint: None,
        }
    }
}

/// 主控制台应用状态。
pub struct ExBuddyApp {
    /// 当前页面。
    pub active_page: Page,
    /// 当前内存配置。
    pub config: AppConfig,
    /// 配置持久化存储。
    pub config_store: ConfigStore,
    /// 是否允许写盘。
    pub config_writable: bool,
    /// 统一数据目录集合。
    pub data_paths: DataPaths,
    /// 最新一次环境自检报告。
    pub env_report: EnvironmentReport,
    /// 当前实时槽位绑定状态（M2）。
    pub live_assignments: Vec<SlotAssignment>,
    /// 各在线客户端资源占用（M3）。
    pub perf_metrics: Vec<PerfMetricView>,
    /// 检测到的主显卡厂商描述（M3）。
    pub gpu_vendor_label: String,
    /// 显卡驱动限帧状态文字（M3）。
    pub frame_cap_status: String,
    /// 扫描到的 EVE 设置目录详情（M3）。
    pub settings_catalog: Vec<EveServerCatalog>,
    /// 历史备份快照列表（M3）。
    pub backup_snapshots: Vec<BackupSnapshot>,
    /// 用户自有总览 YAML 列表（M3）。
    pub overview_files: Vec<OverviewFile>,
    /// 选中的源 `.dat` 路径（设置管家页）。
    pub sync_source_dat: Option<std::path::PathBuf>,
    /// 选中的目标 `.dat` 路径列表（设置管家页）。
    pub sync_targets_dat: Vec<std::path::PathBuf>,
    /// 最近战斗事件预览（M4）。
    pub recent_combat: Vec<CombatEvent>,
    /// 最近聊天消息预览（M4）。
    pub recent_chat: Vec<ChatMessage>,
    /// 发现的非私聊频道列表（M4）。
    pub discovered_channels: Vec<DiscoveredChatChannel>,
    /// 从历史 `Chatlogs` 文件头自动汇总的频道与已加入角色清单。
    pub scanned_channels: Vec<ScannedChatChannel>,
    /// 当前在线 WebSocket 客户端数（M5）。
    pub ws_client_count: usize,
    /// MCP 服务实际监听状态（M5）。
    pub mcp_listening_addr: Option<String>,
    /// 频道添加表单：频道名。
    pub ch_name_input: Entity<InputState>,
    /// 频道添加表单：密码（选填，直接保存在 config.json）。
    pub ch_pass_input: Entity<InputState>,
    /// 频道添加表单：备注（选填）。
    pub ch_note_input: Entity<InputState>,
    /// 「EVE 窗口与全量设置模拟器」状态。
    pub studio: StudioUiState,
    /// 用于快捷键录入的根窗口焦点句柄。
    pub hotkey_focus: gpui::FocusHandle,
    /// 当前正在等待键盘录入的热键目标。
    pub capturing_key: Option<KeyCaptureTarget>,
    /// 自动更新实时状态。
    pub update_status: exbuddy_core::UpdateStatus,
    /// 最近一次保存提示或错误。
    pub status_notice: Option<(String, bool)>,
    /// 运行时指令通道（由 `exbuddy-app` 注入）。
    ui_cmd_tx: Option<Sender<UiCommand>>,
}

impl ExBuddyApp {
    /// 构建主控制台视图并执行首次环境自检。
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        config: AppConfig,
        config_store: ConfigStore,
        config_writable: bool,
        data_paths: DataPaths,
        initial_notice: Option<(String, bool)>,
    ) -> Self {
        let env_report = exbuddy_win32::eve_paths::collect_environment_report(&data_paths);
        let scanned_channels =
            exbuddy_logs::scan_chatlog_channels(&env_report.chatlogs.path, 300);
        let gpu_vendor_label = exbuddy_win32::frame_cap::detect_gpu_vendor()
            .label_zh()
            .to_owned();
        let settings_catalog =
            exbuddy_settings::scan_eve_settings(&env_report.eve_settings_root);
        let backup_snapshots =
            exbuddy_settings::list_snapshots(&data_paths.backups_eve_settings_dir());
        let overview_files =
            exbuddy_settings::list_overview_files(&env_report.overview_dir.path);

        let ch_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("频道名，例如：联盟预警 / 军团刷怪"));
        let ch_pass_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("进房密码（选填，公共频道留空）"));
        let ch_note_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("备注（选填，例如：主号有权限）"));
        let groups_cache_path = data_paths.root().join("eve-groups-cache.json");
        let mut studio = StudioUiState::new(&groups_cache_path);
        studio.eve_profiles = list_eve_profiles(&data_paths.root().join("eve-profiles"));
        let hotkey_focus = cx.focus_handle();

        Self {
            active_page: Page::SlotsPresets,
            config,
            config_store,
            config_writable,
            data_paths,
            env_report,
            live_assignments: Vec::new(),
            perf_metrics: Vec::new(),
            gpu_vendor_label,
            frame_cap_status: "未接管".to_owned(),
            settings_catalog,
            backup_snapshots,
            overview_files,
            sync_source_dat: None,
            sync_targets_dat: Vec::new(),
            recent_combat: Vec::new(),
            recent_chat: Vec::new(),
            discovered_channels: Vec::new(),
            scanned_channels,
            ws_client_count: 0,
            mcp_listening_addr: None,
            ch_name_input,
            ch_pass_input,
            ch_note_input,
            studio,
            hotkey_focus,
            capturing_key: None,
            update_status: exbuddy_core::UpdateStatus::Idle,
            status_notice: initial_notice,
            ui_cmd_tx: None,
        }
    }

    /// 从输入框添加或更新一条频道密码备忘（密码可选，直接保存进 `config.json`）。
    pub fn add_custom_channel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.ch_name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.status_notice = Some(("请输入频道名称".to_owned(), true));
            return;
        }
        let pass_raw = self.ch_pass_input.read(cx).value().trim().to_owned();
        let note_raw = self.ch_note_input.read(cx).value().trim().to_owned();
        let password = (!pass_raw.is_empty()).then_some(pass_raw);
        let note = if note_raw.is_empty() {
            if password.is_some() {
                "加密自定义频道".to_owned()
            } else {
                "自定义频道".to_owned()
            }
        } else {
            note_raw.clone()
        };
        let name_cmp = name.clone();
        self.mutate_config(|c| {
            if let Some(existing) = c
                .general
                .channels
                .iter_mut()
                .find(|ch| ch.name.eq_ignore_ascii_case(&name_cmp))
            {
                if password.is_some() {
                    existing.password = password;
                }
                if !note_raw.is_empty() {
                    existing.note = note_raw;
                }
                existing.share_across_slots = true;
                existing.subscribe_logs = true;
            } else {
                c.general.channels.push(ChannelEntry {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: name.clone(),
                    eve_channel_id: None,
                    note,
                    password,
                    share_across_slots: true,
                    subscribe_logs: true,
                    has_saved_password: false,
                });
            }
        });
        self.ch_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.ch_pass_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.ch_note_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.status_notice = Some((format!("已保存频道「{name}」"), false));
    }

    /// 把选中的频道名预填进密码表单，方便直接补填进房密码。
    pub fn prefill_channel_form(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_owned = name.to_owned();
        self.ch_name_input
            .update(cx, |s, cx| s.set_value(name_owned.clone(), window, cx));
        self.ch_pass_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.status_notice = Some((
            format!("已填入频道「{name_owned}」，输入密码后点「保存」即可"),
            false,
        ));
    }

    /// 重新扫描 EVE `Chatlogs` 文件头，更新已识别频道与已加入角色清单。
    pub fn refresh_scanned_channels(&mut self) {
        self.scanned_channels =
            exbuddy_logs::scan_chatlog_channels(&self.env_report.chatlogs.path, 300);
        let custom_count = self.scanned_channels.iter().filter(|c| c.is_custom).count();
        self.status_notice = Some((
            format!("已重新扫描聊天日志，识别到 {custom_count} 个自定义频道"),
            false,
        ));
    }

    /// 绑定运行时指令发送端。
    pub fn set_command_sender(&mut self, tx: Sender<UiCommand>) {
        self.ui_cmd_tx = Some(tx);
    }

    /// 发送一条运行时指令。
    pub fn emit_command(&self, cmd: UiCommand) {
        if let Some(tx) = &self.ui_cmd_tx {
            let _ = tx.send(cmd);
        }
    }

    /// 切换页面；首次进入「EVE 配置工作台」或「总览工坊」时刷新独立方案列表并载入本机默认 `.dat`。
    pub fn set_page(&mut self, page: Page) {
        self.active_page = page;
        if matches!(page, Page::EveStudio) {
            self.refresh_eve_profiles();
            if !self.studio.loaded {
                self.load_studio_from_defaults();
            }
        } else if page == Page::Channels {
            self.scanned_channels =
                exbuddy_logs::scan_chatlog_channels(&self.env_report.chatlogs.path, 300);
        }
    }

    /// 刷新独立的 EVE 配置方案目录。
    pub fn refresh_eve_profiles(&mut self) {
        let dir = self.data_paths.root().join("eve-profiles");
        self.studio.eve_profiles = list_eve_profiles(&dir);
    }

    /// 保存当前 EVE 工作台文档到独立的 EVE 配置方案（若未绑定 ID 则自动新建）。
    pub fn save_active_eve_profile(&mut self) {
        let dir = self.data_paths.root().join("eve-profiles");
        let id = self
            .studio
            .active_eve_profile_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let name = if self.studio.active_eve_profile_id.is_some()
            && !self.studio.active_eve_profile_name.trim().is_empty()
        {
            self.studio.active_eve_profile_name.clone()
        } else {
            format!("EVE 方案 {}", self.studio.eve_profiles.len() + 1)
        };
        match save_eve_profile(&dir, &id, &name, &self.studio.doc) {
            Ok(()) => {
                self.studio.active_eve_profile_id = Some(id);
                self.studio.active_eve_profile_name = name.clone();
                self.studio.dirty = false;
                self.refresh_eve_profiles();
                self.status_notice = Some((format!("已保存独立 EVE 配置方案「{name}」"), false));
            }
            Err(err) => {
                self.status_notice = Some((format!("保存 EVE 方案失败: {err}"), true));
            }
        }
    }

    /// 新建或克隆一份独立的 EVE 配置方案并立即落盘。
    pub fn create_new_eve_profile(&mut self, clone_current: bool) {
        let dir = self.data_paths.root().join("eve-profiles");
        let id = uuid::Uuid::new_v4().to_string();
        let next_idx = self.studio.eve_profiles.len() + 1;
        let name = if clone_current {
            format!("{} 副本", self.studio.active_eve_profile_name)
        } else {
            format!("EVE 方案 {next_idx}")
        };
        let mut doc = if clone_current {
            self.studio.doc.clone()
        } else {
            let mut d = self.studio.doc.clone();
            d.apply_recommended_template();
            d
        };
        doc.recompute_desktop();
        match save_eve_profile(&dir, &id, &name, &doc) {
            Ok(()) => {
                self.studio.doc = doc;
                self.studio.active_eve_profile_id = Some(id);
                self.studio.active_eve_profile_name = name.clone();
                self.studio.dirty = false;
                self.refresh_eve_profiles();
                self.status_notice = Some((
                    format!(
                        "已{} EVE 配置方案「{name}」（独立于 EXBuddy 槽位预设）",
                        if clone_current { "克隆" } else { "新建" }
                    ),
                    false,
                ));
            }
            Err(err) => {
                self.status_notice = Some((format!("创建 EVE 方案失败: {err}"), true));
            }
        }
    }

    /// 按 ID 加载一份独立的 EVE 配置方案（不影响 EXBuddy 外壳槽位预设）。
    pub fn load_eve_profile_by_id(&mut self, id: &str) {
        let dir = self.data_paths.root().join("eve-profiles");
        match load_eve_profile(&dir, id) {
            Ok(Some((name, mut doc))) => {
                if doc.prefs_ini_path.is_none() {
                    let candidate = doc
                        .public_yaml_path
                        .as_deref()
                        .and_then(|p| p.parent())
                        .map(|d| d.join("prefs.ini"))
                        .filter(|p| p.is_file())
                        .or_else(|| self.studio.doc.prefs_ini_path.clone().filter(|p| p.is_file()))
                        .or_else(|| {
                            self.settings_catalog
                                .first()
                                .and_then(|s| s.profiles.first())
                                .map(|p| p.path.join("prefs.ini"))
                                .filter(|p| p.is_file())
                        });
                    doc.prefs_ini_path = candidate;
                }
                self.studio.doc = doc;
                self.studio.launcher_language_hint =
                    exbuddy_settings::detect_eve_launcher_language();
                self.studio.active_eve_profile_id = Some(id.to_owned());
                self.studio.active_eve_profile_name = name.clone();
                self.studio.loaded = true;
                self.studio.dirty = false;
                self.studio.selected_ov_preset_idx = 0;
                self.status_notice = Some((format!("已切换至 EVE 配置方案「{name}」"), false));
            }
            Ok(None) => {
                self.status_notice = Some(("未找到该 EVE 配置方案文件".to_owned(), true));
            }
            Err(err) => {
                self.status_notice = Some((format!("加载 EVE 方案失败: {err}"), true));
            }
        }
    }

    /// 删除当前选中的独立 EVE 配置方案。
    pub fn delete_active_eve_profile(&mut self) {
        let Some(id) = self.studio.active_eve_profile_id.clone() else {
            return;
        };
        let old_name = self.studio.active_eve_profile_name.clone();
        let dir = self.data_paths.root().join("eve-profiles");
        match delete_eve_profile(&dir, &id) {
            Ok(()) => {
                self.studio.active_eve_profile_id = None;
                self.studio.active_eve_profile_name = "本机实时配置".to_owned();
                self.refresh_eve_profiles();
                self.status_notice = Some((format!("已删除 EVE 配置方案「{old_name}」"), false));
            }
            Err(err) => {
                self.status_notice = Some((format!("删除 EVE 方案失败: {err}"), true));
            }
        }
    }

    /// 启动一次键盘快捷键录入。
    pub fn begin_key_capture(&mut self, target: KeyCaptureTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing_key = Some(target);
        window.focus(&self.hotkey_focus, cx);
        self.status_notice = Some(("请直接按下想要绑定的键盘组合键（按 Esc 取消）".to_owned(), false));
    }

    /// 直接设置 EXBuddy 某项热键（供 Mouse3/4/5 快捷按钮或键盘录入使用）。
    pub fn set_exbuddy_hotkey(&mut self, target: &KeyCaptureTarget, value: Option<String>) {
        self.mutate_config(|c| {
            let Some(p) = c.active_preset_mut() else {
                return;
            };
            match target {
                KeyCaptureTarget::ExBuddyCycleForward => {
                    if let Some(g) = p.cycle_groups.first_mut() {
                        g.forward_hotkey = value;
                    }
                }
                KeyCaptureTarget::ExBuddyCycleBackward => {
                    if let Some(g) = p.cycle_groups.first_mut() {
                        g.backward_hotkey = value;
                    }
                }
                KeyCaptureTarget::ExBuddySlotDirect(sid) => {
                    if let Some(s) = p.slots.iter_mut().find(|s| s.id == *sid) {
                        s.direct_hotkey = value;
                    }
                }
                KeyCaptureTarget::ExBuddyToggleHide => p.hotkeys.toggle_hide_all = value,
                KeyCaptureTarget::ExBuddyMinimizeAll => p.hotkeys.minimize_all = value,
                KeyCaptureTarget::ExBuddyReplyBar => p.hotkeys.open_reply_bar = value,
                KeyCaptureTarget::ExBuddyResetPositions => p.hotkeys.reset_positions = value,
                KeyCaptureTarget::EveCommand(_) => {}
            }
        });
    }

    /// 读取 EXBuddy 某项热键当前绑定字符串。
    pub fn get_exbuddy_hotkey(&self, target: &KeyCaptureTarget) -> Option<String> {
        let p = self.config.active_preset()?;
        match target {
            KeyCaptureTarget::ExBuddyCycleForward => p.cycle_groups.first()?.forward_hotkey.clone(),
            KeyCaptureTarget::ExBuddyCycleBackward => p.cycle_groups.first()?.backward_hotkey.clone(),
            KeyCaptureTarget::ExBuddySlotDirect(sid) => p.slots.iter().find(|s| s.id == *sid)?.direct_hotkey.clone(),
            KeyCaptureTarget::ExBuddyToggleHide => p.hotkeys.toggle_hide_all.clone(),
            KeyCaptureTarget::ExBuddyMinimizeAll => p.hotkeys.minimize_all.clone(),
            KeyCaptureTarget::ExBuddyReplyBar => p.hotkeys.open_reply_bar.clone(),
            KeyCaptureTarget::ExBuddyResetPositions => p.hotkeys.reset_positions.clone(),
            KeyCaptureTarget::EveCommand(_) => None,
        }
    }

    /// 切换某条 EXBuddy 热键的 `@global` / `@game` 作用域。
    pub fn toggle_exbuddy_hotkey_scope(&mut self, target: &KeyCaptureTarget) {
        let Some(cur) = self.get_exbuddy_hotkey(target) else {
            return;
        };
        let next = if let Some(base) = cur.strip_suffix("@game") {
            base.to_owned()
        } else if let Some(base) = cur.strip_suffix("@global") {
            format!("{base}@game")
        } else {
            format!("{cur}@game")
        };
        self.set_exbuddy_hotkey(target, Some(next));
    }

    fn handle_captured_keystroke(&mut self, ev: &gpui::KeyDownEvent) {
        let Some(target) = self.capturing_key.clone() else {
            return;
        };
        let ks = &ev.keystroke;
        let key_low = ks.key.trim().to_ascii_lowercase();
        if key_low == "escape" || key_low == "esc" {
            self.capturing_key = None;
            self.status_notice = Some(("已取消按键录入".to_owned(), false));
            return;
        }
        if matches!(key_low.as_str(), "control" | "ctrl" | "shift" | "alt" | "meta" | "super") {
            return;
        }

        match target {
            KeyCaptureTarget::EveCommand(ref cmd) => {
                if let Some(vks) = build_vk_tuple(
                    ks.modifiers.control,
                    ks.modifiers.alt,
                    ks.modifiers.shift,
                    &key_low,
                ) {
                    let lbl = vk_tuple_to_label(&vks);
                    self.studio.doc.user.custom_cmds.insert(cmd.clone(), vks);
                    self.studio.dirty = true;
                    self.capturing_key = None;
                    self.status_notice = Some((
                        format!("已录入 EVE 快捷键：{} → {lbl}", eve_cmd_label_zh(cmd)),
                        false,
                    ));
                }
            }
            ref ex_target => {
                let mut parts = Vec::new();
                if ks.modifiers.control {
                    parts.push("ctrl");
                }
                if ks.modifiers.alt {
                    parts.push("alt");
                }
                if ks.modifiers.shift {
                    parts.push("shift");
                }
                parts.push(key_low.as_str());
                let keep_game_scope = self
                    .get_exbuddy_hotkey(ex_target)
                    .is_some_and(|s| s.ends_with("@game"));
                let mut combo = parts.join("+");
                if keep_game_scope {
                    combo.push_str("@game");
                }
                if exbuddy_core::HotkeySpec::parse(&combo).is_some() {
                    self.set_exbuddy_hotkey(ex_target, Some(combo.clone()));
                    self.capturing_key = None;
                    self.status_notice = Some((format!("已绑定 EXBuddy 热键：{combo}"), false));
                } else {
                    self.status_notice = Some((format!("暂不支持该按键：{key_low}（Esc 取消）"), true));
                }
            }
        }
    }

    /// 按默认主力角色（优先 `Vardal`，其次首个 `.dat`）+ 首个账号 + `core_public__.yaml` 加载模拟器。
    pub fn load_studio_from_defaults(&mut self) {
        let mut char_pick: Option<std::path::PathBuf> = None;
        let mut user_pick: Option<std::path::PathBuf> = None;
        let mut yaml_pick: Option<std::path::PathBuf> = None;

        for srv in &self.settings_catalog {
            for prof in &srv.profiles {
                let candidate_yaml = prof.path.join("core_public__.yaml");
                if yaml_pick.is_none() && candidate_yaml.is_file() {
                    yaml_pick = Some(candidate_yaml);
                }
                if user_pick.is_none() {
                    user_pick = prof
                        .user_dats
                        .iter()
                        .find(|u| u.id_str == "28881532")
                        .or_else(|| prof.user_dats.first())
                        .map(|u| u.path.clone());
                }
                if char_pick.is_none() {
                    char_pick = prof
                        .char_dats
                        .iter()
                        .find(|c| {
                            c.id_str == "2121632255"
                                || c.display_name
                                    .as_deref()
                                    .is_some_and(|n| n.eq_ignore_ascii_case("Vardal"))
                        })
                        .or_else(|| prof.char_dats.first())
                        .map(|c| c.path.clone());
                }
            }
        }
        self.load_studio_sources(char_pick, user_pick, yaml_pick);
    }

    /// 按指定角色/账号/全局 YAML 路径重新载入模拟器文档。
    pub fn load_studio_sources(
        &mut self,
        char_path: Option<std::path::PathBuf>,
        user_path: Option<std::path::PathBuf>,
        yaml_path: Option<std::path::PathBuf>,
    ) {
        match exbuddy_settings::load_studio_document(
            char_path.as_deref(),
            user_path.as_deref(),
            yaml_path.as_deref(),
        ) {
            Ok(doc) => {
                if self.studio.apply_char_targets.is_empty()
                    && let Some(ref cp) = char_path
                {
                    self.studio.apply_char_targets.push(cp.clone());
                }
                if self.studio.apply_user_targets.is_empty()
                    && let Some(ref up) = user_path
                {
                    self.studio.apply_user_targets.push(up.clone());
                }
                if self.studio.ov_apply_user_targets.is_empty()
                    && let Some(ref up) = user_path
                {
                    self.studio.ov_apply_user_targets.push(up.clone());
                }
                self.studio.doc = doc;
                self.studio.launcher_language_hint =
                    exbuddy_settings::detect_eve_launcher_language();
                self.studio.loaded = true;
                self.studio.dirty = false;
                self.studio.selected_ov_preset_idx = 0;
                self.status_notice = Some(("已加载本机 EVE 配置到窗口模拟器".to_owned(), false));
            }
            Err(err) => {
                self.status_notice = Some((format!("加载模拟器失败: {err}"), true));
            }
        }
    }

    /// 更新在线槽位分配列表。
    pub fn set_live_assignments(&mut self, assignments: Vec<SlotAssignment>) {
        self.live_assignments = assignments;
    }

    /// 重新执行环境自检并同步刷新设置目录。
    pub fn refresh_environment(&mut self) {
        self.env_report = exbuddy_win32::eve_paths::collect_environment_report(&self.data_paths);
        self.settings_catalog =
            exbuddy_settings::scan_eve_settings(&self.env_report.eve_settings_root);
        self.backup_snapshots =
            exbuddy_settings::list_snapshots(&self.data_paths.backups_eve_settings_dir());
        self.overview_files =
            exbuddy_settings::list_overview_files(&self.env_report.overview_dir.path);
        self.scanned_channels =
            exbuddy_logs::scan_chatlog_channels(&self.env_report.chatlogs.path, 300);
        self.status_notice = Some(("环境体检已完成".to_owned(), false));
    }

    /// 修改配置并原子写盘，同时通知运行时模块热更新。
    pub fn mutate_config(&mut self, edit: impl FnOnce(&mut AppConfig)) {
        edit(&mut self.config);
        self.config.normalize();
        if !self.config_writable {
            self.status_notice = Some(("配置处于只读保护模式（未写入磁盘）".to_owned(), true));
            return;
        }
        match self.config_store.save(&self.config) {
            Ok(()) => {
                self.status_notice = Some(("配置已保存".to_owned(), false));
                self.emit_command(UiCommand::ConfigChanged);
            }
            Err(err) => {
                tracing::error!(error = %err, "保存配置失败");
                self.status_notice = Some((format!("保存失败: {err}"), true));
            }
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preset_name = self
            .config
            .active_preset()
            .map(|p| p.name.as_str())
            .unwrap_or("无");
        let slot_count = self
            .config
            .active_preset()
            .map(|p| p.slots.len())
            .unwrap_or(0);
        let client_count = self.live_assignments.len();
        let mcp_tag = self
            .mcp_listening_addr
            .as_deref()
            .map(|a| format!("MCP {a}"))
            .unwrap_or_else(|| "MCP 未启动".to_owned());
        let facts = format!(
            "v{} · 预设「{preset_name}」· 槽位 {slot_count} · 在线 {client_count} · {mcp_tag}",
            env!("CARGO_PKG_VERSION")
        );
        let data_root = self.data_paths.root().to_path_buf();

        div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(px(32.))
            .flex_none()
            .px(px(8.))
            .gap(px(10.))
            .bg(colors::panel())
            .border_b_1()
            .border_color(colors::line())
            .child(brand_lockup())
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(colors::dim())
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(facts),
            )
            .child(div().flex_1())
            .child({
                let sev = self.env_report.summary_severity();
                let (env_lbl, env_col) = match sev {
                    exbuddy_core::CheckSeverity::Ok => ("环境: 健康", colors::ok()),
                    exbuddy_core::CheckSeverity::Warn => ("环境: 注意", colors::warn()),
                    exbuddy_core::CheckSeverity::Error => ("环境: 异常", colors::bad()),
                    exbuddy_core::CheckSeverity::Info => ("环境: 提示", colors::info()),
                };
                div()
                    .id("hdr-env-status")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_page(Page::EnvironmentSystem);
                        cx.notify();
                    }))
                    .child(status_tag(env_lbl, env_col))
            })
            .when_some(
                match &self.update_status {
                    exbuddy_core::UpdateStatus::Available { release, .. } => {
                        Some(release.tag.clone())
                    }
                    _ => None,
                },
                |el, tag| {
                    el.child(
                        div()
                            .id("hdr-update-badge")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_page(Page::About);
                                cx.notify();
                            }))
                            .child(status_tag(format!("新版本 {tag}"), colors::accent2())),
                    )
                },
            )
            .child(
                mini("hdr-dps", "DPS 曲线").on_click(cx.listener(|this, _, _, cx| {
                    this.emit_command(UiCommand::ToggleDpsOverlay);
                    cx.notify();
                })),
            )
            .child(
                mini("hdr-overlay", "通用浮窗").on_click(cx.listener(|this, _, _, cx| {
                    this.emit_command(UiCommand::ToggleOverlay);
                    cx.notify();
                })),
            )
            .child(
                mini("hdr-recheck", "重新体检").on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_environment();
                    cx.notify();
                })),
            )
            .child(mini("hdr-open-data", "数据目录").on_click(move |_, _, _| {
                exbuddy_win32::shell::open_folder_in_explorer(&data_root);
            }))
    }

    fn left_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .id("left-nav-scroll")
            .flex()
            .flex_col()
            .gap(px(2.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut last_group = "";
        for page in Page::ALL {
            let group = page.group();
            if group != last_group {
                last_group = group;
                nav = nav.child(
                    div()
                        .px(px(6.))
                        .pt(if page == Page::SlotsPresets {
                            px(2.)
                        } else {
                            px(8.)
                        })
                        .pb(px(1.))
                        .text_size(px(10.))
                        .text_color(colors::dim())
                        .child(group),
                );
            }
            let active = self.active_page == page;
            nav = nav.child(
                div()
                    .id(gpui::SharedString::from(format!("nav-{page:?}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(2.))
                    .border_l_2()
                    .when(active, |el| {
                        el.border_color(colors::accent())
                            .bg(colors::selected())
                            .text_color(colors::accent2())
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |el| {
                        el.border_color(gpui::transparent_black())
                            .text_color(colors::fg())
                            .hover(|s| s.bg(colors::hover()).text_color(colors::accent2()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_page(page);
                        cx.notify();
                    }))
                    .child(div().flex_1().text_size(px(12.)).child(page.label()))
                    .when(
                        page == Page::About
                            && matches!(
                                self.update_status,
                                exbuddy_core::UpdateStatus::Available { .. }
                            ),
                        |el| {
                            el.child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(colors::accent2())
                                    .child("新版"),
                            )
                        },
                    ),
            );
        }

        let active_preset_id = &self.config.active_preset_id;
        let mut quick_presets = section(
            "槽位预设快切",
            Some(format!("{}", self.config.presets.len()).into()),
        );
        for preset in &self.config.presets {
            let id = preset.id.clone();
            let on = &preset.id == active_preset_id;
            quick_presets = quick_presets.child(
                div()
                    .id(gpui::SharedString::from(format!("rail-preset-{}", preset.id)))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(2.))
                    .when(on, |el| {
                        el.bg(colors::selected())
                            .text_color(colors::accent2())
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!on, |el| {
                        el.text_color(colors::muted())
                            .hover(|s| s.bg(colors::hover()).text_color(colors::fg()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mutate_config(|c| {
                            c.set_active_preset(&id);
                            c.sync_utility_slot_to_widget();
                        });
                        cx.notify();
                    }))
                    .child(div().text_size(px(11.5)).child(preset.name.clone()))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(if on { colors::accent() } else { colors::dim() })
                            .child(format!("{}槽", preset.slots.len())),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .w(px(LEFT_RAIL_W))
            .h_full()
            .flex_none()
            .p(px(6.))
            .gap(px(8.))
            .bg(colors::panel())
            .border_r_1()
            .border_color(colors::line())
            .child(nav)
            .child(quick_presets)
    }

    fn right_rail(&self) -> impl IntoElement {
        let r = &self.env_report;
        let g = &self.config.general;
        let active_preset = self.config.active_preset();
        let slots = active_preset
            .map(|p| p.slots.as_slice())
            .unwrap_or(&[]);
        let utility_slot = active_preset.map(|p| &p.utility_slot);

        let env_summary = section(
            "环境状态速览",
            Some(
                match r.summary_severity() {
                    exbuddy_core::CheckSeverity::Ok => "健康",
                    exbuddy_core::CheckSeverity::Warn => "注意",
                    exbuddy_core::CheckSeverity::Error => "异常",
                    exbuddy_core::CheckSeverity::Info => "提示",
                }
                .into(),
            ),
        )
        .child(kv_row(
            "UAC 权限",
            if r.uac_mismatch_count() > 0 {
                "不一致"
            } else if r.self_elevated {
                "管理员"
            } else {
                "标准"
            },
            Some(if r.uac_mismatch_count() > 0 {
                colors::bad()
            } else {
                colors::ok()
            }),
        ))
        .child(kv_row(
            "显示器 / DPI",
            format!(
                "{} 屏{}",
                r.monitors.len(),
                if r.has_mixed_dpi { " · 混合" } else { " · 一致" }
            ),
            Some(if r.has_mixed_dpi {
                colors::warn()
            } else {
                colors::ok()
            }),
        ))
        .child(kv_row(
            "日志采集流",
            format!("战斗 {} / 聊天 {}", self.recent_combat.len(), self.recent_chat.len()),
            Some(colors::info()),
        ))
        .child(kv_row(
            "EVE .dat",
            if r.eve_settings_exists {
                format!("{} 个服", r.eve_server_dirs.len())
            } else {
                "未发现".to_owned()
            },
            Some(if r.eve_settings_exists {
                colors::ok()
            } else {
                colors::warn()
            }),
        ))
        .child(kv_row(
            "统一数据盘",
            if r.unified_data_writable { "可读写" } else { "不可写" },
            Some(severity_color(if r.unified_data_writable {
                exbuddy_core::CheckSeverity::Ok
            } else {
                exbuddy_core::CheckSeverity::Error
            })),
        ));

        let minimap_card = section(
            "槽位布局微缩图",
            Some(format!("{} 槽 / {} 在线", slots.len(), self.live_assignments.len()).into()),
        )
        .child(slot_minimap(slots, utility_slot, &self.env_report.monitors));

        let flags_card = section("核心运行与中转态", None)
            .child(kv_row(
                "输入法修复",
                if g.ime_fix_enabled { "运行中" } else { "关闭" },
                Some(if g.ime_fix_enabled { colors::ok() } else { colors::dim() }),
            ))
            .child(kv_row(
                "音量跟随",
                if g.volume_follow_enabled {
                    format!("后台 {}%", g.background_volume_percent)
                } else {
                    "关闭".to_owned()
                },
                Some(if g.volume_follow_enabled { colors::ok() } else { colors::dim() }),
            ))
            .child(kv_row(
                "驱动限帧",
                if g.frame_cap_enabled {
                    format!("{} FPS", g.frame_cap_fps)
                } else {
                    "关闭".to_owned()
                },
                Some(if g.frame_cap_enabled { colors::accent2() } else { colors::dim() }),
            ))
            .child(kv_row(
                "WS 客户端",
                format!("{} 已连接", self.ws_client_count),
                Some(if self.ws_client_count > 0 { colors::ok() } else { colors::dim() }),
            ))
            .child(
                div().pt(px(2.)).flex().flex_row().gap(px(4.)).child(status_tag(
                    if g.mcp_allow_agent_write_settings {
                        "Agent 写设置: 允许"
                    } else {
                        "Agent 写设置: 锁定"
                    },
                    if g.mcp_allow_agent_write_settings {
                        colors::warn()
                    } else {
                        colors::ok()
                    },
                )),
            );

        div()
            .id("right-telemetry-rail")
            .flex()
            .flex_col()
            .w(px(RIGHT_RAIL_W))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .p(px(6.))
            .gap(px(6.))
            .bg(colors::panel())
            .border_l_1()
            .border_color(colors::line())
            .child(env_summary)
            .child(minimap_card)
            .child(flags_card)
    }

    fn footer(&self) -> impl IntoElement {
        let (text, color) = match &self.status_notice {
            Some((msg, true)) => (msg.clone(), colors::bad()),
            Some((msg, false)) => (msg.clone(), colors::accent2()),
            None => (
                "EXBuddy 严格遵守 EVE EULA · 零注入 · 零读内存 · 零输入广播".to_owned(),
                colors::muted(),
            ),
        };
        let save_label = if self.config_writable {
            "已保存"
        } else {
            "只读保护"
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(22.))
            .flex_none()
            .px(px(8.))
            .gap(px(8.))
            .bg(colors::panel())
            .border_t_1()
            .border_color(colors::line())
            .text_size(px(11.))
            .child(div().text_color(color).child(text))
            .child(
                div()
                    .text_color(colors::dim())
                    .child(format!(
                        "{save_label} · EX-CT · EXBuddy v{}",
                        env!("CARGO_PKG_VERSION")
                    )),
            )
    }
}

impl Render for ExBuddyApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: gpui::AnyElement = match self.active_page {
            Page::SlotsPresets => slots_presets::render(self, cx).into_any_element(),
            Page::DpsGraph => sections::render_dps_graph(self, cx).into_any_element(),
            Page::ImeFix => sections::render_ime_fix(self, cx).into_any_element(),
            Page::PerformanceAudio => {
                sections::render_performance_audio(self, cx).into_any_element()
            }
            Page::EveStudio => studio::render(self, cx).into_any_element(),
            Page::Channels => sections::render_channels(self, cx).into_any_element(),
            Page::LogsSde => sections::render_logs_sde(self, cx).into_any_element(),
            Page::McpBridge => sections::render_mcp_bridge(self, cx).into_any_element(),
            Page::EnvironmentSystem => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(environment::render(&self.env_report, cx))
                .child(sections::render_general_sections(self, cx))
                .into_any_element(),
            Page::About => sections::render_about(self, cx).into_any_element(),
        };

        div()
            .id("exbuddy-root")
            .track_focus(&self.hotkey_focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if this.capturing_key.is_some() {
                    cx.stop_propagation();
                    this.handle_captured_keystroke(ev);
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .font(theme::text_font())
            .text_xs()
            .line_height(px(16.))
            .bg(colors::bg())
            .text_color(colors::fg())
            .child(self.header(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.left_rail(cx))
                    .child(
                        div()
                            .id("main-scroll-area")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(10.))
                            .bg(colors::bg())
                            .child(content),
                    )
                    .when(
                        !matches!(self.active_page, Page::EveStudio),
                        |el| el.child(self.right_rail()),
                    ),
            )
            .child(self.footer())
    }
}
