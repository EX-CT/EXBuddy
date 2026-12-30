//! 内置轻量 EVE SDE 术语与玩家行话对照词库（随消息上下文注入给外接 Agent）。

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// 术语分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermCategory {
    /// 星系。
    System,
    /// 星域。
    Region,
    /// 舰船。
    Ship,
    /// 玩家行话/战术词汇。
    Slang,
}

/// 一条术语词条。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermEntry {
    /// 中文官方名或常用说法。
    pub zh: String,
    /// 英文官方名或常用说法。
    pub en: String,
    /// 类别。
    pub category: TermCategory,
}

/// 消息中命中的术语标注。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermMatch {
    /// 命中的中文名。
    pub zh: String,
    /// 对应的英文名。
    pub en: String,
    /// 类别。
    pub category: TermCategory,
}

/// 内置高频 EVE 星系、星域、舰船与行话对照表。
pub fn built_in_glossary() -> Vec<TermEntry> {
    let raw: &[(&str, &str, TermCategory)] = &[
        // 主要贸易星系与星域
        ("吉他", "Jita", TermCategory::System),
        ("艾玛", "Amarr", TermCategory::System),
        ("多迪谢", "Dodixie", TermCategory::System),
        ("伦斯", "Rens", TermCategory::System),
        ("赫克", "Hek", TermCategory::System),
        ("伏尔戈", "The Forge", TermCategory::Region),
        ("多美", "Domain", TermCategory::Region),
        ("德里夫", "Delve", TermCategory::Region),
        ("绝地之域", "Delve", TermCategory::Region),
        ("血脉", "Blood Raider", TermCategory::Region),
        ("静寂谷", "Pure Blind", TermCategory::Region),
        ("特纳", "Tenal", TermCategory::Region),
        ("特布特", "Tribute", TermCategory::Region),
        ("维纳尔", "Venal", TermCategory::Region),
        ("埃索特亚", "Esoteria", TermCategory::Region),
        ("非塔博里斯", "Feythabolis", TermCategory::Region),
        ("卡彻", "Catch", TermCategory::Region),
        // 常见舰船
        ("小马", "Machariel", TermCategory::Ship),
        ("马克瑞", "Machariel", TermCategory::Ship),
        ("噩梦", "Nightmare", TermCategory::Ship),
        ("响尾蛇", "Rattlesnake", TermCategory::Ship),
        ("伊什塔", "Ishtar", TermCategory::Ship),
        ("毒蜥", "Gila", TermCategory::Ship),
        ("缪尼尔", "Muninn", TermCategory::Ship),
        ("塞伯鲁斯", "Cerberus", TermCategory::Ship),
        ("洛基", "Loki", TermCategory::Ship),
        ("金鹏", "Tengu", TermCategory::Ship),
        ("圣卒", "Proteus", TermCategory::Ship),
        ("军团", "Legion", TermCategory::Ship),
        ("侍僧", "Guardian", TermCategory::Ship),
        ("皇冠蜥", "Basilisk", TermCategory::Ship),
        ("弯刀", "Scimitar", TermCategory::Ship),
        ("奥内", "Oneiros", TermCategory::Ship),
        ("剑齿虎", "Sabre", TermCategory::Ship),
        ("拦截", "Interceptor", TermCategory::Ship),
        ("伐木工", "Loki", TermCategory::Ship),
        ("乌鸦", "Raven", TermCategory::Ship),
        ("多米尼克斯", "Dominix", TermCategory::Ship),
        ("海神", "Rorqual", TermCategory::Ship),
        ("小航", "Carrier", TermCategory::Ship),
        ("大航", "Supercarrier", TermCategory::Ship),
        ("泰坦", "Titan", TermCategory::Ship),
        ("无畏", "Dreadnought", TermCategory::Ship),
        ("潜艇", "Stealth Bomber", TermCategory::Ship),
        ("狂怒者", "Vexor", TermCategory::Ship),
        ("海军狂怒", "Vexor Navy Issue", TermCategory::Ship),
        ("帕拉丁", "Paladin", TermCategory::Ship),
        ("魔像", "Golem", TermCategory::Ship),
        ("克洛诺斯", "Kronos", TermCategory::Ship),
        ("瓦格", "Vargur", TermCategory::Ship),
        // 高频行话
        ("诱导", "cyno", TermCategory::Slang),
        ("隐身诱导", "covert cyno", TermCategory::Slang),
        ("蹲门", "gate camp", TermCategory::Slang),
        ("泡泡", "warp disruption bubble", TermCategory::Slang),
        ("反跳", "scram/point", TermCategory::Slang),
        ("长反跳", "warp disruptor (point)", TermCategory::Slang),
        ("短反跳", "warp scrambler (scram)", TermCategory::Slang),
        ("网子", "stasis webifier (web)", TermCategory::Slang),
        ("吸电", "neut/nos", TermCategory::Slang),
        ("后勤", "logistics (logi)", TermCategory::Slang),
        ("跃迁", "warp", TermCategory::Slang),
        ("过门", "jump gate", TermCategory::Slang),
        ("红名", "hostile", TermCategory::Slang),
        ("白名", "neutral", TermCategory::Slang),
        ("蓝名", "blue/friendly", TermCategory::Slang),
        ("接战", "engage", TermCategory::Slang),
        ("撤退", "disengage/extract", TermCategory::Slang),
        ("集火", "primary target", TermCategory::Slang),
        ("播报", "broadcast", TermCategory::Slang),
        ("刷怪", "ratting", TermCategory::Slang),
        ("挖矿", "mining", TermCategory::Slang),
        ("跑蛋", "pod out", TermCategory::Slang),
        ("爆蛋", "podded", TermCategory::Slang),
        ("起跳", "align", TermCategory::Slang),
        ("朝向", "align to", TermCategory::Slang),
        ("停船", "stop ship", TermCategory::Slang),
        ("会战", "fleet fight", TermCategory::Slang),
        ("抓人", "tackle", TermCategory::Slang),
        ("空降", "hot drop", TermCategory::Slang),
        ("虫洞", "wormhole", TermCategory::Slang),
        ("异常", "anomaly", TermCategory::Slang),
        ("死亡空间", "DED/escalation", TermCategory::Slang),
    ];

    raw.iter()
        .map(|(zh, en, cat)| TermEntry {
            zh: (*zh).to_owned(),
            en: (*en).to_owned(),
            category: *cat,
        })
        .collect()
}

/// 加载可选的用户自定义术语扩展 JSON。
pub fn load_custom_glossary(path: &Path) -> Vec<TermEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 在任意文本中匹配内置词库（及可选扩展词条），返回去重后的术语注释列表。
pub fn annotate_terms(text: &str, custom: &[TermEntry]) -> Vec<TermMatch> {
    let lower = text.to_ascii_lowercase();
    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    for entry in built_in_glossary().into_iter().chain(custom.iter().cloned()) {
        let hit_zh = !entry.zh.is_empty() && text.contains(&entry.zh);
        let en_lower = entry.en.to_ascii_lowercase();
        let hit_en = en_lower.len() >= 3 && lower.contains(&en_lower);
        if (hit_zh || hit_en) && seen.insert(format!("{}|{}", entry.zh, entry.en)) {
            matches.push(TermMatch {
                zh: entry.zh,
                en: entry.en,
                category: entry.category,
            });
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotates_chinese_and_english_eve_terms() {
        let hits = annotate_terms("吉他门口有蹲门，开着剑齿虎下泡泡和诱导", &[]);
        assert!(hits.iter().any(|h| h.en == "Jita"));
        assert!(hits.iter().any(|h| h.en == "gate camp"));
        assert!(hits.iter().any(|h| h.en == "Sabre"));
        assert!(hits.iter().any(|h| h.en == "cyno"));

        let hits_en = annotate_terms("Hostile Ishtar tackling near Delve gate", &[]);
        assert!(hits_en.iter().any(|h| h.zh == "伊什塔"));
        assert!(hits_en.iter().any(|h| h.en == "Delve"));
    }
}
