//! 公开 ESI 角色 ID → 角色名解析与本地缓存。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// 角色 ID → 角色名本地磁盘缓存。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CharNameCache {
    /// 缓存映射。
    pub names: BTreeMap<String, String>,
}

impl CharNameCache {
    /// 从磁盘加载缓存（缺失时返回空表）。
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// 保存缓存到磁盘。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = serde_json::to_vec_pretty(self).map_err(|e| format!("序列化失败: {e}"))?;
        fs::write(path, json).map_err(|e| format!("写入角色名缓存失败: {e}"))
    }
}

#[derive(Deserialize)]
struct EsiResolvedItem {
    id: u64,
    name: String,
    category: String,
}

/// 批量向 CCP 公开 ESI `universe/names` 查询角色名（仅发送数字 ID，不泄露任何隐私）。
pub fn resolve_character_names(
    ids: &[String],
    cache: &mut CharNameCache,
) -> Result<usize, String> {
    let missing: Vec<u64> = ids
        .iter()
        .filter(|id| !cache.names.contains_key(*id))
        .filter_map(|id| id.parse::<u64>().ok())
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }

    let payload = serde_json::to_string(&missing).map_err(|e| e.to_string())?;
    let mut resp = ureq::post("https://esi.evetech.net/latest/universe/names/")
        .header("Content-Type", "application/json")
        .header("User-Agent", concat!("EXBuddy/", env!("CARGO_PKG_VERSION")))
        .send(payload.as_bytes())
        .map_err(|e| format!("ESI 查询失败: {e}"))?;

    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取 ESI 响应失败: {e}"))?;
    let items: Vec<EsiResolvedItem> =
        serde_json::from_str(&body).map_err(|e| format!("解析 ESI 响应失败: {e}"))?;

    let mut added = 0usize;
    for item in items {
        if item.category == "character" {
            cache.names.insert(item.id.to_string(), item.name);
            added += 1;
        }
    }
    Ok(added)
}
