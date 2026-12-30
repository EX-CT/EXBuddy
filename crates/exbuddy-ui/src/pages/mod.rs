//! 主控制台页面枚举与各页面渲染模块（按单一职责拆分，清晰好找）。

pub mod environment;
pub mod sections;
pub mod slots_presets;
pub mod studio;

/// 左侧导航对应的页面（10 项：外壳层与 EVE 配置工作台清晰分离，系统区含「关于」页）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    /// 账号槽位与 EXBuddy 外壳浮窗预设（默认首页）。
    #[default]
    SlotsPresets,
    /// 实时 DPS 曲线浮窗（类 PyEveLiveDPS）。
    DpsGraph,
    /// 中文输入法修复与光标跟随。
    ImeFix,
    /// 性能调度、驱动限帧与音量跟随。
    PerformanceAudio,
    /// EVE 配置工作台（可视化画布 + 总览与多窗分屏 + 画质操控音量 + 游戏快捷键 + 下发与回滚）。
    EveStudio,
    /// 频道互通清单与可选密码本。
    Channels,
    /// 统一日志采集与 SDE 词库。
    LogsSde,
    /// MCP 双向中转枢纽。
    McpBridge,
    /// 环境自检与通用系统设置（合并原「环境自检」与「通用设置」）。
    EnvironmentSystem,
    /// 关于 EXBuddy（版本、EX-CT 仓库、合规声明与致谢）。
    About,
}

impl Page {
    /// 全部导航页（按左侧栏顺序）。
    pub const ALL: [Self; 10] = [
        Self::SlotsPresets,
        Self::DpsGraph,
        Self::ImeFix,
        Self::PerformanceAudio,
        Self::EveStudio,
        Self::Channels,
        Self::LogsSde,
        Self::McpBridge,
        Self::EnvironmentSystem,
        Self::About,
    ];

    /// 左侧栏视觉分组名。
    pub fn group(self) -> &'static str {
        match self {
            Self::SlotsPresets | Self::DpsGraph | Self::ImeFix | Self::PerformanceAudio => {
                "多开核心"
            }
            Self::EveStudio | Self::Channels => "EVE 游戏配置",
            Self::LogsSde | Self::McpBridge => "中转与数据",
            Self::EnvironmentSystem | Self::About => "系统",
        }
    }

    /// 导航显示名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::SlotsPresets => "槽位与浮窗",
            Self::DpsGraph => "实时 DPS 曲线",
            Self::ImeFix => "输入法修复",
            Self::PerformanceAudio => "性能与控音",
            Self::EveStudio => "EVE 配置工作台",
            Self::Channels => "频道与密码本",
            Self::LogsSde => "日志与词库",
            Self::McpBridge => "MCP 中转枢纽",
            Self::EnvironmentSystem => "环境与系统",
            Self::About => "关于",
        }
    }
}
