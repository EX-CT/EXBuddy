//! `.dat` / `.yaml` / `.ini` 自动快照备份、列出历史快照与安全回滚（写入前强制检查 EVE 进程锁）。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use serde::{Deserialize, Serialize};

/// 单个备份快照描述。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSnapshot {
    /// 快照目录名。
    pub name: String,
    /// 快照目录完整路径。
    pub path: PathBuf,
    /// 备注标签。
    pub label: String,
    /// 包含的 `.dat` 文件数量。
    pub file_count: usize,
    /// 创建时间。
    pub created_at: String,
}

#[derive(Serialize, Deserialize)]
struct SnapshotMeta {
    label: String,
    created_at: String,
    file_count: usize,
}

/// 为指定 `.dat` 文件列表创建带时间戳的快照备份。
pub fn create_snapshot(
    backup_root: &Path,
    label: &str,
    files: &[PathBuf],
) -> Result<BackupSnapshot, String> {
    fs::create_dir_all(backup_root).map_err(|e| format!("创建备份根目录失败: {e}"))?;
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let dir_name = format!("snap-{stamp}-{}", &uuid::Uuid::new_v4().to_string()[..6]);
    let snap_dir = backup_root.join(&dir_name);
    fs::create_dir_all(&snap_dir).map_err(|e| format!("创建快照目录失败: {e}"))?;

    let mut copied = 0usize;
    for file in files {
        if file.is_file()
            && let Some(fname) = file.file_name()
        {
            fs::copy(file, snap_dir.join(fname))
                .map_err(|e| format!("备份 {} 失败: {e}", file.display()))?;
            copied += 1;
        }
    }

    let created_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let meta = SnapshotMeta {
        label: label.to_owned(),
        created_at: created_at.clone(),
        file_count: copied,
    };
    if let Ok(json) = serde_json::to_vec_pretty(&meta) {
        let _ = fs::write(snap_dir.join("meta.json"), json);
    }

    Ok(BackupSnapshot {
        name: dir_name,
        path: snap_dir,
        label: label.to_owned(),
        file_count: copied,
        created_at,
    })
}

fn is_managed_settings_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("dat")
            || e.eq_ignore_ascii_case("yaml")
            || e.eq_ignore_ascii_case("ini")
    })
}

/// 按时间倒序列出全部快照。
pub fn list_snapshots(backup_root: &Path) -> Vec<BackupSnapshot> {
    let Ok(entries) = fs::read_dir(backup_root) else {
        return Vec::new();
    };
    let mut list = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta: Option<SnapshotMeta> = fs::read_to_string(p.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        let file_count = meta.as_ref().map(|m| m.file_count).unwrap_or_else(|| {
            fs::read_dir(&p)
                .map(|rd| {
                    rd.flatten()
                        .filter(|f| is_managed_settings_file(&f.path()))
                        .count()
                })
                .unwrap_or(0)
        });
        list.push(BackupSnapshot {
            name: name.clone(),
            path: p,
            label: meta.as_ref().map(|m| m.label.clone()).unwrap_or(name),
            file_count,
            created_at: meta
                .as_ref()
                .map(|m| m.created_at.clone())
                .unwrap_or_default(),
        });
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.name.cmp(&a.name)));
    list
}

/// 将快照中的 `.dat`、`.yaml` 与 `.ini` 文件安全还原回目标 EVE 配置目录。
pub fn restore_snapshot(
    snapshot_dir: &Path,
    target_profile_dir: &Path,
    eve_running: bool,
) -> Result<usize, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截回滚写入（请先完全关闭所有客户端）".to_owned());
    }
    if !snapshot_dir.is_dir() || !target_profile_dir.is_dir() {
        return Err("快照目录或目标配置目录不存在".to_owned());
    }
    let mut restored = 0usize;
    let entries = fs::read_dir(snapshot_dir).map_err(|e| format!("读取快照失败: {e}"))?;
    for entry in entries.flatten() {
        let src = entry.path();
        if is_managed_settings_file(&src)
            && let Some(fname) = src.file_name()
        {
            fs::copy(&src, target_profile_dir.join(fname))
                .map_err(|e| format!("还原 {} 失败: {e}", fname.to_string_lossy()))?;
            restored += 1;
        }
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_and_restore_include_dat_and_yaml() {
        let base = std::env::temp_dir().join(format!("exbuddy-bak-test-{}", uuid::Uuid::new_v4()));
        let profile_dir = base.join("profile");
        let backup_root = base.join("backups");
        fs::create_dir_all(&profile_dir).unwrap();

        let dat = profile_dir.join("core_char_1.dat");
        let yaml = profile_dir.join("core_public__.yaml");
        let ini = profile_dir.join("prefs.ini");
        fs::write(&dat, b"orig-dat").unwrap();
        fs::write(&yaml, b"orig-yaml").unwrap();
        fs::write(&ini, b"languageID=ZH").unwrap();

        let snap = create_snapshot(
            &backup_root,
            "unit-test",
            &[dat.clone(), yaml.clone(), ini.clone()],
        )
        .expect("create_snapshot should succeed");
        assert_eq!(snap.file_count, 3);

        fs::write(&dat, b"mod-dat").unwrap();
        fs::write(&yaml, b"mod-yaml").unwrap();
        fs::write(&ini, b"languageID=EN").unwrap();

        let blocked = restore_snapshot(&snap.path, &profile_dir, true);
        assert!(blocked.is_err());

        let restored = restore_snapshot(&snap.path, &profile_dir, false)
            .expect("restore_snapshot should succeed");
        assert_eq!(restored, 3);
        assert_eq!(fs::read(&dat).unwrap(), b"orig-dat");
        assert_eq!(fs::read(&yaml).unwrap(), b"orig-yaml");
        assert_eq!(fs::read(&ini).unwrap(), b"languageID=ZH");

        let _ = fs::remove_dir_all(&base);
    }
}
