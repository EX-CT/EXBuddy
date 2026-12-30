//! EVE `prefs.ini`（客户端语言 `languageID` 与数字分隔符等全局参数）无损读写。
//!
//! - 外科手术式更新目标键，保留原始换行符（CRLF/LF）、末尾换行状态与全部未知键（`clusterMode`、`port` 等）。
//! - 修改前强制进程安全锁、自动快照备份与临时文件原子替换。
//! - 提供只读的 EVE 启动器语言检测（读取 `%APPDATA%\EVE Online\launcher-data.json`），绝不写入启动器文件。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::backup::create_snapshot;

/// 常见 EVE 客户端语言代码与显示名称。
pub const KNOWN_EVE_LANGUAGES: &[(&str, &str)] = &[
    ("ZH", "简体中文"),
    ("EN", "English"),
    ("JA", "日本語"),
    ("KO", "한국어"),
    ("DE", "Deutsch"),
    ("FR", "Français"),
    ("RU", "Русский"),
    ("ES", "Español"),
];

/// EVE `prefs.ini` 中由 EXBuddy 工作台托管的全局配置项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvePrefsConfig {
    /// 客户端语言 ID（例如 `ZH` / `EN` / `JA` / `KO` / `DE` / `FR` / `RU` / `ES`）。
    pub language_id: String,
    /// 小数点分隔符（例如 `.`）。
    pub decimal_sep: String,
    /// 千分位分隔符（例如 `,`）。
    pub digit_sep: String,
}

impl Default for EvePrefsConfig {
    fn default() -> Self {
        Self {
            language_id: "ZH".to_owned(),
            decimal_sep: ".".to_owned(),
            digit_sep: ",".to_owned(),
        }
    }
}

/// 将各种语言代码写法（如 `zh-CN`、`zh_hans`、`en-US`）归一化为 EVE `languageID`（如 `ZH` / `EN`）。
pub fn normalize_language_id(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.is_empty() {
        return "EN".to_owned();
    }
    match trimmed.as_str() {
        "ZH-CN" | "ZH_CN" | "ZH-HANS" | "ZH_HANS" | "ZH" => "ZH".to_owned(),
        "EN-US" | "EN_US" | "EN-GB" | "EN_GB" | "EN" => "EN".to_owned(),
        other => other
            .split(['-', '_'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("EN")
            .to_owned(),
    }
}

/// 从原始 `prefs.ini` 文本解析 [`EvePrefsConfig`]。
pub fn parse_prefs_ini_content(raw: &str) -> EvePrefsConfig {
    let mut cfg = EvePrefsConfig::default();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "languageid" => cfg.language_id = normalize_language_id(val),
            "decimal" if !val.is_empty() => cfg.decimal_sep = val.to_owned(),
            "digit" if !val.is_empty() => cfg.digit_sep = val.to_owned(),
            _ => {}
        }
    }
    cfg
}

/// 将 [`EvePrefsConfig`] 外科手术式写回原始 `prefs.ini` 文本，保留换行风格、末尾换行与全部未知键。
pub fn update_prefs_ini_content(raw: &str, cfg: &EvePrefsConfig) -> String {
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_newline = raw.ends_with('\n');
    let norm_lang = normalize_language_id(&cfg.language_id);

    let mut lines: Vec<String> = if raw.is_empty() {
        Vec::new()
    } else {
        raw.lines().map(str::to_owned).collect()
    };

    let mut found_lang = false;
    let mut found_decimal = false;
    let mut found_digit = false;

    for line in &mut lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let Some((k, _)) = line.split_once('=') else {
            continue;
        };
        let orig_key = k.trim().to_owned();
        match orig_key.to_ascii_lowercase().as_str() {
            "languageid" => {
                *line = format!("{orig_key}={norm_lang}");
                found_lang = true;
            }
            "decimal" => {
                if !cfg.decimal_sep.is_empty() {
                    *line = format!("{orig_key}={}", cfg.decimal_sep);
                }
                found_decimal = true;
            }
            "digit" => {
                if !cfg.digit_sep.is_empty() {
                    *line = format!("{orig_key}={}", cfg.digit_sep);
                }
                found_digit = true;
            }
            _ => {}
        }
    }

    if !found_lang {
        lines.push(format!("languageID={norm_lang}"));
    }
    if !found_decimal && !cfg.decimal_sep.is_empty() && raw.is_empty() {
        lines.push(format!("decimal={}", cfg.decimal_sep));
    }
    if !found_digit && !cfg.digit_sep.is_empty() && raw.is_empty() {
        lines.push(format!("digit={}", cfg.digit_sep));
    }

    let mut out = lines.join(eol);
    if trailing_newline {
        out.push_str(eol);
    }
    out
}

/// 从磁盘读取 `prefs.ini`。
pub fn load_prefs_ini(path: &Path) -> Result<EvePrefsConfig, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    Ok(parse_prefs_ini_content(&raw))
}

/// 安全保存 `prefs.ini`（进程安全锁 + 自动备份 + 原子替换）。
pub fn save_prefs_ini(
    path: &Path,
    cfg: &EvePrefsConfig,
    backup_root: &Path,
    eve_running: bool,
) -> Result<String, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截 prefs.ini 写入".to_owned());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    let snap = create_snapshot(backup_root, "保存 prefs.ini 前自动备份", &[path.to_path_buf()])?;
    let updated = update_prefs_ini_content(&raw, cfg);

    let tmp = path.with_file_name(format!(".exbuddy-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, updated.as_bytes()).map_err(|e| format!("写入临时文件失败: {e}"))?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换 {} 失败: {e}", path.display())
        })?;
    }
    Ok(snap.name)
}

fn find_selected_language_in_json(val: &JsonValue) -> Option<String> {
    match val {
        JsonValue::Object(map) => {
            if let Some(s) = map.get("selectedLanguage").and_then(JsonValue::as_str)
                && !s.trim().is_empty()
            {
                return Some(normalize_language_id(s));
            }
            for v in map.values() {
                if let Some(found) = find_selected_language_in_json(v) {
                    return Some(found);
                }
            }
            None
        }
        JsonValue::Array(arr) => {
            for v in arr {
                if let Some(found) = find_selected_language_in_json(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// 只读检测 EVE 启动器当前设置的客户端语言（绝不写入启动器文件）。
pub fn detect_eve_launcher_language() -> Option<String> {
    let appdata = std::env::var_os("APPDATA")?;
    let launcher_data = Path::new(&appdata)
        .join("EVE Online")
        .join("launcher-data.json");
    let raw = fs::read_to_string(launcher_data).ok()?;
    let json: JsonValue = serde_json::from_str(&raw).ok()?;
    find_selected_language_in_json(&json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_real_crlf_prefs_ini_without_trailing_newline() {
        let sample = "clusterMode=LOCAL\r\nclusterName=RIVENDELL@RIVENDELL\r\ndebug=0\r\ndecimal=.\r\ndigit=,\r\neulaagreed=0\r\nhost=0\r\ninputhost=localhost\r\nlanguageID=EN\r\nmachoNet.acceptThreadCount=20\r\nnewbie=1\r\nport=26000";
        let mut cfg = parse_prefs_ini_content(sample);
        assert_eq!(cfg.language_id, "EN");
        assert_eq!(cfg.decimal_sep, ".");
        assert_eq!(cfg.digit_sep, ",");

        cfg.language_id = "zh-CN".to_owned();
        let out = update_prefs_ini_content(sample, &cfg);
        assert!(!out.ends_with('\n'), "must preserve missing trailing newline");
        assert_eq!(
            out,
            sample.replace("languageID=EN", "languageID=ZH"),
            "must only touch languageID and preserve CRLF + all other lines verbatim"
        );
        assert!(out.contains("clusterName=RIVENDELL@RIVENDELL\r\n"));
        assert!(out.contains("machoNet.acceptThreadCount=20\r\n"));
        assert!(out.ends_with("port=26000"));
    }

    #[test]
    fn appends_language_id_when_missing_and_normalizes_codes() {
        assert_eq!(normalize_language_id("zh-CN"), "ZH");
        assert_eq!(normalize_language_id("zh_hans"), "ZH");
        assert_eq!(normalize_language_id("en"), "EN");
        assert_eq!(normalize_language_id("en-US"), "EN");
        assert_eq!(normalize_language_id("  "), "EN");

        let sample = "clusterMode=LOCAL\nport=26000\n";
        let cfg = EvePrefsConfig {
            language_id: "ja-JP".to_owned(),
            ..EvePrefsConfig::default()
        };
        let out = update_prefs_ini_content(sample, &cfg);
        assert_eq!(out, "clusterMode=LOCAL\nport=26000\nlanguageID=JA\n");
    }

    #[test]
    fn extracts_selected_language_recursively_from_launcher_json() {
        let j: JsonValue = serde_json::from_str(
            r#"{
                "meta": { "version": 1 },
                "settings": { "nested": [ { "selectedLanguage": "en-US" } ] }
            }"#,
        )
        .unwrap();
        assert_eq!(find_selected_language_in_json(&j), Some("EN".to_owned()));

        let missing: JsonValue = serde_json::from_str(r#"{"a": 1}"#).unwrap();
        assert_eq!(find_selected_language_in_json(&missing), None);
    }
}
