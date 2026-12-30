//! EVE 总览实体组（GroupID）动态词典、CCP ESI 中文同步与新版缺失实体审计。
//!
//! 设计原则：
//! - 绝不把实体组写死死板清单：未知 GroupID 永远无损保留为 `实体组 #<id>`；
//! - 内置常见分类与高频实体组作为离线兜底；
//! - 支持一键从 CCP 官方 ESI（`language=zh`）同步最新分类与实体组到本地 `eve-groups-cache.json`；
//! - 自动检测「某总览预设已涵盖该分类 ≥ 3 个实体组，但漏掉了分类中新增的其他实体组」。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use chrono::Local;
use serde::{Deserialize, Serialize};

/// 单个 EVE 实体组元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveGroupEntry {
    /// EVE `group_id`。
    pub id: i64,
    /// 中文名称（来自 ESI 或内置兜底）。
    pub name: String,
    /// 所属 `category_id`。
    pub category_id: i64,
}

/// 单个 EVE 实体分类元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveCategoryEntry {
    /// EVE `category_id`。
    pub id: i64,
    /// 分类中文名称。
    pub name: String,
    /// 该分类下全部已知 `group_id`。
    pub group_ids: Vec<i64>,
}

/// 本地缓存的动态实体组词典。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EveGroupsCache {
    /// 上次同步时间（空串表示纯内置兜底）。
    pub updated_at: String,
    /// `category_id -> EveCategoryEntry`。
    pub categories: BTreeMap<i64, EveCategoryEntry>,
    /// `group_id -> EveGroupEntry`。
    pub groups: BTreeMap<i64, EveGroupEntry>,
}

/// 核心总览相关分类（按常用度排序）。
pub const CORE_CATEGORIES: &[(i64, &str)] = &[
    (6, "舰船"),
    (18, "无人机"),
    (87, "铁骑舰载机"),
    (65, "昇威建筑"),
    (22, "可部署建筑"),
    (23, "恒星基地(POS)"),
    (40, "主权建筑"),
    (2, "天体"),
    (11, "NPC实体"),
];

/// 总览列项 ID 与中文名称映射。
pub const OVERVIEW_COLUMNS: &[(&str, &str)] = &[
    ("ICON", "图标"),
    ("TAG", "标签"),
    ("DISTANCE", "距离"),
    ("TYPE", "类型"),
    ("NAME", "名称"),
    ("ALLIANCE", "联盟"),
    ("CORPORATION", "军团"),
    ("VELOCITY", "速度"),
    ("ANGULARVELOCITY", "角速度"),
    ("TRANSVERSALVELOCITY", "横向速度"),
    ("RADIALVELOCITY", "径向速度"),
    ("FACTION", "势力"),
    ("MILITIA", "民兵"),
    ("SIZE", "信号半径"),
];

/// 将总览列项 ID 转为中文标签。
pub fn overview_column_label(col: &str) -> &str {
    OVERVIEW_COLUMNS
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(col))
        .map(|(_, v)| *v)
        .unwrap_or(col)
}

/// 将总览关系/状态 ID 转为中文标签（未知 ID 无损显示 `#<id>`）。
pub fn overview_state_label(state_id: i64) -> String {
    let s = match state_id {
        9 => "犯罪嫌疑(红骷髅)",
        10 => "交战限时(橙)",
        11 => "在舰队中",
        12 => "同军团",
        13 => "同联盟",
        14 => "良好声望(+)",
        15 => "极佳声望(++)",
        16 => "不良声望(-)",
        17 => "极差声望(--)",
        18 => "中立",
        19 => "安全等级低",
        20 => "嫌犯(黄骷髅)",
        21 => "在战争中",
        36 => "悬赏通缉",
        37 => "民兵敌人",
        44 => "民兵友军",
        45 => "己方",
        48 => "有限交战",
        49 => "被宣战目标",
        50 => "同势力",
        51 => "NPC势力",
        52 => "军团/联盟(友)",
        53 => "自由交战目标",
        66 => "低安嫌犯",
        68 => "海盗/无畏叛军",
        _ => return format!("状态 #{state_id}"),
    };
    s.to_owned()
}

impl EveGroupsCache {
    /// 构建内置离线兜底词典（覆盖高频总览实体组）。
    pub fn builtin() -> Self {
        let mut cache = Self {
            updated_at: String::new(),
            categories: BTreeMap::new(),
            groups: BTreeMap::new(),
        };

        for &(cat_id, cat_name) in CORE_CATEGORIES {
            cache.categories.insert(
                cat_id,
                EveCategoryEntry {
                    id: cat_id,
                    name: cat_name.to_owned(),
                    group_ids: Vec::new(),
                },
            );
        }

        const BUILTIN_GROUPS: &[(i64, i64, &str)] = &[
            // Category 6: 舰船
            (25, 6, "护卫舰"),
            (26, 6, "巡洋舰"),
            (27, 6, "战列舰"),
            (28, 6, "运输舰"),
            (29, 6, "太空舱"),
            (30, 6, "泰坦"),
            (31, 6, "穿梭机"),
            (237, 6, "轻型护卫舰"),
            (324, 6, "突击护卫舰"),
            (358, 6, "重型突击巡洋舰"),
            (380, 6, "深空运输舰"),
            (381, 6, "精英战列舰"),
            (419, 6, "战列巡洋舰"),
            (420, 6, "驱逐舰"),
            (463, 6, "采矿驳船"),
            (485, 6, "无畏舰"),
            (513, 6, "货舰"),
            (540, 6, "指挥舰"),
            (541, 6, "拦截舰"),
            (543, 6, "采掘者"),
            (547, 6, "航空母舰"),
            (659, 6, "超级航母"),
            (830, 6, "隐秘行动舰"),
            (831, 6, "截击舰"),
            (832, 6, "后勤舰"),
            (833, 6, "力量侦察舰"),
            (834, 6, "隐形轰炸舰"),
            (883, 6, "工业主力舰"),
            (893, 6, "电子攻击舰"),
            (894, 6, "重型拦截舰"),
            (898, 6, "黑隐特勤舰"),
            (900, 6, "掠夺舰"),
            (902, 6, "战略货舰"),
            (906, 6, "战斗侦察舰"),
            (941, 6, "工业指挥舰"),
            (963, 6, "战略巡洋舰"),
            (1022, 6, "原型探索舰"),
            (1201, 6, "攻击战列巡洋舰"),
            (1202, 6, "封锁突破舰"),
            (1283, 6, "远征护卫舰"),
            (1305, 6, "战术驱逐舰"),
            (1527, 6, "后勤护卫舰"),
            (1534, 6, "指挥驱逐舰"),
            (1538, 6, "战力辅助舰"),
            (1972, 6, "旗舰级工业舰"),
            (2001, 6, "旗舰级航母衍生"),
            (4594, 6, "长矛无畏舰"),
            // Category 18: 无人机
            (100, 18, "战斗无人机"),
            (101, 18, "采矿无人机"),
            (299, 18, "维修无人机"),
            (544, 18, "能源吸取无人机"),
            (545, 18, "目标标记无人机"),
            (549, 18, "电子战无人机"),
            (639, 18, "网子无人机"),
            (640, 18, "扰断无人机"),
            (641, 18, "压制无人机"),
            (1159, 18, "打捞无人机"),
            // Category 87: 铁骑舰载机
            (1537, 87, "轻型铁骑舰载机"),
            (1652, 87, "支援铁骑舰载机"),
            (1653, 87, "重型铁骑舰载机"),
            // Category 65: 昇威建筑
            (1404, 65, "昇威精炼厂"),
            (1406, 65, "昇威工程复合体"),
            (1408, 65, "昇威引导/星门"),
            (1657, 65, "昇威堡垒"),
            // Category 22: 可部署建筑
            (1246, 22, "移动仓库"),
            (1247, 22, "移动牵引装置"),
            (1249, 22, "移动跃迁干扰器"),
            (1250, 22, "移动诱导抑制器"),
            (1273, 22, "移动微观跳跃装置"),
            (1274, 22, "移动扫描抑制器"),
            (1275, 22, "移动跳跃干扰器"),
            (1276, 22, "移动诱导信标"),
            (361, 22, "跃迁干扰泡"),
            // Category 2: 天体
            (6, 2, "恒星"),
            (7, 2, "行星"),
            (8, 2, "卫星"),
            (9, 2, "小行星带"),
            (10, 2, "星门"),
            (12, 2, "货柜"),
            (15, 2, "空间站"),
            (186, 2, "残骸"),
            (366, 2, "空间站残骸/信标"),
            (988, 2, "虫洞"),
            (1023, 2, "深空信标"),
            (1548, 2, "诱导信标"),
            // Category 23: POS
            (365, 23, "控制塔"),
            (417, 23, "移动炮台"),
            // Category 40: 主权建筑
            (1003, 40, "领土宣称单元"),
            (1012, 40, "基础设施枢纽"),
        ];

        for &(gid, cid, name) in BUILTIN_GROUPS {
            cache.groups.insert(
                gid,
                EveGroupEntry {
                    id: gid,
                    name: name.to_owned(),
                    category_id: cid,
                },
            );
            cache
                .categories
                .entry(cid)
                .or_insert_with(|| EveCategoryEntry {
                    id: cid,
                    name: format!("分类 #{cid}"),
                    group_ids: Vec::new(),
                })
                .group_ids
                .push(gid);
        }
        cache
    }

    /// 优先从本地缓存文件加载，失败或不存在则回退到内置词典。
    pub fn load_or_builtin(path: &Path) -> Self {
        let mut base = Self::builtin();
        if let Ok(raw) = fs::read_to_string(path)
            && let Ok(disk) = serde_json::from_str::<Self>(&raw)
        {
            base.updated_at = disk.updated_at;
            for (k, v) in disk.categories {
                base.categories.insert(k, v);
            }
            for (k, v) in disk.groups {
                base.groups.insert(k, v);
            }
        }
        base
    }

    /// 原子保存缓存到本地 JSON。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建缓存目录失败: {e}"))?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|e| format!("序列化失败: {e}"))?;
        let tmp = path.with_file_name(format!(".exbuddy-groups-{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp, body).map_err(|e| format!("写入缓存失败: {e}"))?;
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("替换缓存文件失败: {e}")
            })?;
        }
        Ok(())
    }

    /// 查询实体组中文名称（未知时无损显示 `#<id>`）。
    pub fn group_label(&self, group_id: i64) -> String {
        self.groups
            .get(&group_id)
            .map(|g| g.name.clone())
            .unwrap_or_else(|| format!("实体组 #{group_id}"))
    }

    /// 返回指定实体组所属分类（未知返回 `None`）。
    pub fn group_category(&self, group_id: i64) -> Option<i64> {
        self.groups.get(&group_id).map(|g| g.category_id)
    }
}

/// 审计某总览预设在某个核心分类下可能漏掉的新版实体组。
/// 只有当预设已包含该分类至少 `3` 个实体组时才报告缺失，避免误报无关预设（如纯星门/跑蛋）。
pub fn audit_preset_missing_in_category(
    preset_groups: &[i64],
    cache: &EveGroupsCache,
    cat_id: i64,
) -> Vec<i64> {
    let Some(cat) = cache.categories.get(&cat_id) else {
        return Vec::new();
    };
    let present: HashSet<i64> = preset_groups.iter().copied().collect();
    let hit_count = cat.group_ids.iter().filter(|id| present.contains(id)).count();
    if hit_count < 3 {
        return Vec::new();
    }
    let mut missing: Vec<i64> = cat
        .group_ids
        .iter()
        .copied()
        .filter(|id| !present.contains(id))
        .collect();
    missing.sort_unstable();
    missing.dedup();
    missing
}

/// 从 CCP 官方 ESI（`language=zh`）动态拉取核心分类与未知实体组中文名称并持久化到本地缓存。
pub fn sync_groups_from_esi(
    cache_path: &Path,
    extra_unknown_ids: &[i64],
) -> Result<(EveGroupsCache, usize), String> {
    let mut cache = EveGroupsCache::load_or_builtin(cache_path);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .new_agent();

    let mut to_fetch: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();

    // 1. 优先拉取预设中出现的未知 ID
    for &gid in extra_unknown_ids {
        if !cache.groups.contains_key(&gid) && seen.insert(gid) {
            to_fetch.push(gid);
        }
    }

    // 2. 刷新核心分类的 group_ids 列表
    for &(cat_id, fallback_name) in CORE_CATEGORIES {
        let url = format!(
            "https://esi.evetech.net/latest/universe/categories/{cat_id}/?datasource=tranquility&language=zh"
        );
        let Ok(resp) = agent
            .get(&url)
            .header("User-Agent", "EXBuddy/0.1 (EVE Studio Overview Sync)")
            .call()
        else {
            continue;
        };
        let Ok(body) = resp.into_body().read_to_string() else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) else {
            continue;
        };
        let name = json
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(fallback_name)
            .to_owned();
        let mut group_ids: Vec<i64> = json
            .get("groups")
            .and_then(serde_json::Value::as_array)
            .map(|arr| arr.iter().filter_map(serde_json::Value::as_i64).collect())
            .unwrap_or_default();
        group_ids.sort_unstable();
        group_ids.dedup();

        // 优先把舰船/无人机/铁骑/建筑/可部署中的新实体排进待拉取队列
        if matches!(cat_id, 6 | 18 | 87 | 65 | 22 | 23 | 40) {
            for &gid in &group_ids {
                if !cache.groups.contains_key(&gid) && seen.insert(gid) {
                    to_fetch.push(gid);
                }
            }
        }

        cache.categories.insert(
            cat_id,
            EveCategoryEntry {
                id: cat_id,
                name,
                group_ids,
            },
        );
    }

    // 3. 单次最多拉取 140 个新实体组，控制同步耗时
    let mut fetched = 0usize;
    for gid in to_fetch.into_iter().take(140) {
        let url = format!(
            "https://esi.evetech.net/latest/universe/groups/{gid}/?datasource=tranquility&language=zh"
        );
        let Ok(resp) = agent
            .get(&url)
            .header("User-Agent", "EXBuddy/0.1 (EVE Studio Overview Sync)")
            .call()
        else {
            continue;
        };
        let Ok(body) = resp.into_body().read_to_string() else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) else {
            continue;
        };
        let Some(name) = json.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let cat_id = json
            .get("category_id")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        cache.groups.insert(
            gid,
            EveGroupEntry {
                id: gid,
                name: name.to_owned(),
                category_id: cat_id,
            },
        );
        fetched += 1;
    }

    cache.updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    cache.save(cache_path)?;
    Ok((cache, fetched))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_dictionary_and_missing_entity_audit_work() {
        let cache = EveGroupsCache::builtin();
        assert_eq!(cache.group_label(25), "护卫舰");
        assert_eq!(cache.group_label(999_999), "实体组 #999999");
        assert_eq!(overview_state_label(13), "同联盟");
        assert_eq!(overview_state_label(999), "状态 #999");

        // 预设只有 2 个舰船组时不触发误报
        assert!(audit_preset_missing_in_category(&[25, 26], &cache, 6).is_empty());
        // 预设已有 ≥ 3 个舰船组时，准确列出缺失的舰船组
        let missing = audit_preset_missing_in_category(&[25, 26, 27], &cache, 6);
        assert!(missing.contains(&4594));
        assert!(!missing.contains(&25));

        let tmp = std::env::temp_dir().join(format!("exbuddy-groups-{}.json", uuid::Uuid::new_v4()));
        cache.save(&tmp).expect("save cache");
        let loaded = EveGroupsCache::load_or_builtin(&tmp);
        assert_eq!(loaded.group_label(25), "护卫舰");
        let _ = fs::remove_file(&tmp);
    }
}
