//! `config.json` 的原子写入、加载、损坏隔离与未来版本保护。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use thiserror::Error;

use crate::config::{AppConfig, CURRENT_SCHEMA_VERSION};

/// 配置加载结果状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStatus {
    /// 正常读取已有配置。
    Loaded,
    /// 文件不存在，已生成并写入默认配置。
    CreatedDefault,
    /// 原文件损坏，已隔离备份到指定路径并使用默认配置。
    QuarantinedCorrupt(PathBuf),
}

/// 配置读写错误。
#[derive(Debug, Error)]
pub enum ConfigError {
    /// 文件系统 I/O 错误。
    #[error("配置 I/O 错误: {0}")]
    Io(#[from] io::Error),
    /// 序列化错误。
    #[error("配置 JSON 序列化错误: {0}")]
    Json(#[from] serde_json::Error),
    /// 配置文件来自更新版本，禁止覆盖。
    #[error("配置文件版本 ({found}) 高于当前支持版本 ({supported})，已进入只读保护模式")]
    UnsupportedFutureVersion {
        /// 文件中的版本号。
        found: u32,
        /// 当前程序支持的版本号。
        supported: u32,
    },
}

/// 负责持久化单个 `config.json` 的存储句柄。
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    /// 构建指定路径的配置存储。
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// 配置文件路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读取并归一化配置。
    pub fn load(&self) -> Result<(AppConfig, LoadStatus), ConfigError> {
        if !self.path.exists() {
            let cfg = AppConfig::new_default();
            self.save(&cfg)?;
            return Ok((cfg, LoadStatus::CreatedDefault));
        }

        let raw = fs::read_to_string(&self.path)?;
        let raw_value = serde_json::from_str::<serde_json::Value>(&raw).ok();
        if let Some(value) = &raw_value
            && let Some(version) = value.get("schema_version").and_then(|v| v.as_u64())
            && version > u64::from(CURRENT_SCHEMA_VERSION)
        {
            return Err(ConfigError::UnsupportedFutureVersion {
                found: version as u32,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }

        let missing_mcp_token = raw_value.as_ref().is_some_and(|v| {
            v.get("general")
                .and_then(|g| g.get("mcp_token"))
                .and_then(|t| t.as_str())
                .is_none_or(|s| s.trim().is_empty())
        });

        match serde_json::from_str::<AppConfig>(&raw) {
            Ok(mut cfg) => {
                cfg.normalize();
                if missing_mcp_token {
                    let _ = self.save(&cfg);
                }
                Ok((cfg, LoadStatus::Loaded))
            }
            Err(_) => {
                let backup = self.quarantine_corrupt()?;
                let cfg = AppConfig::new_default();
                self.save(&cfg)?;
                Ok((cfg, LoadStatus::QuarantinedCorrupt(backup)))
            }
        }
    }

    /// 原子写入配置（同目录临时文件 + flush + rename 替换）。
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut bytes = serde_json::to_vec_pretty(config)?;
        bytes.push(b'\n');

        let tmp = self
            .path
            .with_file_name(format!(".config-{}.tmp", uuid::Uuid::new_v4()));
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }

        // Windows 下 fs::rename 可能会在目标已存在时失败，先尝试直接覆盖，失败则先移开旧文件。
        if fs::rename(&tmp, &self.path).is_err() {
            if self.path.exists() {
                let bak = self.path.with_extension("json.bak");
                let _ = fs::remove_file(&bak);
                fs::rename(&self.path, &bak)?;
                if let Err(err) = fs::rename(&tmp, &self.path) {
                    let _ = fs::rename(&bak, &self.path);
                    let _ = fs::remove_file(&tmp);
                    return Err(err.into());
                }
                let _ = fs::remove_file(&bak);
            } else {
                let _ = fs::remove_file(&tmp);
                return Err(io::Error::other("无法原子替换配置文件").into());
            }
        }
        Ok(())
    }

    fn quarantine_corrupt(&self) -> io::Result<PathBuf> {
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let backup = self
            .path
            .with_file_name(format!("config.corrupt-{stamp}.json"));
        fs::rename(&self.path, &backup)?;
        Ok(backup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("exbuddy-cfg-test-{}", uuid::Uuid::new_v4()));
        let file = dir.join("config.json");
        (dir, file)
    }

    #[test]
    fn creates_default_when_missing_and_reloads() {
        let (dir, file) = temp_config_path();
        let store = ConfigStore::new(&file);

        let (cfg, status) = store.load().expect("load default");
        assert_eq!(status, LoadStatus::CreatedDefault);
        assert!(file.exists());

        let (reloaded, status2) = store.load().expect("reload");
        assert_eq!(status2, LoadStatus::Loaded);
        assert_eq!(reloaded, cfg);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quarantines_corrupt_json_and_recovers() {
        let (dir, file) = temp_config_path();
        fs::create_dir_all(&dir).unwrap();
        fs::write(&file, "{ invalid json !!!").unwrap();

        let store = ConfigStore::new(&file);
        let (cfg, status) = store.load().expect("quarantine & recover");
        match status {
            LoadStatus::QuarantinedCorrupt(backup) => assert!(backup.exists()),
            other => panic!("unexpected status: {other:?}"),
        }
        assert_eq!(cfg.presets.len(), 1);
        assert!(file.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn persists_generated_mcp_token_when_upgrading_old_config() {
        let (dir, file) = temp_config_path();
        fs::create_dir_all(&dir).unwrap();
        let legacy = r#"{"schema_version": 1, "general": {"mcp_enabled": true, "mcp_port": 17390}}"#;
        fs::write(&file, legacy).unwrap();

        let store = ConfigStore::new(&file);
        let (cfg1, status1) = store.load().expect("upgrade legacy config");
        assert_eq!(status1, LoadStatus::Loaded);
        assert!(!cfg1.general.mcp_token.is_empty());

        let (cfg2, _) = store.load().expect("reload upgraded config");
        assert_eq!(cfg1.general.mcp_token, cfg2.general.mcp_token);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_future_schema_version_without_overwriting() {
        let (dir, file) = temp_config_path();
        fs::create_dir_all(&dir).unwrap();
        let future = r#"{"schema_version": 999}"#;
        fs::write(&file, future).unwrap();

        let store = ConfigStore::new(&file);
        let err = store.load().expect_err("should reject future version");
        assert!(matches!(
            err,
            ConfigError::UnsupportedFutureVersion { found: 999, .. }
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), future);

        let _ = fs::remove_dir_all(&dir);
    }
}
