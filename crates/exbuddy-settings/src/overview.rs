//! 用户自有总览 YAML 管理（绝不强塞第三方预设）。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

/// 一个本地总览 YAML 文件记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewFile {
    /// 文件名。
    pub name: String,
    /// 完整路径。
    pub path: PathBuf,
    /// 字节大小。
    pub size_bytes: u64,
    /// 修改时间。
    pub modified_text: String,
}

/// 列出用户 `Documents\EVE\Overview` 下的全部 `.yaml` 总览文件。
pub fn list_overview_files(overview_dir: &Path) -> Vec<OverviewFile> {
    let Ok(entries) = fs::read_dir(overview_dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_yaml = p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
        if !is_yaml {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified_text = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: DateTime<Local> = t.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            })
            .unwrap_or_default();
        files.push(OverviewFile {
            name: entry.file_name().to_string_lossy().into_owned(),
            path: p,
            size_bytes: meta.len(),
            modified_text,
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// 将指定总览 YAML 备份到 EXBuddy 的 `backups/overview/`。
pub fn backup_overview(src: &Path, backup_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(backup_dir).map_err(|e| format!("创建总览备份目录失败: {e}"))?;
    let fname = src
        .file_name()
        .ok_or_else(|| "无效总览文件名".to_owned())?
        .to_string_lossy();
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let dst = backup_dir.join(format!("{stamp}-{fname}"));
    fs::copy(src, &dst).map_err(|e| format!("备份总览失败: {e}"))?;
    Ok(dst)
}
