//! 环境自检中心（Environment Diagnostics）的纯数据结构。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 检查项严重程度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckSeverity {
    /// 正常。
    Ok,
    /// 信息提示。
    Info,
    /// 警告（建议处理）。
    Warn,
    /// 错误（影响核心功能）。
    Error,
}

/// 单个显示器的几何与 DPI 信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    /// 显示器设备名（如 `\\.\DISPLAY1`）。
    pub name: String,
    /// 显示器左上角 X（虚拟屏幕坐标）。
    pub x: i32,
    /// 显示器左上角 Y（虚拟屏幕坐标）。
    pub y: i32,
    /// 物理像素宽度。
    pub width: u32,
    /// 物理像素高度。
    pub height: u32,
    /// 工作区左上角 X。
    pub work_x: i32,
    /// 工作区左上角 Y。
    pub work_y: i32,
    /// 工作区宽度。
    pub work_w: u32,
    /// 工作区高度。
    pub work_h: u32,
    /// 横向有效 DPI（标准 100% 为 96）。
    pub dpi_x: u32,
    /// 缩放百分比（例如 100、125、150、200）。
    pub scale_percent: u32,
    /// 是否为主显示器。
    pub is_primary: bool,
}

/// 探测到的正在运行的 EVE 客户端窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningEveClient {
    /// 进程 ID。
    pub pid: u32,
    /// 顶层窗口句柄值。
    pub hwnd: isize,
    /// 窗口标题。
    pub title: String,
    /// 解析出的角色名（登录界面为 `None`）。
    pub character_name: Option<String>,
    /// 是否停留在登录/选人界面。
    pub is_login_screen: bool,
    /// 该客户端是否以管理员权限运行（权限不足无法读取时为 `None`）。
    pub is_elevated: Option<bool>,
}

/// EVE 客户端设置目录中的服务器子目录信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EveServerSettingsDir {
    /// 服务器目录名（如 `c_tq_tranquility` / `c_serenity`）。
    pub server_name: String,
    /// 完整路径。
    pub path: PathBuf,
    /// 识别到的 Launcher Profile 子目录列表（如 `settings_Default`）。
    pub profile_folders: Vec<String>,
    /// 账号级设置文件 `core_user_*.dat` 数量。
    pub user_dat_count: usize,
    /// 角色级设置文件 `core_char_*.dat` 数量。
    pub char_dat_count: usize,
}

/// 日志或总览目录体检结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFolderStatus {
    /// 目录完整路径。
    pub path: PathBuf,
    /// 目录是否存在。
    pub exists: bool,
    /// 文件数量（仅统计直接子文件）。
    pub file_count: usize,
    /// 最新文件修改时间（格式化本地时间）。
    pub latest_modified_text: Option<String>,
    /// 24 小时内是否有写入活动。
    pub recently_active: bool,
}

/// 一次完整环境自检报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentReport {
    /// 检查时间（`YYYY-MM-DD HH:MM:SS`）。
    pub checked_at: String,
    /// EXBuddy 自身是否以管理员权限运行。
    pub self_elevated: bool,
    /// 正在运行的 EVE 客户端列表。
    pub running_clients: Vec<RunningEveClient>,
    /// 当前显示器列表。
    pub monitors: Vec<MonitorInfo>,
    /// 多显示器之间是否存在混合 DPI 缩放。
    pub has_mixed_dpi: bool,
    /// EVE 文档根目录（如 `C:\Users\...\Documents\EVE`）。
    pub eve_documents_dir: PathBuf,
    /// `Gamelogs` 状态。
    pub gamelogs: LogFolderStatus,
    /// `Chatlogs` 状态。
    pub chatlogs: LogFolderStatus,
    /// `Overview` 总览目录状态。
    pub overview_dir: LogFolderStatus,
    /// `%LOCALAPPDATA%\CCP\EVE` 根目录。
    pub eve_settings_root: PathBuf,
    /// EVE 设置根目录是否存在。
    pub eve_settings_exists: bool,
    /// 发现的服务器设置目录列表。
    pub eve_server_dirs: Vec<EveServerSettingsDir>,
    /// EXBuddy 统一数据根目录。
    pub unified_data_root: PathBuf,
    /// 统一数据目录是否可写。
    pub unified_data_writable: bool,
}

impl EnvironmentReport {
    /// 统计「客户端以管理员运行、但 EXBuddy 不是管理员」的不匹配数量。
    pub fn uac_mismatch_count(&self) -> usize {
        if self.self_elevated {
            return 0;
        }
        self.running_clients
            .iter()
            .filter(|c| c.is_elevated == Some(true))
            .count()
    }

    /// 计算整体健康等级。
    pub fn summary_severity(&self) -> CheckSeverity {
        if self.uac_mismatch_count() > 0 || !self.unified_data_writable {
            return CheckSeverity::Error;
        }
        if self.has_mixed_dpi
            || !self.gamelogs.exists
            || !self.chatlogs.exists
            || !self.eve_settings_exists
        {
            return CheckSeverity::Warn;
        }
        CheckSeverity::Ok
    }
}
