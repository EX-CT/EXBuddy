//! EVE `.dat` 解码与游戏内窗口布局分析器（纯只读解析，零修改）。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// 单个游戏内窗口的布局与状态摘要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EveWindowLayoutItem {
    /// EVE 内部窗口 ID（已去除 `bytes:` / `utf8:` 前缀）。
    pub window_id: String,
    /// 中文功能分类（如 `总览` / `聊天堆栈` / `舰队` / `定向扫描`）。
    pub category: String,
    /// 在 EVE 内部桌面坐标系中的左上角 X。
    pub eve_x: i64,
    /// 在 EVE 内部桌面坐标系中的左上角 Y。
    pub eve_y: i64,
    /// 在 EVE 内部桌面坐标系中的宽度。
    pub eve_w: i64,
    /// 在 EVE 内部桌面坐标系中的高度。
    pub eve_h: i64,
    /// 保存该布局时的 EVE 逻辑桌面宽度。
    pub desktop_w: i64,
    /// 保存该布局时的 EVE 逻辑桌面高度。
    pub desktop_h: i64,
    /// 按当前主屏尺寸换算的近似物理像素 X。
    pub screen_x: i64,
    /// 按当前主屏尺寸换算的近似物理像素 Y。
    pub screen_y: i64,
    /// 按当前主屏尺寸换算的近似物理像素宽度。
    pub screen_w: i64,
    /// 按当前主屏尺寸换算的近似物理像素高度。
    pub screen_h: i64,
    /// 是否打开。
    pub is_open: Option<bool>,
    /// 是否最小化。
    pub is_minimized: Option<bool>,
    /// 是否折叠。
    pub is_collapsed: Option<bool>,
    /// 是否属于某个标签堆栈（例如 `ChatWindowStack`）。
    pub stack_id: Option<String>,
    /// 屏幕九宫格区域（如 `左上` / `右下` / `居中`）。
    pub region: String,
}

/// 一次 `.dat` 深度解析报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EveDatInspection {
    /// `.dat` 文件路径。
    pub path: String,
    /// 文件类型（`"char"` / `"user"` / `"unknown"`）。
    pub kind: String,
    /// 顶层配置区块名清单。
    pub top_level_sections: Vec<String>,
    /// 顶层 + 二级键总数。
    pub total_keys: usize,
    /// 解析出的 EVE 游戏内窗口布局（按屏幕区域与坐标排序）。
    pub windows: Vec<EveWindowLayoutItem>,
    /// 标签堆栈分组（`stack_id -> 子窗口列表`）。
    pub stacks: BTreeMap<String, Vec<String>>,
    /// Neocom 侧边栏宽度（若存在）。
    pub neocom_width: Option<i64>,
    /// 账号级画质/显示开关摘要（主要来自 `core_user_*.dat`）。
    pub graphics_summary: Value,
    /// 总览配置摘要（主要来自 `core_user_*.dat`）。
    pub overview_summary: Value,
    /// 频道与聊天输入摘要。
    pub channels_summary: Value,
    /// 按模块过滤的原始 JSON（仅 `include_raw = true` 时填充，避免默认响应过大）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_raw: Option<Value>,
}

/// 将 `blue.Marshal` `.dat` 文件只读解码为 JSON。
pub fn decode_dat_json(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    let decoded = blue_marshal::decode(&bytes)
        .map_err(|e| format!("blue-marshal 解码 {} 失败: {e}", path.display()))?;
    Ok(blue_marshal::to_json(&decoded.value))
}

fn strip_prefix(key: &str) -> &str {
    key.strip_prefix("bytes:")
        .or_else(|| key.strip_prefix("utf8:"))
        .unwrap_or(key)
}

fn unwrap_setting_value(v: &Value) -> &Value {
    // EVE 很多设置存成 {"tuple": ["long:<timestamp>", <actual_value>]}
    if let Some(arr) = v.get("tuple").and_then(Value::as_array)
        && arr.len() == 2
        && arr[0]
            .as_str()
            .is_some_and(|s| s.starts_with("long:"))
    {
        return &arr[1];
    }
    v
}

fn find_section<'a>(root: &'a Map<String, Value>, name: &str) -> Option<&'a Map<String, Value>> {
    for prefix in ["bytes:", "utf8:", ""] {
        let key = format!("{prefix}{name}");
        if let Some(m) = root.get(&key).and_then(Value::as_object) {
            return Some(m);
        }
    }
    None
}

fn find_unwrapped<'a>(section: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    for prefix in ["bytes:", "utf8:", ""] {
        let key = format!("{prefix}{name}");
        if let Some(v) = section.get(&key) {
            return Some(unwrap_setting_value(v));
        }
    }
    None
}

fn parse_bool_map(v: Option<&Value>) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    if let Some(obj) = v.and_then(Value::as_object) {
        for (k, val) in obj {
            if let Some(b) = val.as_bool() {
                out.insert(strip_prefix(k).to_owned(), b);
            }
        }
    }
    out
}

fn parse_stack_maps(v: Option<&Value>) -> (HashMap<String, String>, BTreeMap<String, Vec<String>>) {
    let mut win_to_stack = HashMap::new();
    let mut stacks: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(obj) = v.and_then(Value::as_object) {
        for (k, val) in obj {
            let win_id = strip_prefix(k).to_owned();
            if let Some(s) = val.as_str() {
                let stack_id = strip_prefix(s).to_owned();
                if !stack_id.is_empty() {
                    win_to_stack.insert(win_id.clone(), stack_id.clone());
                    stacks.entry(stack_id).or_default().push(win_id);
                }
            }
        }
    }
    for members in stacks.values_mut() {
        members.sort();
    }
    (win_to_stack, stacks)
}

fn classify_window(win_id: &str) -> &'static str {
    let l = win_id.to_ascii_lowercase();
    if l == "overview"
        || (l.starts_with("overview_") && l.len() > 9 && l[9..].chars().all(|c| c.is_ascii_digit()))
    {
        "总览"
    } else if l.contains("chatwindowstack") || l.starts_with("chatchannel_") || l == "xmppchatchannels" {
        "聊天"
    } else if l.contains("drone") {
        "无人机"
    } else if l.contains("selecteditem") || l.contains("activeitem") {
        "选中目标"
    } else if l.contains("fleet") {
        "舰队"
    } else if l.contains("directionalscanner") || l.contains("scanner") {
        "扫描"
    } else if l.contains("inventory") || l.contains("active") && l.contains("cargo") {
        "物品/货舱"
    } else if l.contains("lobby") {
        "空间站面板"
    } else if l.contains("fitting") {
        "装配"
    } else if l.contains("market") {
        "市场"
    } else if l.contains("wallet") {
        "钱包"
    } else if l.contains("contract") {
        "合同"
    } else if l.contains("industry") {
        "制造"
    } else if l.contains("skill") {
        "技能"
    } else if l.contains("bookmark") || l.contains("locations") {
        "地点/书签"
    } else if l.contains("mail") {
        "邮件"
    } else if l.contains("corp") {
        "军团"
    } else if l.contains("probe") || l.contains("map") {
        "星图/探针"
    } else if l.contains("neocom") {
        "Neocom"
    } else {
        "其他"
    }
}

fn region_label(cx: f64, cy: f64, dw: f64, dh: f64) -> String {
    let fx = if dw > 0.0 { cx / dw } else { 0.5 };
    let fy = if dh > 0.0 { cy / dh } else { 0.5 };
    let col = if fx < 0.34 {
        "左"
    } else if fx > 0.66 {
        "右"
    } else {
        "中"
    };
    let row = if fy < 0.34 {
        "上"
    } else if fy > 0.66 {
        "下"
    } else {
        "中"
    };
    if col == "中" && row == "中" {
        "居中".to_owned()
    } else {
        format!("{col}{row}")
    }
}

fn extract_windows(
    root: &Map<String, Value>,
    target_screen_w: u32,
    target_screen_h: u32,
) -> (Vec<EveWindowLayoutItem>, BTreeMap<String, Vec<String>>) {
    let Some(win_sec) = find_section(root, "windows") else {
        return (Vec::new(), BTreeMap::new());
    };
    let open_map = parse_bool_map(find_unwrapped(win_sec, "openWindows"));
    let min_map = parse_bool_map(find_unwrapped(win_sec, "minimizedWindows"));
    let col_map = parse_bool_map(find_unwrapped(win_sec, "collapsedWindows"));
    let (win_to_stack, stacks) = parse_stack_maps(find_unwrapped(win_sec, "stacksWindows"));

    let pos_val = find_unwrapped(win_sec, "windowSizesAndPositions_1")
        .or_else(|| find_unwrapped(win_sec, "windowSizesAndPositions"));

    let mut windows = Vec::new();
    if let Some(pos_map) = pos_val.and_then(Value::as_object) {
        for (raw_id, entry_val) in pos_map {
            let win_id = strip_prefix(raw_id).to_owned();
            let Some(arr) = entry_val.get("tuple").and_then(Value::as_array) else {
                continue;
            };
            if arr.len() < 4 {
                continue;
            }
            let eve_x = arr[0].as_i64().unwrap_or(0);
            let eve_y = arr[1].as_i64().unwrap_or(0);
            let eve_w = arr[2].as_i64().unwrap_or(0);
            let eve_h = arr[3].as_i64().unwrap_or(0);
            let desktop_w = arr.get(4).and_then(Value::as_i64).unwrap_or(target_screen_w as i64).max(1);
            let desktop_h = arr.get(5).and_then(Value::as_i64).unwrap_or(target_screen_h as i64).max(1);

            let sx = target_screen_w as f64 / desktop_w as f64;
            let sy = target_screen_h as f64 / desktop_h as f64;
            let cx = eve_x as f64 + eve_w as f64 * 0.5;
            let cy = eve_y as f64 + eve_h as f64 * 0.5;

            windows.push(EveWindowLayoutItem {
                category: classify_window(&win_id).to_owned(),
                region: region_label(cx, cy, desktop_w as f64, desktop_h as f64),
                screen_x: (eve_x as f64 * sx).round() as i64,
                screen_y: (eve_y as f64 * sy).round() as i64,
                screen_w: (eve_w as f64 * sx).round() as i64,
                screen_h: (eve_h as f64 * sy).round() as i64,
                is_open: open_map.get(&win_id).copied(),
                is_minimized: min_map.get(&win_id).copied(),
                is_collapsed: col_map.get(&win_id).copied(),
                stack_id: win_to_stack.get(&win_id).cloned(),
                window_id: win_id,
                eve_x,
                eve_y,
                eve_w,
                eve_h,
                desktop_w,
                desktop_h,
            });
        }
    }

    // 优先把打开的窗口排在前面，其次按屏幕 X/Y 排序
    windows.sort_by(|a, b| {
        b.is_open
            .unwrap_or(false)
            .cmp(&a.is_open.unwrap_or(false))
            .then_with(|| a.screen_x.cmp(&b.screen_x))
            .then_with(|| a.screen_y.cmp(&b.screen_y))
    });
    (windows, stacks)
}

fn summarize_graphics(root: &Map<String, Value>) -> Value {
    let Some(ui) = find_section(root, "ui") else {
        return json!({});
    };
    let mut gfx = Map::new();
    for (k, v) in ui {
        let name = strip_prefix(k);
        let nl = name.to_ascii_lowercase();
        if nl.contains("turret")
            || nl.contains("missile")
            || nl.contains("effect")
            || nl.contains("bobbing")
            || nl.contains("asteroid")
            || nl.contains("camera")
            || nl.contains("trail")
            || nl.contains("postprocess")
            || nl.contains("shader")
            || nl.contains("shadow")
            || nl.contains("blur")
            || nl.contains("dpi")
            || nl.contains("uiscale")
        {
            gfx.insert(name.to_owned(), unwrap_setting_value(v).clone());
        }
    }
    Value::Object(gfx)
}

fn summarize_overview(root: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    if let Some(ov) = find_section(root, "overview") {
        let keys: Vec<String> = ov.keys().map(|k| strip_prefix(k).to_owned()).collect();
        out.insert("key_count".to_owned(), json!(keys.len()));
        out.insert("keys".to_owned(), json!(keys));
        if let Some(presets) = find_unwrapped(ov, "overviewProfilePresets").and_then(Value::as_object) {
            let names: Vec<String> = presets.keys().map(|k| strip_prefix(k).to_owned()).collect();
            out.insert("preset_count".to_owned(), json!(names.len()));
            out.insert("preset_names".to_owned(), json!(names));
        }
    }
    Value::Object(out)
}

fn summarize_channels(root: &Map<String, Value>) -> Value {
    let mut names = Vec::new();
    if let Some(ui) = find_section(root, "ui") {
        for (k, v) in ui {
            let name = strip_prefix(k);
            if name.ends_with("_names") && name.to_ascii_lowercase().contains("chat")
                && let Some(s) = unwrap_setting_value(v).as_str()
            {
                names.push(format!("{name}: {}", strip_prefix(s)));
            } else if name.to_ascii_lowercase().contains("chatchannel_") {
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    names.dedup();
    json!({
        "count": names.len(),
        "items": names.into_iter().take(40).collect::<Vec<_>>()
    })
}

/// 深度只读解析单个 `.dat` 文件并返回结构化布局与摘要。
pub fn inspect_eve_dat(
    path: &Path,
    module_filter: Option<&str>,
    screen_w: u32,
    screen_h: u32,
    include_raw: bool,
) -> Result<EveDatInspection, String> {
    let raw = decode_dat_json(path)?;
    let Some(root) = raw.as_object() else {
        return Err("解码结果不是顶层对象".to_owned());
    };

    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let kind = if fname.starts_with("core_char_") {
        "char"
    } else if fname.starts_with("core_user_") {
        "user"
    } else {
        "unknown"
    }
    .to_owned();

    let mut top_level_sections: Vec<String> = root.keys().map(|k| strip_prefix(k).to_owned()).collect();
    top_level_sections.sort();
    let total_keys = root.len()
        + root
            .values()
            .filter_map(Value::as_object)
            .map(Map::len)
            .sum::<usize>();

    let (windows, stacks) = extract_windows(root, screen_w, screen_h);
    let neocom_width = find_section(root, "ui")
        .and_then(|ui| find_unwrapped(ui, "neocomWidth"))
        .and_then(Value::as_i64);

    let graphics_summary = summarize_graphics(root);
    let overview_summary = summarize_overview(root);
    let channels_summary = summarize_channels(root);

    let module_raw = if include_raw {
        let m = module_filter.unwrap_or("all").to_ascii_lowercase();
        let filtered = match m.as_str() {
            "window_layout" | "windows" => find_section(root, "windows")
                .map(|s| Value::Object(s.clone()))
                .unwrap_or(json!({})),
            "overview" => find_section(root, "overview")
                .map(|s| Value::Object(s.clone()))
                .unwrap_or(json!({})),
            "graphics" => graphics_summary.clone(),
            "shortcuts" | "cmd" => find_section(root, "cmd")
                .map(|s| Value::Object(s.clone()))
                .unwrap_or(json!({})),
            "audio" => find_section(root, "audio")
                .map(|s| Value::Object(s.clone()))
                .unwrap_or(json!({})),
            _ => raw.clone(),
        };
        let s = serde_json::to_string(&filtered).unwrap_or_default();
        if s.len() > 24_000 {
            Some(json!({ "truncated": true, "byte_len": s.len(), "preview": &s[..s.floor_char_boundary(24_000)] }))
        } else {
            Some(filtered)
        }
    } else {
        None
    };

    Ok(EveDatInspection {
        path: path.display().to_string(),
        kind,
        top_level_sections,
        total_keys,
        windows,
        stacks,
        neocom_width,
        graphics_summary,
        overview_summary,
        channels_summary,
        module_raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blue_marshal::{EncodeOptions, encode, from_json};

    #[test]
    fn extracts_eve_window_layout_and_regions() {
        let j = json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": {
                    "tuple": [
                        "long:134429433263547062",
                        {
                            "bytes:ChatWindowStack": { "tuple": [0, 820, 460, 360, 2000, 1200] },
                            "bytes:lobbyWnd": { "tuple": [1450, 20, 520, 1100, 2000, 1200] },
                            "bytes:overview": { "tuple": [1400, 100, 400, 600, 2000, 1200] }
                        }
                    ]
                },
                "bytes:openWindows": {
                    "tuple": [
                        "long:134429433263547062",
                        { "bytes:ChatWindowStack": true, "bytes:overview": true, "bytes:lobbyWnd": false }
                    ]
                },
                "bytes:stacksWindows": {
                    "tuple": [
                        "long:134429433263547062",
                        { "bytes:chatchannel_local": "bytes:ChatWindowStack" }
                    ]
                }
            },
            "bytes:ui": {
                "bytes:neocomWidth": { "tuple": ["long:134429433263547062", 45] },
                "bytes:missilesEnabled": false
            }
        });
        let val = from_json(&j).expect("from_json");
        let bytes = encode(&val, &EncodeOptions::default()).expect("encode");
        let dir = std::env::temp_dir().join(format!("exbuddy-inspect-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("core_char_123.dat");
        fs::write(&file, bytes).unwrap();

        let report = inspect_eve_dat(&file, Some("window_layout"), 2560, 1536, false).expect("inspect");
        assert_eq!(report.kind, "char");
        assert_eq!(report.neocom_width, Some(45));
        assert_eq!(report.windows.len(), 3);
        let chat = report.windows.iter().find(|w| w.window_id == "ChatWindowStack").unwrap();
        assert_eq!(chat.category, "聊天");
        assert_eq!(chat.region, "左下");
        assert_eq!(chat.is_open, Some(true));
        let ov = report.windows.iter().find(|w| w.window_id == "overview").unwrap();
        assert_eq!(ov.category, "总览");
        assert_eq!(ov.screen_x, (1400.0 * 2560.0 / 2000.0) as i64);
        assert!(report.stacks.contains_key("ChatWindowStack"));

        let _ = fs::remove_dir_all(&dir);
    }
}
