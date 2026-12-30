//! EVE `core_public__.yaml`（全账号共用图形档位、分辨率、UI 缩放、字体大小与音量）无损读写。
//!
//! 保留原始时间戳与全部未知键；修改前强制进程锁与快照备份，原子替换写盘。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::backup::create_snapshot;

/// 全账号共用显示、画质与音量配置（对应 `core_public__.yaml`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvePublicConfig {
    /// 窗口模式：`0`=全屏，`1`=窗口化，`2`=固定窗口（无边框全屏）。
    pub window_mode: i64,
    /// 目标窗口/屏幕宽（像素）。
    pub window_width: i64,
    /// 目标窗口/屏幕高（像素）。
    pub window_height: i64,
    /// 窗口模式 UI 缩放（例如 `1.0` / `1.25`）。
    pub ui_scale_windowed: f64,
    /// 全屏/固定窗口模式 UI 缩放。
    pub ui_scale_fullscreen: f64,
    /// 客户端全局字体大小（`0`=小，`1`=中，`2`=大，`3`=特大）。
    pub client_font_size: i64,
    /// 着色器品质（0..=2）。
    pub shader_quality: i64,
    /// 贴图品质（0..=2）。
    pub texture_quality: i64,
    /// 模型细节品质 LOD（0..=2）。
    pub lod_quality: i64,
    /// 阴影品质（0..=2）。
    pub shadow_quality: i64,
    /// 后处理品质（0..=2）。
    pub post_processing_quality: i64,
    /// 环境光遮蔽 AO 品质（0..=4）。
    pub ao_quality: i64,
    /// 反射品质（0..=4）。
    pub reflection_quality: i64,
    /// 体积光/云雾品质（0..=3）。
    pub volumetric_quality: i64,
    /// 抗锯齿档位（0..=3）。
    pub anti_aliasing: i64,
    /// 景深效果。
    pub dof_enabled: bool,
    /// 帧生成开关。
    pub frame_generation: bool,
    /// 亮度（0.5..=1.5）。
    pub brightness: f64,
    /// 角色布料模拟（0/1）。
    pub char_cloth_simulation: i64,
    /// 角色贴图品质（0..=2）。
    pub char_texture_quality: i64,
    /// 超分技术（0=关，1=FSR1，2=FSR2，3=DLSS，4=自动）。
    pub upscaling_technique: i64,
    /// 超分档位（1=超性能，2=性能，3=平衡，4=画质/自动；EVE 不接受 0）。
    pub upscaling_setting: i64,
    /// 快速捏人开关（0/1）。
    pub fast_character_creation: i64,
    /// 主音量（0.0..=1.0）。
    pub master_volume: f64,
    /// 环境世界音量（0.0..=1.0）。
    pub world_volume: f64,
    /// 界面音效音量（0.0..=1.0）。
    pub ui_gain: f64,
    /// 背景音乐音量（0.0..=1.0）。
    pub eveamp_gain: f64,
    /// 语音音量（0.0..=1.0）。
    pub evevoice_gain: f64,
    /// 战斗音乐开关（0/1）。
    pub use_combat_music: i64,
    /// 抑制炮塔音效（0/1）。
    pub suppress_turret: i64,
}

impl Default for EvePublicConfig {
    fn default() -> Self {
        Self {
            window_mode: 1,
            window_width: 2560,
            window_height: 1506,
            ui_scale_windowed: 1.25,
            ui_scale_fullscreen: 1.25,
            client_font_size: 3,
            shader_quality: 1,
            texture_quality: 2,
            lod_quality: 2,
            shadow_quality: 0,
            post_processing_quality: 0,
            ao_quality: 3,
            reflection_quality: 4,
            volumetric_quality: 0,
            anti_aliasing: 0,
            dof_enabled: false,
            frame_generation: false,
            brightness: 1.0,
            char_cloth_simulation: 1,
            char_texture_quality: 2,
            upscaling_technique: 4,
            upscaling_setting: 4,
            fast_character_creation: 1,
            master_volume: 0.7,
            world_volume: 0.7,
            ui_gain: 0.5,
            eveamp_gain: 0.5,
            evevoice_gain: 0.9,
            use_combat_music: 1,
            suppress_turret: 0,
        }
    }
}

impl EvePublicConfig {
    /// 返回当前窗口模式对应的 UI 缩放倍率（安全夹取在 `0.75..=2.0`）。
    pub fn active_ui_scale(&self) -> f64 {
        let s = if self.window_mode == 1 {
            self.ui_scale_windowed
        } else {
            self.ui_scale_fullscreen
        };
        if s.is_finite() {
            s.clamp(0.75, 2.0)
        } else {
            1.0
        }
    }

    /// 根据分辨率与当前 UI 缩放计算 EVE 内部逻辑桌面尺寸 `(desktop_w, desktop_h)`。
    pub fn logical_desktop(&self) -> (i64, i64) {
        let scale = self.active_ui_scale();
        let w = (self.window_width.max(800) as f64 / scale).round() as i64;
        let h = (self.window_height.max(600) as f64 / scale).round() as i64;
        (w.max(800), h.max(600))
    }

    /// 套用一键画质预设（`"low"` 极致省资源 / `"balanced"` 均衡 / `"ultra"` 全开高画质）。
    pub fn apply_graphics_preset(&mut self, preset: &str) {
        match preset {
            "low" => {
                self.shader_quality = 1;
                self.texture_quality = 0;
                self.lod_quality = 0;
                self.shadow_quality = 0;
                self.post_processing_quality = 0;
                self.ao_quality = 0;
                self.reflection_quality = 0;
                self.volumetric_quality = 0;
                self.anti_aliasing = 0;
                self.dof_enabled = false;
                self.frame_generation = false;
                self.char_cloth_simulation = 0;
                self.char_texture_quality = 0;
                self.upscaling_technique = 0;
                self.upscaling_setting = 1;
            }
            "ultra" => {
                self.shader_quality = 2;
                self.texture_quality = 2;
                self.lod_quality = 2;
                self.shadow_quality = 2;
                self.post_processing_quality = 2;
                self.ao_quality = 4;
                self.reflection_quality = 4;
                self.volumetric_quality = 3;
                self.anti_aliasing = 3;
                self.dof_enabled = true;
                self.char_cloth_simulation = 1;
                self.char_texture_quality = 2;
            }
            _ => {
                // balanced
                self.shader_quality = 1;
                self.texture_quality = 2;
                self.lod_quality = 2;
                self.shadow_quality = 0;
                self.post_processing_quality = 0;
                self.ao_quality = 2;
                self.reflection_quality = 2;
                self.volumetric_quality = 0;
                self.anti_aliasing = 1;
                self.dof_enabled = false;
                self.char_cloth_simulation = 1;
                self.char_texture_quality = 1;
            }
        }
    }
}

/// 解析 `key: [timestamp, value]` 单行条目，返回 `(key, timestamp, raw_value)`。
fn parse_inline_entry(line: &str) -> Option<(&str, &str, &str)> {
    let trimmed = line.strip_prefix("  ")?;
    if trimmed.starts_with(' ') || trimmed.starts_with('-') {
        return None;
    }
    let (key, rest) = trimmed.split_once(':')?;
    let rest = rest.trim();
    if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let (ts, val) = inner.split_once(',')?;
        return Some((key.trim(), ts.trim(), val.trim()));
    }
    None
}

fn parse_i64_or(s: &str, fallback: i64) -> i64 {
    s.trim().parse::<i64>().unwrap_or(fallback)
}

fn parse_f64_or(s: &str, fallback: f64) -> f64 {
    s.trim().parse::<f64>().unwrap_or(fallback)
}

fn parse_bool_or(s: &str, fallback: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => true,
        "false" | "0" => false,
        _ => fallback,
    }
}

/// 提取 inline map 字符串中的数值字段（如 `{adapter: 0, height: 1506, width: 2560}`）。
fn extract_map_i64(block: &str, field: &str) -> Option<i64> {
    let needle = format!("{field}:");
    let idx = block.find(&needle)?;
    let after = block[idx + needle.len()..].trim_start();
    let end = after
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(after.len());
    after[..end].parse::<i64>().ok()
}

/// 替换 inline map 字符串中的数值字段（如 `height: 1506` → `height: 1080`）。
fn replace_map_i64(block: &str, field: &str, value: i64) -> String {
    let needle = format!("{field}:");
    let Some(idx) = block.find(&needle) else {
        return block.to_owned();
    };
    let val_start = idx + needle.len();
    let after = &block[val_start..];
    let ws_len = after.len() - after.trim_start().len();
    let num_part = &after[ws_len..];
    let num_len = num_part
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(num_part.len());
    if num_len == 0 {
        return block.to_owned();
    }
    let mut out = String::with_capacity(block.len() + 8);
    out.push_str(&block[..val_start + ws_len]);
    out.push_str(&value.to_string());
    out.push_str(&num_part[num_len..]);
    out
}

fn fmt_f64_yaml(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{rounded:.1}")
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').to_owned()
    }
}

/// 从原始 YAML 文本解析 [`EvePublicConfig`]。
pub fn parse_public_yaml_content(raw: &str) -> EvePublicConfig {
    let mut cfg = EvePublicConfig::default();
    let mut section = "";
    let mut windowed_wh: Option<(i64, i64)> = None;
    let mut fixed_wh: Option<(i64, i64)> = None;
    let mut full_wh: Option<(i64, i64)> = None;

    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if !line.starts_with(' ') && trimmed.ends_with(':') {
            section = trimmed.trim_end_matches(':');
            i += 1;
            continue;
        }

        // 处理 2~3 行分辨率块（WindowedSettings / FixedWindowSettings / FullScreenSettings）
        if section == "device"
            && let Some(key) = line.strip_prefix("  ").and_then(|s| s.strip_suffix(':'))
            && matches!(key, "WindowedSettings" | "FixedWindowSettings" | "FullScreenSettings")
        {
            let mut combined = String::new();
            let mut j = i + 1;
            while j < lines.len() {
                let l = lines[j];
                if l.starts_with("  - ") || l.starts_with("    ") {
                    combined.push(' ');
                    combined.push_str(l.trim());
                    j += 1;
                } else {
                    break;
                }
            }
            if let (Some(w), Some(h)) = (
                extract_map_i64(&combined, "width"),
                extract_map_i64(&combined, "height"),
            ) {
                match key {
                    "WindowedSettings" => windowed_wh = Some((w, h)),
                    "FixedWindowSettings" => fixed_wh = Some((w, h)),
                    "FullScreenSettings" => full_wh = Some((w, h)),
                    _ => {}
                }
            }
            i = j;
            continue;
        }

        if let Some((key, _ts, val)) = parse_inline_entry(line) {
            match (section, key) {
                ("audio", "masterVolume") => cfg.master_volume = parse_f64_or(val, cfg.master_volume),
                ("audio", "worldVolume") => cfg.world_volume = parse_f64_or(val, cfg.world_volume),
                ("audio", "uiGain") => cfg.ui_gain = parse_f64_or(val, cfg.ui_gain),
                ("audio", "eveampGain") => cfg.eveamp_gain = parse_f64_or(val, cfg.eveamp_gain),
                ("audio", "evevoiceGain") => cfg.evevoice_gain = parse_f64_or(val, cfg.evevoice_gain),
                ("audio", "useCombatMusic") => cfg.use_combat_music = parse_i64_or(val, cfg.use_combat_music),
                ("audio", "suppressTurret") => cfg.suppress_turret = parse_i64_or(val, cfg.suppress_turret),
                ("device", "WindowMode") => cfg.window_mode = parse_i64_or(val, cfg.window_mode),
                ("device", "UIScaleWindowed") => cfg.ui_scale_windowed = parse_f64_or(val, cfg.ui_scale_windowed),
                ("device", "UIScaleFullscreen") => cfg.ui_scale_fullscreen = parse_f64_or(val, cfg.ui_scale_fullscreen),
                ("device", "shaderQuality") => cfg.shader_quality = parse_i64_or(val, cfg.shader_quality),
                ("device", "textureQuality") => cfg.texture_quality = parse_i64_or(val, cfg.texture_quality),
                ("device", "lodQuality") => cfg.lod_quality = parse_i64_or(val, cfg.lod_quality),
                ("device", "shadowQuality") => cfg.shadow_quality = parse_i64_or(val, cfg.shadow_quality),
                ("device", "postProcessingQuality") => cfg.post_processing_quality = parse_i64_or(val, cfg.post_processing_quality),
                ("device", "aoQuality") => cfg.ao_quality = parse_i64_or(val, cfg.ao_quality),
                ("device", "reflectionQuality") => cfg.reflection_quality = parse_i64_or(val, cfg.reflection_quality),
                ("device", "volumetricQuality") => cfg.volumetric_quality = parse_i64_or(val, cfg.volumetric_quality),
                ("device", "antiAliasing") => cfg.anti_aliasing = parse_i64_or(val, cfg.anti_aliasing),
                ("device", "dofEnabled") => cfg.dof_enabled = parse_bool_or(val, cfg.dof_enabled),
                ("device", "frameGeneration") => cfg.frame_generation = parse_bool_or(val, cfg.frame_generation),
                ("device", "brightness") => cfg.brightness = parse_f64_or(val, cfg.brightness),
                ("device", "charClothSimulation") => cfg.char_cloth_simulation = parse_i64_or(val, cfg.char_cloth_simulation),
                ("device", "charTextureQuality") => cfg.char_texture_quality = parse_i64_or(val, cfg.char_texture_quality),
                ("device", "upscalingTechnique") => cfg.upscaling_technique = parse_i64_or(val, cfg.upscaling_technique),
                ("device", "upscalingSetting") => cfg.upscaling_setting = parse_i64_or(val, cfg.upscaling_setting),
                ("device", "fastCharacterCreation") => cfg.fast_character_creation = parse_i64_or(val, cfg.fast_character_creation),
                ("ui", "clientFontSize") => cfg.client_font_size = parse_i64_or(val, cfg.client_font_size),
                _ => {}
            }
        }
        i += 1;
    }

    let picked = match cfg.window_mode {
        0 => full_wh.or(fixed_wh).or(windowed_wh),
        2 => fixed_wh.or(windowed_wh).or(full_wh),
        _ => windowed_wh.or(fixed_wh).or(full_wh),
    };
    if let Some((w, h)) = picked {
        cfg.window_width = w;
        cfg.window_height = h;
    }
    cfg
}

/// 将 [`EvePublicConfig`] 外科手术式写回原始 YAML 文本，保留全部时间戳与未知键。
pub fn update_public_yaml_content(raw: &str, cfg: &EvePublicConfig) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut section = "";
    let mut in_res_block: Option<&str> = None;

    for line in lines {
        let trimmed = line.trim();
        if !line.starts_with(' ') && trimmed.ends_with(':') {
            section = trimmed.trim_end_matches(':');
            in_res_block = None;
            out.push(line.to_owned());
            continue;
        }

        if section == "device"
            && let Some(key) = line.strip_prefix("  ").and_then(|s| s.strip_suffix(':'))
            && matches!(key, "WindowedSettings" | "FixedWindowSettings" | "FullScreenSettings")
        {
            in_res_block = Some(key);
            out.push(line.to_owned());
            continue;
        }

        if let Some(block_key) = in_res_block {
            if line.starts_with("  - ") || line.starts_with("    ") {
                let target_active = (block_key == "WindowedSettings" && cfg.window_mode == 1)
                    || (block_key == "FixedWindowSettings" && cfg.window_mode == 2)
                    || (block_key == "FullScreenSettings" && cfg.window_mode == 0);
                if target_active {
                    let mut updated = replace_map_i64(line, "width", cfg.window_width.max(800));
                    updated = replace_map_i64(&updated, "height", cfg.window_height.max(600));
                    out.push(updated);
                } else {
                    out.push(line.to_owned());
                }
                continue;
            }
            in_res_block = None;
        }

        if let Some((key, ts, _old)) = parse_inline_entry(line) {
            let new_val: Option<String> = match (section, key) {
                ("audio", "masterVolume") => Some(fmt_f64_yaml(cfg.master_volume.clamp(0.0, 1.0))),
                ("audio", "worldVolume") => Some(fmt_f64_yaml(cfg.world_volume.clamp(0.0, 1.0))),
                ("audio", "uiGain") => Some(fmt_f64_yaml(cfg.ui_gain.clamp(0.0, 1.0))),
                ("audio", "eveampGain") => Some(fmt_f64_yaml(cfg.eveamp_gain.clamp(0.0, 1.0))),
                ("audio", "evevoiceGain") => Some(fmt_f64_yaml(cfg.evevoice_gain.clamp(0.0, 1.0))),
                ("audio", "useCombatMusic") => Some(cfg.use_combat_music.clamp(0, 1).to_string()),
                ("audio", "suppressTurret") => Some(cfg.suppress_turret.clamp(0, 1).to_string()),
                ("device", "WindowMode") => Some(cfg.window_mode.clamp(0, 2).to_string()),
                ("device", "UIScaleWindowed") => Some(fmt_f64_yaml(cfg.ui_scale_windowed.clamp(0.75, 2.0))),
                ("device", "UIScaleFullscreen") => Some(fmt_f64_yaml(cfg.ui_scale_fullscreen.clamp(0.75, 2.0))),
                ("device", "UIScaleWindowedSetAutomatically") => Some("false".to_owned()),
                ("device", "shaderQuality") => Some(cfg.shader_quality.clamp(0, 2).to_string()),
                ("device", "textureQuality") => Some(cfg.texture_quality.clamp(0, 2).to_string()),
                ("device", "lodQuality") => Some(cfg.lod_quality.clamp(0, 2).to_string()),
                ("device", "shadowQuality") => Some(cfg.shadow_quality.clamp(0, 2).to_string()),
                ("device", "postProcessingQuality") => Some(cfg.post_processing_quality.clamp(0, 2).to_string()),
                ("device", "aoQuality") => Some(cfg.ao_quality.clamp(0, 4).to_string()),
                ("device", "reflectionQuality") => Some(cfg.reflection_quality.clamp(0, 4).to_string()),
                ("device", "volumetricQuality") => Some(cfg.volumetric_quality.clamp(0, 3).to_string()),
                ("device", "antiAliasing") => Some(cfg.anti_aliasing.clamp(0, 3).to_string()),
                ("device", "dofEnabled") => Some(if cfg.dof_enabled { "true" } else { "false" }.to_owned()),
                ("device", "frameGeneration") => Some(if cfg.frame_generation { "true" } else { "false" }.to_owned()),
                ("device", "brightness") => Some(fmt_f64_yaml(cfg.brightness.clamp(0.5, 1.5))),
                ("device", "charClothSimulation") => Some(cfg.char_cloth_simulation.clamp(0, 1).to_string()),
                ("device", "charTextureQuality") => Some(cfg.char_texture_quality.clamp(0, 2).to_string()),
                ("device", "upscalingTechnique") => Some(cfg.upscaling_technique.clamp(0, 4).to_string()),
                ("device", "upscalingSetting") => Some(cfg.upscaling_setting.clamp(1, 4).to_string()),
                ("device", "fastCharacterCreation") => Some(cfg.fast_character_creation.clamp(0, 1).to_string()),
                ("ui", "clientFontSize") => Some(cfg.client_font_size.clamp(0, 3).to_string()),
                _ => None,
            };
            if let Some(nv) = new_val {
                out.push(format!("  {key}: [{ts}, {nv}]"));
                continue;
            }
        }
        out.push(line.to_owned());
    }

    let mut joined = out.join("\n");
    if raw.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// 从磁盘读取 `core_public__.yaml`。
pub fn load_public_yaml(path: &Path) -> Result<EvePublicConfig, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    Ok(parse_public_yaml_content(&raw))
}

/// 安全保存 `core_public__.yaml`（进程锁 + 自动备份 + 原子替换）。
pub fn save_public_yaml(
    path: &Path,
    cfg: &EvePublicConfig,
    backup_root: &Path,
    eve_running: bool,
) -> Result<String, String> {
    if eve_running {
        return Err("检测到 EVE 客户端正在运行，已拦截 core_public__.yaml 写入".to_owned());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    let snap = create_snapshot(backup_root, "保存 core_public__.yaml 前自动备份", &[path.to_path_buf()])?;
    let updated = update_public_yaml_content(&raw, cfg);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_eve_public_yaml_preserving_unknown_keys() {
        let sample = "\
audio:
  eveampGain: [134429468225762205, 0.5]
  masterVolume: [134429468225762205, 0.7]
  useCombatMusic: [134429468225762205, 1]
  suppressTurret: [134429468225762205, 0]
  unknownAudioFlag: [134429468225762205, 42]
device:
  UIScaleWindowed: [134429468225762205, 1.25]
  UIScaleWindowedSetAutomatically: [134429468225762205, true]
  WindowMode: [134429480994666981, 1]
  WindowedSettings:
  - 134429480994666981
  - {adapter: 0, height: 1506, left: 0, presentInterval: 1, showState: 1, top: 0,
    width: 2560}
  shaderQuality: [134429480994666981, 1]
  dofEnabled: [134429480043865219, false]
  frameGeneration: [134429480043865219, false]
  brightness: [134429480043865219, 1.0]
  upscalingTechnique: [134429480043865219, 4]
  upscalingSetting: [134429480043865219, 4]
  fastCharacterCreation: [134429480043865219, 1]
  customDeviceKey: [134429480994666981, hello]
ui:
  clientFontSize: [134429480838756153, 3]
";
        let mut cfg = parse_public_yaml_content(sample);
        assert_eq!(cfg.window_width, 2560);
        assert_eq!(cfg.window_height, 1506);
        assert_eq!(cfg.logical_desktop(), (2048, 1205));
        assert_eq!(cfg.client_font_size, 3);
        assert!(!cfg.dof_enabled);
        assert_eq!(cfg.upscaling_technique, 4);
        assert_eq!(cfg.upscaling_setting, 4);
        assert_eq!(cfg.fast_character_creation, 1);

        cfg.window_width = 1920;
        cfg.window_height = 1080;
        cfg.ui_scale_windowed = 1.0;
        cfg.shader_quality = 2;
        cfg.dof_enabled = true;
        cfg.frame_generation = true;
        cfg.brightness = 1.15;
        cfg.upscaling_technique = 3;
        cfg.upscaling_setting = 2;
        cfg.fast_character_creation = 0;
        cfg.use_combat_music = 0;
        cfg.suppress_turret = 1;
        cfg.master_volume = 0.4;
        cfg.client_font_size = 1;

        let out = update_public_yaml_content(sample, &cfg);
        assert!(out.contains("unknownAudioFlag: [134429468225762205, 42]"));
        assert!(out.contains("customDeviceKey: [134429480994666981, hello]"));
        assert!(out.contains("UIScaleWindowedSetAutomatically: [134429468225762205, false]"));

        let reparsed = parse_public_yaml_content(&out);
        assert_eq!(reparsed.window_width, 1920);
        assert_eq!(reparsed.window_height, 1080);
        assert_eq!(reparsed.ui_scale_windowed, 1.0);
        assert_eq!(reparsed.shader_quality, 2);
        assert!(reparsed.dof_enabled);
        assert!(reparsed.frame_generation);
        assert!((reparsed.brightness - 1.15).abs() < 1e-6);
        assert_eq!(reparsed.upscaling_technique, 3);
        assert_eq!(reparsed.upscaling_setting, 2);
        assert_eq!(reparsed.fast_character_creation, 0);
        assert_eq!(reparsed.use_combat_music, 0);
        assert_eq!(reparsed.suppress_turret, 1);
        assert!((reparsed.master_volume - 0.4).abs() < 1e-6);
        assert_eq!(reparsed.client_font_size, 1);

        // 验证 upscalingSetting=0 会被强制夹取为安全值 1，且低画质预设不会写入 shaderQuality=0
        cfg.upscaling_setting = 0;
        let clamped = parse_public_yaml_content(&update_public_yaml_content(&out, &cfg));
        assert_eq!(clamped.upscaling_setting, 1);

        let mut low = EvePublicConfig::default();
        low.apply_graphics_preset("low");
        assert_eq!(low.shader_quality, 1);
        assert_eq!(low.upscaling_technique, 0);
        assert_eq!(low.upscaling_setting, 1);
    }
}
