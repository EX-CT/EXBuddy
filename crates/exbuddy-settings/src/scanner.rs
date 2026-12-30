//! 深度扫描 `%LOCALAPPDATA%\CCP\EVE` 下的服务器、Launcher Profile 与 `.dat` 配置列表。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

/// `.dat` 文件类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatKind {
    /// 账号级设置 `core_user_<id>.dat`。
    User,
    /// 角色级设置 `core_char_<id>.dat`。
    Char,
}

/// 单个 `.dat` 设置文件条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatFileEntry {
    /// 提取出的数字 ID 字符串。
    pub id_str: String,
    /// 账号级或角色级。
    pub kind: DatKind,
    /// 文件完整路径。
    pub path: PathBuf,
    /// 文件字节大小。
    pub size_bytes: u64,
    /// 最后修改时间文本。
    pub modified_text: String,
    /// 最后修改时间的 Unix 秒级时间戳（用于智能推断账号与角色归属）。
    #[serde(default)]
    pub modified_unix_secs: u64,
    /// 可选缓存角色名（通过 ESI 识别）。
    pub display_name: Option<String>,
}

/// 某个服务器下的一个 Launcher Profile（如 `settings_Default`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveProfileDir {
    /// 目录名。
    pub name: String,
    /// 完整路径。
    pub path: PathBuf,
    /// 账号级 `.dat`。
    pub user_dats: Vec<DatFileEntry>,
    /// 角色级 `.dat`。
    pub char_dats: Vec<DatFileEntry>,
}

/// 单个服务器目录（欧服/国服/测试服）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveServerCatalog {
    /// 服务器目录名。
    pub server_name: String,
    /// 完整路径。
    pub path: PathBuf,
    /// 该服务器下发现的全部 Profile。
    pub profiles: Vec<EveProfileDir>,
}

fn parse_dat_entry(path: PathBuf) -> Option<DatFileEntry> {
    let fname = path.file_name()?.to_string_lossy();
    let lower = fname.to_ascii_lowercase();
    let (kind, rest) = if let Some(r) = lower.strip_prefix("core_user_") {
        (DatKind::User, r)
    } else {
        let r = lower.strip_prefix("core_char_")?;
        (DatKind::Char, r)
    };
    let id_str = rest.strip_suffix(".dat")?.trim();
    if id_str.is_empty() || !id_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let meta = fs::metadata(&path).ok()?;
    let modified_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let modified_text = meta
        .modified()
        .ok()
        .map(|t| {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_else(|| "未知".to_owned());

    Some(DatFileEntry {
        id_str: id_str.to_owned(),
        kind,
        path,
        size_bytes: meta.len(),
        modified_text,
        modified_unix_secs,
        display_name: None,
    })
}

/// 扫描 `%LOCALAPPDATA%\CCP\EVE` 返回全部服务器、Profile 及 `.dat` 详情。
pub fn scan_eve_settings(settings_root: &Path) -> Vec<EveServerCatalog> {
    if !settings_root.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(settings_root) else {
        return Vec::new();
    };
    let mut catalogs = Vec::new();

    for entry in entries.flatten() {
        let server_path = entry.path();
        if !server_path.is_dir() {
            continue;
        }
        let server_name = entry.file_name().to_string_lossy().into_owned();
        let Ok(sub_entries) = fs::read_dir(&server_path) else {
            continue;
        };
        let mut profiles = Vec::new();

        for sub in sub_entries.flatten() {
            let p = sub.path();
            if !p.is_dir() {
                continue;
            }
            let pname = sub.file_name().to_string_lossy().into_owned();
            if !pname.to_ascii_lowercase().starts_with("settings_") {
                continue;
            }
            let mut user_dats = Vec::new();
            let mut char_dats = Vec::new();
            if let Ok(files) = fs::read_dir(&p) {
                for f in files.flatten() {
                    if let Some(item) = parse_dat_entry(f.path()) {
                        match item.kind {
                            DatKind::User => user_dats.push(item),
                            DatKind::Char => char_dats.push(item),
                        }
                    }
                }
            }
            user_dats.sort_by(|a, b| a.id_str.cmp(&b.id_str));
            char_dats.sort_by(|a, b| a.id_str.cmp(&b.id_str));
            profiles.push(EveProfileDir {
                name: pname,
                path: p,
                user_dats,
                char_dats,
            });
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        if !profiles.is_empty() {
            catalogs.push(EveServerCatalog {
                server_name,
                path: server_path,
                profiles,
            });
        }
    }

    catalogs.sort_by(|a, b| a.server_name.cmp(&b.server_name));
    catalogs
}

/// 根据同目录下 `core_char_*.dat` 与 `core_user_*.dat` 最后修改时间的邻近度智能推断归属。
///
/// 仅对已有 ESI `display_name` 的角色返回推荐（避免把纯数字 ID 误写入角色表）。
/// 返回 `user_id -> Vec<(character_name, abs_delta_secs)>`（按差值升序）。
pub fn infer_account_character_links(
    catalogs: &[EveServerCatalog],
    max_delta_secs: u64,
) -> BTreeMap<String, Vec<(String, u64)>> {
    let mut out: BTreeMap<String, Vec<(String, u64)>> = BTreeMap::new();
    for srv in catalogs {
        for prof in &srv.profiles {
            if prof.user_dats.is_empty() {
                continue;
            }
            for ch in &prof.char_dats {
                let Some(name) = ch
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if ch.modified_unix_secs == 0 {
                    continue;
                }
                let best = prof
                    .user_dats
                    .iter()
                    .filter(|u| u.modified_unix_secs > 0)
                    .map(|u| (u.id_str.as_str(), u.modified_unix_secs.abs_diff(ch.modified_unix_secs)))
                    .min_by_key(|(_, d)| *d);
                if let Some((uid, delta)) = best
                    && delta <= max_delta_secs
                {
                    let list = out.entry(uid.to_owned()).or_default();
                    if !list.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        list.push((name.to_owned(), delta));
                    }
                }
            }
        }
    }
    for list in out.values_mut() {
        list.sort_by_key(|(_, d)| *d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_dat(id: &str, kind: DatKind, ts: u64, name: Option<&str>) -> DatFileEntry {
        DatFileEntry {
            id_str: id.to_owned(),
            kind,
            path: PathBuf::from(format!("{id}.dat")),
            size_bytes: 100,
            modified_text: String::new(),
            modified_unix_secs: ts,
            display_name: name.map(str::to_owned),
        }
    }

    #[test]
    fn infers_account_character_links_by_timestamp_proximity() {
        let catalogs = vec![EveServerCatalog {
            server_name: "tq".to_owned(),
            path: PathBuf::from("tq"),
            profiles: vec![EveProfileDir {
                name: "settings_Default".to_owned(),
                path: PathBuf::from("tq/settings_Default"),
                user_dats: vec![
                    mk_dat("28881532", DatKind::User, 10_000, None),
                    mk_dat("31375741", DatKind::User, 20_000, None),
                ],
                char_dats: vec![
                    mk_dat("1", DatKind::Char, 10_034, Some("Vardal")),
                    mk_dat("2", DatKind::Char, 20_040, Some("AltA")),
                    mk_dat("3", DatKind::Char, 50_000, Some("TooFar")),
                    mk_dat("4", DatKind::Char, 10_010, None), // 无 ESI 角色名应跳过
                ],
            }],
        }];

        let inferred = infer_account_character_links(&catalogs, 180);
        assert_eq!(
            inferred.get("28881532").cloned(),
            Some(vec![("Vardal".to_owned(), 34)])
        );
        assert_eq!(
            inferred.get("31375741").cloned(),
            Some(vec![("AltA".to_owned(), 40)])
        );
    }
}
