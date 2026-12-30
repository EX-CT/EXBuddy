//! `.dat` 全量克隆与基于 `blue-marshal` 的精细模块选择性同步、副号土豆画质预设。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue};

use crate::backup::create_snapshot;

/// 单个游戏内窗口的布局补丁规范。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPatchSpec {
    /// EVE 内部窗口 ID（如 `"overview"`、`"ChatWindowStack"`、`"chatchannel_local"`）。
    pub window_id: String,
    /// 目标逻辑坐标 X。
    pub eve_x: i64,
    /// 目标逻辑坐标 Y。
    pub eve_y: i64,
    /// 目标逻辑宽度。
    pub eve_w: i64,
    /// 目标逻辑高度。
    pub eve_h: i64,
    /// 可选逻辑桌面宽（省略时沿用原值或 2048）。
    #[serde(default)]
    pub desktop_w: Option<i64>,
    /// 可选逻辑桌面高（省略时沿用原值或 1204）。
    #[serde(default)]
    pub desktop_h: Option<i64>,
    /// 是否打开该窗口。
    #[serde(default)]
    pub open: Option<bool>,
    /// 是否最小化。
    #[serde(default)]
    pub minimized: Option<bool>,
    /// 可选堆栈 ID（`Some("")` 表示拆离或保留独立数字堆栈并同步坐标）。
    #[serde(default)]
    pub stack_id: Option<String>,
}

fn find_key_variant(map: &Map<String, JsonValue>, name: &str) -> String {
    for prefix in ["bytes:", "utf8:", ""] {
        let candidate = format!("{prefix}{name}");
        if map.contains_key(&candidate) {
            return candidate;
        }
    }
    format!("bytes:{name}")
}

fn get_or_create_inner_dict<'a>(
    win_sec: &'a mut Map<String, JsonValue>,
    field: &str,
) -> Option<&'a mut Map<String, JsonValue>> {
    let key = find_key_variant(win_sec, field);
    if !win_sec.contains_key(&key) {
        win_sec.insert(
            key.clone(),
            serde_json::json!({ "tuple": ["long:134429433263547062", {}] }),
        );
    }
    let entry = win_sec.get_mut(&key)?;
    let is_tuple_dict = entry
        .get("tuple")
        .and_then(JsonValue::as_array)
        .is_some_and(|arr| arr.len() == 2 && arr[1].is_object());
    if is_tuple_dict {
        entry
            .get_mut("tuple")
            .and_then(JsonValue::as_array_mut)?[1]
            .as_object_mut()
    } else {
        entry.as_object_mut()
    }
}

fn round_trip_encode(json: &JsonValue) -> Result<Vec<u8>, String> {
    let val = blue_marshal::from_json(json).map_err(|e| format!("JSON 回转失败: {e}"))?;
    let encoded = blue_marshal::encode(&val, &blue_marshal::EncodeOptions::default())
        .map_err(|e| format!("重新编码失败: {e}"))?;
    // 强制再解码校验一遍，保证生成字节 100% 可读、绝不写出损坏文件。
    blue_marshal::decode(&encoded).map_err(|e| format!("回编校验解码失败: {e}"))?;
    Ok(encoded)
}

fn strip_key_prefix(key: &str) -> &str {
    key.strip_prefix("bytes:")
        .or_else(|| key.strip_prefix("utf8:"))
        .unwrap_or(key)
}

/// 按窗口补丁精细调整角色级 `core_char_*.dat` 的游戏内窗口布局（自动备份 + 进程锁 + 回编校验）。
pub fn patch_eve_char_layout(
    targets: &[PathBuf],
    patches: &[WindowPatchSpec],
    stack_public_chats: bool,
    backup_root: &Path,
    eve_running: bool,
) -> Result<SyncReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截布局写入（请先完全关闭所有客户端）".to_owned());
    }
    if targets.is_empty() {
        return Err("请至少指定一个目标 core_char_*.dat".to_owned());
    }
    if patches.is_empty() && !stack_public_chats {
        return Err("未提供任何窗口补丁或频道收纳指令".to_owned());
    }
    let snap = create_snapshot(backup_root, "布局精调前自动备份", targets)?;
    let mut updated = 0usize;
    let mut skipped = Vec::new();

    for target in targets {
        let bytes = match fs::read(target) {
            Ok(b) => b,
            Err(e) => {
                skipped.push(format!("{}: 读取失败 ({e})", target.display()));
                continue;
            }
        };
        let decoded = match blue_marshal::decode(&bytes) {
            Ok(d) => d,
            Err(e) => {
                skipped.push(format!("{}: 解码跳过 ({e})", target.display()));
                continue;
            }
        };
        let mut root = blue_marshal::to_json(&decoded.value);
        let Some(root_map) = root.as_object_mut() else {
            skipped.push(format!("{}: 根节点非对象", target.display()));
            continue;
        };
        let win_key = find_key_variant(root_map, "windows");
        if !root_map.contains_key(&win_key) {
            root_map.insert(win_key.clone(), JsonValue::Object(Map::new()));
        }
        let Some(win_sec) = root_map.get_mut(&win_key).and_then(JsonValue::as_object_mut) else {
            skipped.push(format!("{}: windows 段异常", target.display()));
            continue;
        };

        // 先应用各窗口补丁
        for patch in patches {
            let mut dw = patch.desktop_w.unwrap_or(2048);
            let mut dh = patch.desktop_h.unwrap_or(1204);
            let mut existing_stack_to_sync: Option<String> = None;
            let mut explicit_stack_to_sync: Option<String> = None;

            if let Some(pos_map) = get_or_create_inner_dict(win_sec, "windowSizesAndPositions_1") {
                let k = find_key_variant(pos_map, &patch.window_id);
                if let Some(arr) = pos_map
                    .get(&k)
                    .and_then(|v| v.get("tuple"))
                    .and_then(JsonValue::as_array)
                {
                    if patch.desktop_w.is_none()
                        && let Some(v) = arr.get(4).and_then(JsonValue::as_i64)
                    {
                        dw = v.max(1);
                    }
                    if patch.desktop_h.is_none()
                        && let Some(v) = arr.get(5).and_then(JsonValue::as_i64)
                    {
                        dh = v.max(1);
                    }
                }
                pos_map.insert(
                    k,
                    serde_json::json!({ "tuple": [patch.eve_x, patch.eve_y, patch.eve_w, patch.eve_h, dw, dh] }),
                );
            }

            if let Some(open) = patch.open
                && let Some(open_map) = get_or_create_inner_dict(win_sec, "openWindows")
            {
                let k = find_key_variant(open_map, &patch.window_id);
                open_map.insert(k, JsonValue::Bool(open));
            }
            if let Some(min) = patch.minimized
                && let Some(min_map) = get_or_create_inner_dict(win_sec, "minimizedWindows")
            {
                let k = find_key_variant(min_map, &patch.window_id);
                min_map.insert(k, JsonValue::Bool(min));
            }
            if let Some(ref sid) = patch.stack_id
                && let Some(stack_map) = get_or_create_inner_dict(win_sec, "stacksWindows")
            {
                let k = find_key_variant(stack_map, &patch.window_id);
                if sid.is_empty() {
                    if let Some(cur) = stack_map.get(&k).and_then(JsonValue::as_str) {
                        let cur_stripped = strip_key_prefix(cur);
                        if !cur_stripped.is_empty() && cur_stripped.chars().all(|c| c.is_ascii_digit()) {
                            existing_stack_to_sync = Some(cur_stripped.to_owned());
                        } else {
                            stack_map.insert(k, JsonValue::Null);
                        }
                    }
                } else {
                    stack_map.insert(k, JsonValue::String(format!("bytes:{sid}")));
                    explicit_stack_to_sync = Some(sid.clone());
                }
            }
            if let Some(ref stack_id) = explicit_stack_to_sync {
                if let Some(pos_map) = get_or_create_inner_dict(win_sec, "windowSizesAndPositions_1") {
                    let sk = find_key_variant(pos_map, stack_id);
                    pos_map.insert(
                        sk,
                        serde_json::json!({ "tuple": [patch.eve_x, patch.eve_y, patch.eve_w, patch.eve_h, dw, dh] }),
                    );
                }
                if patch.open == Some(true)
                    && let Some(open_map) = get_or_create_inner_dict(win_sec, "openWindows")
                {
                    let sk = find_key_variant(open_map, stack_id);
                    open_map.insert(sk, JsonValue::Bool(true));
                }
                if patch.minimized == Some(false)
                    && let Some(min_map) = get_or_create_inner_dict(win_sec, "minimizedWindows")
                {
                    let sk = find_key_variant(min_map, stack_id);
                    min_map.insert(sk, JsonValue::Bool(false));
                }
            } else if let Some(num_stack) = existing_stack_to_sync
                && let Some(pos_map) = get_or_create_inner_dict(win_sec, "windowSizesAndPositions_1")
            {
                let sk = find_key_variant(pos_map, &num_stack);
                pos_map.insert(
                    sk,
                    serde_json::json!({ "tuple": [patch.eve_x, patch.eve_y, patch.eve_w, patch.eve_h, dw, dh] }),
                );
            }
        }

        // 将全部公共/自定义频道（排除 local 与 private_*）整齐收纳到 ChatWindowStack
        if stack_public_chats {
            let chat_rect = get_or_create_inner_dict(win_sec, "windowSizesAndPositions_1")
                .and_then(|pos_map| {
                    let ck = find_key_variant(pos_map, "ChatWindowStack");
                    pos_map.get(&ck).cloned()
                });
            let mut chat_keys: Vec<String> = Vec::new();
            for field in ["stacksWindows", "openWindows", "windowSizesAndPositions_1"] {
                if let Some(m) = get_or_create_inner_dict(win_sec, field) {
                    for k in m.keys() {
                        let stripped = strip_key_prefix(k);
                        let lower = stripped.to_ascii_lowercase();
                        if lower.starts_with("chatchannel_")
                            && lower != "chatchannel_local"
                            && !lower.starts_with("chatchannel_private_")
                            && !chat_keys.iter().any(|x| strip_key_prefix(x) == stripped)
                        {
                            chat_keys.push(k.clone());
                        }
                    }
                }
            }
            if let Some(stack_map) = get_or_create_inner_dict(win_sec, "stacksWindows") {
                for ck in &chat_keys {
                    stack_map.insert(ck.clone(), JsonValue::String("bytes:ChatWindowStack".to_owned()));
                }
            }
            if let Some(rect_val) = chat_rect
                && let Some(pos_map) = get_or_create_inner_dict(win_sec, "windowSizesAndPositions_1")
            {
                for ck in &chat_keys {
                    pos_map.insert(ck.clone(), rect_val.clone());
                }
            }
        }

        // 若打开探针扫描器，强制关闭 mapProbePanelEmbedded，使其从星系图分离并落入共享堆栈
        if patches
            .iter()
            .any(|p| p.window_id == "probeScannerWindow" && p.open == Some(true))
        {
            let ui_key = find_key_variant(root_map, "ui");
            if !root_map.contains_key(&ui_key) {
                root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
            }
            if let Some(ui_sec) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
                let emb_key = find_key_variant(ui_sec, "mapProbePanelEmbedded");
                let updated_tuple = ui_sec
                    .get_mut(&emb_key)
                    .and_then(|v| v.get_mut("tuple"))
                    .and_then(JsonValue::as_array_mut)
                    .is_some_and(|arr| {
                        if arr.len() == 2 {
                            arr[1] = JsonValue::Bool(false);
                            true
                        } else {
                            false
                        }
                    });
                if !updated_tuple {
                    ui_sec.insert(
                        emb_key,
                        serde_json::json!({ "tuple": ["long:134429433263547062", false] }),
                    );
                }
            }
        }

        match round_trip_encode(&root) {
            Ok(encoded) => {
                atomic_write(target, &encoded)?;
                updated += 1;
            }
            Err(e) => {
                skipped.push(format!("{}: {e}", target.display()));
            }
        }
    }

    Ok(SyncReport {
        backup_name: snap.name,
        updated_count: updated,
        skipped,
    })
}

/// 将账号 `core_user_*.dat` 的核心战斗特效（导弹、炮塔、特效、爆炸）全部打开（非土豆模式）。
pub fn enable_full_graphics(
    targets: &[PathBuf],
    backup_root: &Path,
    eve_running: bool,
) -> Result<SyncReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截画质设置写入".to_owned());
    }
    if targets.is_empty() {
        return Err("请至少指定一个目标 core_user_*.dat".to_owned());
    }
    let snap = create_snapshot(backup_root, "恢复全特效前自动备份", targets)?;
    const FULL_GFX_KEYS: [&str; 4] = [
        "missilesEnabled",
        "turretsEnabled",
        "effectsEnabled",
        "explosionEffectsEnabled",
    ];
    let mut updated = 0usize;
    let mut skipped = Vec::new();

    for target in targets {
        let bytes = match fs::read(target) {
            Ok(b) => b,
            Err(e) => {
                skipped.push(format!("{}: {e}", target.display()));
                continue;
            }
        };
        let decoded = match blue_marshal::decode(&bytes) {
            Ok(d) => d,
            Err(e) => {
                skipped.push(format!("{}: 解码跳过 ({e})", target.display()));
                continue;
            }
        };
        let mut root = blue_marshal::to_json(&decoded.value);
        let Some(root_map) = root.as_object_mut() else {
            skipped.push(format!("{}: 根节点非对象", target.display()));
            continue;
        };
        let ui_key = find_key_variant(root_map, "ui");
        if !root_map.contains_key(&ui_key) {
            root_map.insert(ui_key.clone(), JsonValue::Object(Map::new()));
        }
        if let Some(ui_map) = root_map.get_mut(&ui_key).and_then(JsonValue::as_object_mut) {
            for key_name in FULL_GFX_KEYS {
                let k = find_key_variant(ui_map, key_name);
                match ui_map.get_mut(&k) {
                    Some(JsonValue::Bool(b)) => *b = true,
                    Some(v) => *v = JsonValue::from(1),
                    None => {
                        ui_map.insert(k, JsonValue::from(1));
                    }
                }
            }
        }
        match round_trip_encode(&root) {
            Ok(encoded) => {
                atomic_write(target, &encoded)?;
                updated += 1;
            }
            Err(e) => {
                skipped.push(format!("{}: {e}", target.display()));
            }
        }
    }

    Ok(SyncReport {
        backup_name: snap.name,
        updated_count: updated,
        skipped,
    })
}

/// 可选择同步的 EVE 设置模块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncModule {
    /// 游戏内各窗口像素坐标与大小。
    WindowLayout,
    /// 总览标签与预设。
    Overview,
    /// 快捷键绑定。
    Shortcuts,
    /// 画面与特效（土豆模式优化）。
    GraphicsPotato,
    /// 音频与静音分类。
    Audio,
    /// “不再提示”确认弹窗静默设置。
    SuppressedDialogs,
    /// 聊天频道标签与窗口排布。
    Channels,
}

impl SyncModule {
    /// 判断 `blue.Marshal` dict 键名是否归属该模块（兼容欧服/国服常见键名）。
    pub fn matches_key(self, raw_key: &str) -> bool {
        let k = raw_key
            .trim_start_matches("utf8:")
            .trim_start_matches("bytes:")
            .to_ascii_lowercase();
        match self {
            Self::WindowLayout => {
                k.contains("window") || k.contains("stack") || k.contains("neocom") || k.contains("position")
            }
            Self::Overview => k.contains("overview") || k.contains("bracket") || k.contains("tab"),
            Self::Shortcuts => k.contains("shortcut") || k.contains("hotkey") || k.contains("keybind"),
            Self::GraphicsPotato => {
                k.contains("graphic")
                    || k.contains("effect")
                    || k.contains("turret")
                    || k.contains("missile")
                    || k.contains("trail")
                    || k.contains("asteroid")
                    || k.contains("shader")
                    || k.contains("shadow")
                    || k.contains("postprocess")
                    || k.contains("antialias")
            }
            Self::Audio => k.contains("audio") || k.contains("sound") || k.contains("volume") || k.contains("evevoice"),
            Self::SuppressedDialogs => k.contains("suppress") || k.contains("dialog") || k.contains("dontask"),
            Self::Channels => k.contains("channel") || k.contains("chat"),
        }
    }
}

/// 一次同步操作的报告。
#[derive(Debug, Clone)]
pub struct SyncReport {
    /// 自动创建的快照名称。
    pub backup_name: String,
    /// 成功写入的目标文件数。
    pub updated_count: usize,
    /// 跳过的目标文件及原因（例如解码不支持时降级保护）。
    pub skipped: Vec<String>,
}

/// 整文件安全克隆（先自动备份所有目标文件，再原子覆盖）。
pub fn clone_dat_files(
    source: &Path,
    targets: &[PathBuf],
    backup_root: &Path,
    eve_running: bool,
) -> Result<SyncReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截设置同步（请先关闭所有客户端）".to_owned());
    }
    if !source.is_file() {
        return Err(format!("源文件不存在: {}", source.display()));
    }
    let filtered: Vec<PathBuf> = targets.iter().filter(|t| *t != source).cloned().collect();
    if filtered.is_empty() {
        return Err("没有有效的目标 .dat 文件".to_owned());
    }
    let snap = create_snapshot(backup_root, "全量克隆前自动备份", &filtered)?;
    let bytes = fs::read(source).map_err(|e| format!("读取源文件失败: {e}"))?;

    let mut updated = 0usize;
    for target in &filtered {
        atomic_write(target, &bytes)?;
        updated += 1;
    }
    Ok(SyncReport {
        backup_name: snap.name,
        updated_count: updated,
        skipped: Vec::new(),
    })
}

/// 使用 `blue-marshal` 按模块选择性合并 `.dat` 设置。
/// 遇到不受支持的二进制标签（如 `TY_DBROW`）时安全跳过该文件并报告，绝不损坏原文件。
pub fn selective_sync_dat(
    source: &Path,
    targets: &[PathBuf],
    modules: &[SyncModule],
    backup_root: &Path,
    eve_running: bool,
) -> Result<SyncReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截精细同步（请先关闭所有客户端）".to_owned());
    }
    if modules.is_empty() {
        return Err("请至少勾选一个要同步的模块".to_owned());
    }
    let src_bytes = fs::read(source).map_err(|e| format!("读取源 .dat 失败: {e}"))?;
    let src_decoded =
        blue_marshal::decode(&src_bytes).map_err(|e| format!("源 .dat 解码失败（建议使用全量克隆）: {e}"))?;
    let src_json = blue_marshal::to_json(&src_decoded.value);

    let filtered: Vec<PathBuf> = targets.iter().filter(|t| *t != source).cloned().collect();
    if filtered.is_empty() {
        return Err("没有有效的目标 .dat 文件".to_owned());
    }
    let snap = create_snapshot(backup_root, "精细同步前自动备份", &filtered)?;

    let mut updated = 0usize;
    let mut skipped = Vec::new();
    for target in &filtered {
        let tgt_bytes = match fs::read(target) {
            Ok(b) => b,
            Err(e) => {
                skipped.push(format!("{}: 读取失败 ({e})", target.display()));
                continue;
            }
        };
        let tgt_decoded = match blue_marshal::decode(&tgt_bytes) {
            Ok(d) => d,
            Err(e) => {
                skipped.push(format!("{}: 解码跳过 ({e})", target.display()));
                continue;
            }
        };
        let mut tgt_json = blue_marshal::to_json(&tgt_decoded.value);
        merge_selected_keys(&src_json, &mut tgt_json, modules);

        let merged_val = match blue_marshal::from_json(&tgt_json) {
            Ok(v) => v,
            Err(e) => {
                skipped.push(format!("{}: JSON 回转失败 ({e})", target.display()));
                continue;
            }
        };
        let encoded = match blue_marshal::encode(&merged_val, &blue_marshal::EncodeOptions::default())
        {
            Ok(b) => b,
            Err(e) => {
                skipped.push(format!("{}: 重新编码失败 ({e})", target.display()));
                continue;
            }
        };
        atomic_write(target, &encoded)?;
        updated += 1;
    }

    Ok(SyncReport {
        backup_name: snap.name,
        updated_count: updated,
        skipped,
    })
}

fn merge_selected_keys(src: &JsonValue, tgt: &mut JsonValue, modules: &[SyncModule]) {
    if let (JsonValue::Object(src_map), JsonValue::Object(tgt_map)) = (src, tgt) {
        for (k, v) in src_map {
            if modules.iter().any(|m| m.matches_key(k)) {
                tgt_map.insert(k.clone(), v.clone());
            } else if let Some(tgt_child) = tgt_map.get_mut(k) {
                merge_selected_keys(v, tgt_child, modules);
            }
        }
    }
}

/// 对目标账号 `core_user_*.dat` 套用「副号土豆画质预设」（关闭炮火/导弹/尾迹/陨石/阴影/后期等高负载特效）。
pub fn apply_potato_graphics(
    targets: &[PathBuf],
    backup_root: &Path,
    eve_running: bool,
) -> Result<SyncReport, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截土豆画质写入".to_owned());
    }
    if targets.is_empty() {
        return Err("请先选择至少一个目标账号 core_user_*.dat".to_owned());
    }
    let snap = create_snapshot(backup_root, "套用土豆画质前自动备份", targets)?;
    let mut updated = 0usize;
    let mut skipped = Vec::new();

    for target in targets {
        let bytes = match fs::read(target) {
            Ok(b) => b,
            Err(e) => {
                skipped.push(format!("{}: {e}", target.display()));
                continue;
            }
        };
        let decoded = match blue_marshal::decode(&bytes) {
            Ok(d) => d,
            Err(e) => {
                skipped.push(format!("{}: 解码跳过 ({e})", target.display()));
                continue;
            }
        };
        let mut json = blue_marshal::to_json(&decoded.value);
        let changed = disable_heavy_fx(&mut json);
        if changed == 0 {
            skipped.push(format!("{}: 未发现可调特效键", target.display()));
            continue;
        }
        let val = blue_marshal::from_json(&json).map_err(|e| e.to_string())?;
        let enc = blue_marshal::encode(&val, &blue_marshal::EncodeOptions::default())
            .map_err(|e| e.to_string())?;
        atomic_write(target, &enc)?;
        updated += 1;
    }

    Ok(SyncReport {
        backup_name: snap.name,
        updated_count: updated,
        skipped,
    })
}

fn disable_heavy_fx(node: &mut JsonValue) -> usize {
    const FX_DISABLE_TOKENS: [&str; 6] = [
        "turret",
        "missile",
        "trail",
        "asteroid",
        "effects",
        "postprocess",
    ];
    let mut count = 0usize;
    match node {
        JsonValue::Object(map) => {
            count += disable_heavy_fx_in_map(map, &FX_DISABLE_TOKENS);
        }
        JsonValue::Array(arr) => {
            for item in arr {
                count += disable_heavy_fx(item);
            }
        }
        _ => {}
    }
    count
}

fn disable_heavy_fx_in_map(map: &mut Map<String, JsonValue>, tokens: &[&str]) -> usize {
    let mut count = 0usize;
    for (k, v) in map.iter_mut() {
        let lower = k.to_ascii_lowercase();
        if tokens.iter().any(|t| lower.contains(t))
            && let JsonValue::Bool(b) = v
            && *b
        {
            *v = JsonValue::Bool(false);
            count += 1;
            continue;
        }
        count += disable_heavy_fx(v);
    }
    count
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_file_name(format!(".exbuddy-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换 {} 失败: {e}", path.display())
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blue_marshal::{EncodeOptions, encode, from_json};

    #[test]
    fn selective_sync_merges_only_selected_modules() {
        let dir = std::env::temp_dir().join(format!("exbuddy-sync-test-{}", uuid::Uuid::new_v4()));
        let backup_root = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();

        let make_dat = |win_val: i64, note_val: &str| {
            let j = serde_json::json!({
                "utf8:windowPositions": win_val,
                "utf8:personalNote": format!("utf8:{note_val}"),
            });
            let val = from_json(&j).unwrap();
            encode(&val, &EncodeOptions::default()).unwrap()
        };

        let src = dir.join("core_char_1.dat");
        let tgt = dir.join("core_char_2.dat");
        fs::write(&src, make_dat(100, "master")).unwrap();
        fs::write(&tgt, make_dat(200, "alt")).unwrap();

        let report = selective_sync_dat(
            &src,
            std::slice::from_ref(&tgt),
            &[SyncModule::WindowLayout],
            &backup_root,
            false,
        )
        .expect("selective sync");
        assert_eq!(report.updated_count, 1);
        assert!(report.skipped.is_empty());

        let decoded = blue_marshal::decode(&fs::read(&tgt).unwrap()).unwrap();
        let json = blue_marshal::to_json(&decoded.value);
        assert_eq!(json["utf8:windowPositions"], 100);
        assert_eq!(json["utf8:personalNote"], "utf8:alt");

        // Running client guard blocks write
        assert!(
            clone_dat_files(&src, std::slice::from_ref(&tgt), &backup_root, true).is_err(),
            "must block while EVE is running"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn patches_char_layout_and_enables_full_graphics() {
        let dir = std::env::temp_dir().join(format!("exbuddy-patch-test-{}", uuid::Uuid::new_v4()));
        let backup_root = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();

        let char_file = dir.join("core_char_99.dat");
        let char_json = serde_json::json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": {
                    "tuple": [
                        "long:134429433263547062",
                        {
                            "bytes:ChatWindowStack": { "tuple": [10, 800, 450, 350, 2048, 1204] },
                            "bytes:chatchannel_local": { "tuple": [10, 800, 450, 350, 2048, 1204] },
                            "bytes:chatchannel_corp": { "tuple": [20, 700, 400, 300, 2048, 1204] },
                            "bytes:110": { "tuple": [300, 16, 300, 300, 2048, 1204] }
                        }
                    ]
                },
                "bytes:openWindows": {
                    "tuple": ["long:134429433263547062", { "bytes:chatchannel_corp": true }]
                },
                "bytes:stacksWindows": {
                    "tuple": ["long:134429433263547062", { "bytes:chatchannel_local": "bytes:110" }]
                }
            }
        });
        fs::write(&char_file, round_trip_encode(&char_json).unwrap()).unwrap();

        let rep = patch_eve_char_layout(
            std::slice::from_ref(&char_file),
            &[WindowPatchSpec {
                window_id: "chatchannel_local".to_owned(),
                eve_x: 265,
                eve_y: 16,
                eve_w: 295,
                eve_h: 344,
                desktop_w: None,
                desktop_h: None,
                open: Some(true),
                minimized: Some(false),
                stack_id: Some(String::new()),
            }],
            true,
            &backup_root,
            false,
        )
        .expect("patch layout");
        assert_eq!(rep.updated_count, 1);
        assert!(rep.skipped.is_empty());

        let out_j = crate::inspect::decode_dat_json(&char_file).unwrap();
        let pos = &out_j["bytes:windows"]["bytes:windowSizesAndPositions_1"]["tuple"][1];
        assert_eq!(pos["bytes:110"]["tuple"][0], 265);
        assert_eq!(
            out_j["bytes:windows"]["bytes:stacksWindows"]["tuple"][1]["bytes:chatchannel_corp"],
            "bytes:ChatWindowStack"
        );

        let user_file = dir.join("core_user_99.dat");
        let user_json = serde_json::json!({
            "bytes:ui": {
                "bytes:missilesEnabled": 0,
                "bytes:turretsEnabled": 1,
                "bytes:explosionEffectsEnabled": 0
            }
        });
        fs::write(&user_file, round_trip_encode(&user_json).unwrap()).unwrap();
        let rep2 = enable_full_graphics(std::slice::from_ref(&user_file), &backup_root, false)
            .expect("full gfx");
        assert_eq!(rep2.updated_count, 1);
        let u_out = crate::inspect::decode_dat_json(&user_file).unwrap();
        assert_eq!(u_out["bytes:ui"]["bytes:missilesEnabled"], 1);
        assert_eq!(u_out["bytes:ui"]["bytes:explosionEffectsEnabled"], 1);
        assert_eq!(u_out["bytes:ui"]["bytes:effectsEnabled"], 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stacks_directional_and_probe_scanner_together() {
        let dir = std::env::temp_dir().join(format!("exbuddy-scan-stack-{}", uuid::Uuid::new_v4()));
        let backup_root = dir.join("backups");
        fs::create_dir_all(&dir).unwrap();

        let char_file = dir.join("core_char_101.dat");
        let char_json = serde_json::json!({
            "bytes:windows": {
                "bytes:windowSizesAndPositions_1": {
                    "tuple": ["long:134429433263547062", {}]
                },
                "bytes:openWindows": {
                    "tuple": ["long:134429433263547062", {}]
                },
                "bytes:minimizedWindows": {
                    "tuple": ["long:134429433263547062", {}]
                },
                "bytes:stacksWindows": {
                    "tuple": ["long:134429433263547062", {}]
                }
            },
            "bytes:ui": {
                "bytes:mapProbePanelEmbedded": {
                    "tuple": ["long:134429433263547062", true]
                }
            }
        });
        fs::write(&char_file, round_trip_encode(&char_json).unwrap()).unwrap();

        let rep = patch_eve_char_layout(
            std::slice::from_ref(&char_file),
            &[
                WindowPatchSpec {
                    window_id: "directionalScannerWindow".to_owned(),
                    eve_x: 652,
                    eve_y: 16,
                    eve_w: 390,
                    eve_h: 340,
                    desktop_w: None,
                    desktop_h: None,
                    open: Some(true),
                    minimized: Some(false),
                    stack_id: Some("777".to_owned()),
                },
                WindowPatchSpec {
                    window_id: "probeScannerWindow".to_owned(),
                    eve_x: 652,
                    eve_y: 16,
                    eve_w: 390,
                    eve_h: 340,
                    desktop_w: None,
                    desktop_h: None,
                    open: Some(true),
                    minimized: Some(false),
                    stack_id: Some("777".to_owned()),
                },
            ],
            false,
            &backup_root,
            false,
        )
        .expect("stack scanners");
        assert_eq!(rep.updated_count, 1);
        assert!(rep.skipped.is_empty());

        let out = crate::inspect::decode_dat_json(&char_file).unwrap();
        let stacks = &out["bytes:windows"]["bytes:stacksWindows"]["tuple"][1];
        let pos = &out["bytes:windows"]["bytes:windowSizesAndPositions_1"]["tuple"][1];
        let open = &out["bytes:windows"]["bytes:openWindows"]["tuple"][1];
        let min = &out["bytes:windows"]["bytes:minimizedWindows"]["tuple"][1];
        assert_eq!(stacks["bytes:directionalScannerWindow"], "bytes:777");
        assert_eq!(stacks["bytes:probeScannerWindow"], "bytes:777");
        assert_eq!(
            pos["bytes:777"]["tuple"],
            serde_json::json!([652, 16, 390, 340, 2048, 1204])
        );
        assert_eq!(open["bytes:777"], true);
        assert_eq!(min["bytes:777"], false);
        assert_eq!(out["bytes:ui"]["bytes:mapProbePanelEmbedded"]["tuple"][1], false);

        let _ = fs::remove_dir_all(&dir);
    }
}
