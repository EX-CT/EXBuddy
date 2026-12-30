//! EXBuddy 统一数据落盘目录规划。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// EXBuddy 数据根目录及其全部标准子目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    root: PathBuf,
}

impl DataPaths {
    /// 以指定根目录构建路径集合。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 从环境变量解析默认目录（优先 `%LOCALAPPDATA%\EXBuddy`，回退 `.exbuddy-data`）。
    pub fn default_from_env() -> Self {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
            && !local_app_data.is_empty()
        {
            return Self::new(PathBuf::from(local_app_data).join("EXBuddy"));
        }
        Self::new(PathBuf::from(".exbuddy-data"))
    }

    /// 若设置了自定义目录则使用自定义目录，否则使用系统默认目录。
    pub fn resolve(custom_data_dir: Option<&str>) -> Self {
        match custom_data_dir.map(str::trim).filter(|s| !s.is_empty()) {
            Some(dir) => Self::new(dir),
            None => Self::default_from_env(),
        }
    }

    /// 根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 主配置文件 `config.json`。
    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.json")
    }

    /// 运行时状态缓存 `state.json`。
    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// 对外统一标准化目录 `unified/`。
    pub fn unified_dir(&self) -> PathBuf {
        self.root.join("unified")
    }

    /// 统一聊天目录 `unified/chat/`。
    pub fn unified_chat_dir(&self) -> PathBuf {
        self.unified_dir().join("chat")
    }

    /// 按频道归档的聊天目录 `unified/chat/by-channel/`。
    pub fn unified_chat_channels_dir(&self) -> PathBuf {
        self.unified_chat_dir().join("by-channel")
    }

    /// 统一战斗记录目录 `unified/combat/`。
    pub fn unified_combat_dir(&self) -> PathBuf {
        self.unified_dir().join("combat")
    }

    /// 按会话归档的战斗记录目录 `unified/combat/sessions/`。
    pub fn unified_combat_sessions_dir(&self) -> PathBuf {
        self.unified_combat_dir().join("sessions")
    }

    /// EVE Settings Manager 快照备份目录 `backups/eve-settings/`。
    pub fn backups_eve_settings_dir(&self) -> PathBuf {
        self.root.join("backups").join("eve-settings")
    }

    /// 用户自有总览 YAML 备份目录 `backups/overview/`。
    pub fn backups_overview_dir(&self) -> PathBuf {
        self.root.join("backups").join("overview")
    }

    /// EXBuddy 自身运行日志目录 `logs/`。
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// 幂等创建全部标准目录。
    pub fn ensure_dirs(&self) -> io::Result<()> {
        for dir in [
            self.root.clone(),
            self.unified_dir(),
            self.unified_chat_dir(),
            self.unified_chat_channels_dir(),
            self.unified_combat_dir(),
            self.unified_combat_sessions_dir(),
            self.backups_eve_settings_dir(),
            self.backups_overview_dir(),
            self.logs_dir(),
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// 检测目录是否可写（写入并删除一个临时探测文件）。
    pub fn check_writable(&self) -> bool {
        if self.ensure_dirs().is_err() {
            return false;
        }
        let probe = self.root.join(format!(".write-probe-{}", uuid::Uuid::new_v4()));
        match fs::write(&probe, b"ok") {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_dirs_creates_full_layout() {
        let base = std::env::temp_dir().join(format!("exbuddy-paths-test-{}", uuid::Uuid::new_v4()));
        let paths = DataPaths::new(&base);
        paths.ensure_dirs().expect("ensure_dirs should succeed");

        assert!(paths.unified_chat_channels_dir().is_dir());
        assert!(paths.unified_combat_sessions_dir().is_dir());
        assert!(paths.backups_eve_settings_dir().is_dir());
        assert!(paths.backups_overview_dir().is_dir());
        assert!(paths.logs_dir().is_dir());
        assert!(paths.check_writable());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_prefers_non_empty_custom_dir() {
        let paths = DataPaths::resolve(Some("  D:\\EXBuddyData  "));
        assert_eq!(paths.root(), Path::new("D:\\EXBuddyData"));
        assert_eq!(paths.config_file(), Path::new("D:\\EXBuddyData").join("config.json"));
    }
}
