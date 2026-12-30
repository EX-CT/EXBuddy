//! 标准 MCP JSON-RPC 2.0 协议处理器（Streamable HTTP `POST /mcp`）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use exbuddy_core::Preset;
use exbuddy_settings::{
    CORE_CATEGORIES, EveGroupsCache, EveStudioDocument, SimSceneMode, StudioApplyOptions,
    SyncModule, WindowPatchSpec, apply_potato_graphics, apply_studio_document,
    audit_preset_missing_in_category, clone_dat_files, delete_eve_profile,
    detect_eve_launcher_language, detect_studio_collisions, enable_full_graphics,
    inspect_eve_dat, list_eve_profiles, list_overview_files, list_snapshots, load_eve_profile,
    load_prefs_ini, load_studio_document, patch_eve_char_layout, restore_snapshot,
    save_eve_profile, scan_eve_settings, selective_sync_dat, sync_groups_from_esi,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::schema::{AppSettingsPatch, BridgeCommand, OverlayFeedItem, ReplyStagedPayload};
use crate::server::BridgeState;

fn auth_ok(headers: &HeaderMap, expected: &str) -> bool {
    if expected.is_empty() {
        return true;
    }
    let Some(val) = headers.get("authorization").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    val.strip_prefix("Bearer ")
        .is_some_and(|tok| tok.trim() == expected)
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

fn tool_text(text: Value, is_error: bool) -> Value {
    let body = match text {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_else(|_| other.to_string()),
    };
    json!({
        "content": [{ "type": "text", "text": body }],
        "isError": is_error,
    })
}

fn profiles_dir_from_root(data_root: &str) -> PathBuf {
    Path::new(data_root).join("eve-profiles")
}

fn groups_cache_path_from_root(data_root: &str) -> PathBuf {
    Path::new(data_root).join("eve-groups-cache.json")
}

/// 递归合并 JSON 补丁：对象字段逐项覆盖，非对象/数组整体替换。
fn merge_json_patch(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                if let Some(existing) = base_map.get_mut(&k) {
                    merge_json_patch(existing, v);
                } else {
                    base_map.insert(k, v);
                }
            }
        }
        (slot, new_val) => {
            *slot = new_val;
        }
    }
}

/// 返回完整 MCP 工具列表定义（26 个全功能工具）。
pub fn tools_list() -> Value {
    let tools = vec![
        json!({
            "name": "list_clients",
            "description": "List online EVE Online clients mapped to EXBuddy Account Slots, including PID, character name, star system, and resource load.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_screen_topology",
            "description": "Return connected monitors, physical pixel bounds, and DPI scale percentages.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_recent_combat_events",
            "description": "Return recent normalized combat/game log events (damage, misses, remote reps, cap/neut, ewar, system jumps).",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 500 } }
            }
        }),
        json!({
            "name": "get_combat_dps_series",
            "description": "Return the current sliding-window DPS/HPS/Cap moving average snapshot and per-second curve series.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_recent_chat_messages",
            "description": "Return recent deduplicated public chat messages with SDE term annotations (private chats excluded).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "channel": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                }
            }
        }),
        json!({
            "name": "list_chat_channels",
            "description": "List discovered public EVE chat channels and configured subscriptions.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "list_presets",
            "description": "List all EXBuddy shell Presets (Account Slots, thumbnail rects, utility slot, hotkeys).",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "upsert_linked_preset",
            "description": "Create or update an EXBuddy shell Preset (requires mcp_allow_agent_write_settings = true).",
            "inputSchema": {
                "type": "object",
                "required": ["preset"],
                "properties": { "preset": { "type": "object" } }
            }
        }),
        json!({
            "name": "get_app_config",
            "description": "Return EXBuddy active preset, global EVE accounts (account ID to up to 3 characters), redacted channel list, and runtime settings.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "update_app_settings",
            "description": "Incrementally update EXBuddy runtime settings (IME fix, volume follow, EcoQoS, frame cap, DPS thumbnail mode, global eve_accounts, active_preset_id, channels). Requires mcp_allow_agent_write_settings = true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "active_preset_id": { "type": "string" },
                    "eve_accounts": { "type": "array", "items": { "type": "object" } },
                    "ime_fix_enabled": { "type": "boolean" },
                    "ime_follow_enabled": { "type": "boolean" },
                    "volume_follow_enabled": { "type": "boolean" },
                    "background_volume_percent": { "type": "integer", "minimum": 0, "maximum": 100 },
                    "eco_qos_background": { "type": "boolean" },
                    "frame_cap_enabled": { "type": "boolean" },
                    "frame_cap_fps": { "type": "integer", "minimum": 15, "maximum": 240 },
                    "dps_overlay_enabled": { "type": "boolean" },
                    "dps_hide_when_eve_not_frontmost": { "type": "boolean" },
                    "thumbnail_dps_mode": { "type": "string", "enum": ["off", "numeric", "sparkline"] },
                    "dps_compact_mode": { "type": "boolean" },
                    "dps_show_repairs": { "type": "boolean" },
                    "dps_show_cap": { "type": "boolean" },
                    "dps_avg_window_secs": { "type": "integer", "minimum": 1, "maximum": 300 },
                    "dps_graph_span_secs": { "type": "integer", "minimum": 10, "maximum": 300 },
                    "upsert_channel": { "type": "object" },
                    "remove_channel_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "switch_client",
            "description": "Focus an EVE client by slot ID, slot name, or character name (requires mcp_allow_agent_switch_window = true).",
            "inputSchema": {
                "type": "object",
                "required": ["target"],
                "properties": { "target": { "type": "string" } }
            }
        }),
        json!({
            "name": "push_overlay_item",
            "description": "Push a translation, intel alert, or tactical card to the EXBuddy transparent overlay window.",
            "inputSchema": {
                "type": "object",
                "required": ["original_text"],
                "properties": {
                    "channel": { "type": "string" },
                    "source_agent": { "type": "string" },
                    "speaker": { "type": "string" },
                    "original_text": { "type": "string" },
                    "translated_text": { "type": "string" },
                    "level": { "type": "string", "enum": ["info", "ok", "warn", "error"] },
                    "link_url": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "trigger_thumbnail_alert",
            "description": "Flash an Account Slot's DWM thumbnail border with a custom color.",
            "inputSchema": {
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": { "type": "string" },
                    "color": { "type": "string" },
                    "duration_secs": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "stage_reply_clipboard",
            "description": "Stage a translated reply into EXBuddy's Reply Relay card and optionally copy to clipboard (never injects keystrokes).",
            "inputSchema": {
                "type": "object",
                "required": ["translated_text"],
                "properties": {
                    "request_id": { "type": "string" },
                    "channel": { "type": "string" },
                    "translated_text": { "type": "string" },
                    "back_check_text": { "type": "string" },
                    "auto_copy": { "type": "boolean" },
                    "return_to_game": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "list_eve_settings",
            "description": "Scan local EVE Online Tranquility/Serenity settings .dat files (with ESI-resolved character names), backup snapshots, and running-client lock status.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "inspect_eve_dat",
            "description": "Read-only decode an EVE .dat file via blue-marshal and analyze in-game window layout, graphics flags, overview, and channels.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path to core_char_*.dat or core_user_*.dat" },
                    "character": { "type": "string", "description": "Character name or numeric ID" },
                    "module": { "type": "string", "enum": ["all", "window_layout", "graphics", "overview", "shortcuts", "audio", "channels"] },
                    "include_raw": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "sync_eve_dat",
            "description": "Clone, selectively sync, apply potato graphics, or enable full graphics on EVE .dat files (requires mcp_allow_agent_write_settings = true and NO running EVE clients; creates automatic backup first).",
            "inputSchema": {
                "type": "object",
                "required": ["mode", "targets"],
                "properties": {
                    "mode": { "type": "string", "enum": ["clone", "selective", "potato", "full_graphics"] },
                    "source": { "type": "string" },
                    "targets": { "type": "array", "items": { "type": "string" } },
                    "modules": { "type": "array", "items": { "type": "string" } }
                }
            }
        }),
        json!({
            "name": "patch_eve_dat_layout",
            "description": "Fine-tune individual in-game window coordinates, sizes, open/minimized states, and public chat stacking in core_char_*.dat (requires write guard + no running EVE clients + automatic backup + round-trip decode verify).",
            "inputSchema": {
                "type": "object",
                "required": ["targets", "windows"],
                "properties": {
                    "targets": { "type": "array", "items": { "type": "string" } },
                    "windows": { "type": "array", "items": { "type": "object" } },
                    "stack_public_chats": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "get_eve_studio_document",
            "description": "Read a unified EVE Studio document (windows, notification/damage/general message anchors, target origin, HUD offsets, shortcuts, suppress flags, overview, core_public__.yaml graphics/audio, and prefs.ini client language) plus collision diagnostics and read-only launcher language hint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile_id": { "type": "string", "description": "Saved profile ID from eve-profiles/*.json" },
                    "character": { "type": "string", "description": "Character name, numeric ID, or .dat path" },
                    "account": { "type": "string", "description": "Account numeric ID or core_user_*.dat path" },
                    "public_yaml_path": { "type": "string" },
                    "prefs_ini_path": { "type": "string" },
                    "include_default_overview_presets": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "apply_eve_studio_document",
            "description": "Merge-patch or apply a full EVE Studio document to selected char/user .dat files, core_public__.yaml, and/or prefs.ini (requires mcp_allow_agent_write_settings = true and NO running EVE clients; creates unified backup snapshot + blue-marshal round-trip verify).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "doc": { "type": "object", "description": "Full EveStudioDocument or recursive partial patch over base" },
                    "profile_id": { "type": "string" },
                    "base_character": { "type": "string" },
                    "base_account": { "type": "string" },
                    "prefs_ini_path": { "type": "string" },
                    "char_targets": { "type": "array", "items": { "type": "string" }, "description": "Character names/IDs/paths, or ['all']" },
                    "user_targets": { "type": "array", "items": { "type": "string" }, "description": "Account IDs/paths, or ['all']" },
                    "modules": {
                        "type": "object",
                        "properties": {
                            "apply_public_yaml": { "type": "boolean" },
                            "apply_prefs_ini": { "type": "boolean" },
                            "apply_window_layout": { "type": "boolean" },
                            "apply_stack_public_chats": { "type": "boolean" },
                            "apply_overview": { "type": "boolean" },
                            "apply_combat_fx": { "type": "boolean" },
                            "apply_suppress": { "type": "boolean" },
                            "apply_shortcuts": { "type": "boolean" },
                            "apply_hud_camera_qol": { "type": "boolean" },
                            "clone_neocom_from_source": { "type": "boolean" },
                            "clone_info_panels_from_source": { "type": "boolean" },
                            "clone_shortcuts_from_source": { "type": "boolean" },
                            "clone_damage_msg_from_source": { "type": "boolean" }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "restore_eve_backup",
            "description": "Restore a previous unified backup snapshot (.dat, .yaml, and .ini files) back into an EVE profile directory (requires write guard + no running EVE clients).",
            "inputSchema": {
                "type": "object",
                "required": ["snapshot_name"],
                "properties": {
                    "snapshot_name": { "type": "string", "description": "Exact snapshot directory name from list_eve_settings" },
                    "target_profile_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "list_eve_profiles",
            "description": "List independent saved EVE Studio profiles stored in eve-profiles/*.json.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "save_eve_profile",
            "description": "Save an independent EVE Studio profile to eve-profiles/<id>.json (requires write guard).",
            "inputSchema": {
                "type": "object",
                "required": ["id", "name"],
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "doc": { "type": "object", "description": "Full document or partial patch over source_character/source_account" },
                    "source_character": { "type": "string" },
                    "source_account": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "delete_eve_profile",
            "description": "Delete an independent EVE Studio profile from eve-profiles/*.json (requires write guard).",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            }
        }),
        json!({
            "name": "list_overview_assets",
            "description": "Read overview tabs, multi-overview window split map (tabsByWindowInstanceID), custom presets (DefaultPreset_* hidden unless requested), columns, globals, missing-entity audits (>=50% coverage), optional overview window rects from character, and local Documents/EVE/Overview YAML packs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "account": { "type": "string", "description": "Account ID or core_user_*.dat path" },
                    "character": { "type": "string", "description": "Optional character name/ID/path to include overview + overview_1..N rects" },
                    "include_defaults": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "update_eve_overview",
            "description": "Patch overview presets, tabs, multi-overview split windows (tabsByWindowInstanceID + overview_1..N), fleet warfare 10-window template, columns, and globals, and write ONLY overview settings to selected user/char .dat files (requires write guard + no running EVE clients + automatic backup).",
            "inputSchema": {
                "type": "object",
                "required": ["user_targets"],
                "properties": {
                    "source_account": { "type": "string" },
                    "source_character": { "type": "string" },
                    "user_targets": { "type": "array", "items": { "type": "string" }, "description": "Account IDs/paths, or ['all']" },
                    "char_targets": { "type": "array", "items": { "type": "string" }, "description": "Optional char names/IDs/paths (or ['all']) to write overview + overview_1..N rects/open states" },
                    "apply_fleet_template": { "type": "boolean" },
                    "split_all_tabs": { "type": "boolean" },
                    "merge_all_tabs": { "type": "boolean" },
                    "tile_cols": { "type": "integer", "minimum": 0, "maximum": 5 },
                    "ov_tabs": { "type": "array", "items": { "type": "object" } },
                    "ov_tabs_by_window": { "type": "array", "items": { "type": "array", "items": { "type": "integer" } } },
                    "preset_patches": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["name"],
                            "properties": {
                                "name": { "type": "string" },
                                "add_groups": { "type": "array", "items": { "type": "integer" } },
                                "remove_groups": { "type": "array", "items": { "type": "integer" } },
                                "fill_missing_categories": { "type": "array", "items": { "type": "integer" } },
                                "filtered_states": { "type": "array", "items": { "type": "integer" } },
                                "always_shown_states": { "type": "array", "items": { "type": "integer" } }
                            }
                        }
                    },
                    "ov_columns": { "type": "array", "items": { "type": "string" } },
                    "globals": { "type": "object" },
                    "sync_esi_groups": { "type": "boolean" }
                }
            }
        }),
    ];
    json!({ "tools": tools })
}

/// Axum `POST /mcp` 处理入口。
pub async fn handle_mcp_post(
    State(state): State<Arc<BridgeState>>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> impl IntoResponse {
    if !auth_ok(&headers, &state.token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(rpc_err(Value::Null, -32001, "Unauthorized: invalid Bearer token")),
        );
    }

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));

    let resp = match method {
        "initialize" => rpc_ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": { "name": "exbuddy-mcp", "version": env!("CARGO_PKG_VERSION") }
            }),
        ),
        "notifications/initialized" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, tools_list()),
        "tools/call" => handle_tool_call(&state, id, &params).await,
        "resources/list" => rpc_ok(
            id,
            json!({
                "resources": [
                    { "uri": "exbuddy://clients", "name": "Online EVE Clients", "mimeType": "application/json" },
                    { "uri": "exbuddy://presets", "name": "Shell Presets", "mimeType": "application/json" },
                    { "uri": "exbuddy://accounts", "name": "Global EVE Accounts", "mimeType": "application/json" },
                    { "uri": "exbuddy://eve-profiles", "name": "Independent EVE Studio Profiles", "mimeType": "application/json" },
                    { "uri": "exbuddy://overview-files", "name": "Local EVE Overview YAML Packs", "mimeType": "application/json" },
                    { "uri": "exbuddy://unified-dir", "name": "Unified Logs Directory", "mimeType": "text/plain" }
                ]
            }),
        ),
        "resources/read" => handle_resource_read(&state, id, &params),
        _ => rpc_err(id, -32601, format!("Method not found: {method}")),
    };
    (StatusCode::OK, Json(resp))
}

fn handle_resource_read(state: &Arc<BridgeState>, id: Value, params: &Value) -> Value {
    let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
    let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
    let (mime, text) = match uri {
        "exbuddy://clients" => (
            "application/json",
            serde_json::to_string_pretty(&snap.assignments).unwrap_or_default(),
        ),
        "exbuddy://presets" => (
            "application/json",
            serde_json::to_string_pretty(&snap.presets).unwrap_or_default(),
        ),
        "exbuddy://accounts" => (
            "application/json",
            serde_json::to_string_pretty(&snap.eve_accounts).unwrap_or_default(),
        ),
        "exbuddy://eve-profiles" => (
            "application/json",
            serde_json::to_string_pretty(&list_eve_profiles(&profiles_dir_from_root(
                &snap.data_root,
            )))
            .unwrap_or_default(),
        ),
        "exbuddy://overview-files" => (
            "application/json",
            serde_json::to_string_pretty(&list_overview_files(Path::new(&snap.overview_dir)))
                .unwrap_or_default(),
        ),
        "exbuddy://unified-dir" => ("text/plain", snap.unified_dir.clone()),
        _ => return rpc_err(id, -32002, format!("Resource not found: {uri}")),
    };
    rpc_ok(
        id,
        json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }),
    )
}

async fn handle_tool_call(state: &Arc<BridgeState>, id: Value, params: &Value) -> Value {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    let result = match name {
        "list_clients" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            tool_text(
                json!({ "clients": snap.assignments, "perf": snap.perf }),
                false,
            )
        }
        "get_screen_topology" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            tool_text(json!({ "monitors": snap.monitors }), false)
        }
        "get_recent_combat_events" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            let start = snap.recent_combat.len().saturating_sub(limit.min(500));
            tool_text(json!({ "events": &snap.recent_combat[start..] }), false)
        }
        "get_combat_dps_series" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            let payload = snap
                .dps_snapshot
                .clone()
                .unwrap_or_else(|| json!({ "is_active": false, "series": [] }));
            tool_text(payload, false)
        }
        "get_recent_chat_messages" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let channel = args.get("channel").and_then(|v| v.as_str());
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            let filtered: Vec<&Value> = snap
                .recent_chat
                .iter()
                .filter(|m| {
                    channel.is_none_or(|ch| {
                        m.get("channel_name")
                            .and_then(|v| v.as_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case(ch))
                            || m.get("channel_id")
                                .and_then(|v| v.as_str())
                                .is_some_and(|n| n.eq_ignore_ascii_case(ch))
                    })
                })
                .collect();
            let start = filtered.len().saturating_sub(limit.min(500));
            tool_text(json!({ "messages": &filtered[start..] }), false)
        }
        "list_chat_channels" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            tool_text(json!({ "channels": snap.channels }), false)
        }
        "get_app_config" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            let redacted_channels: Vec<Value> = snap
                .general_channels
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "name": c.name,
                        "eve_channel_id": c.eve_channel_id,
                        "note": c.note,
                        "share_across_slots": c.share_across_slots,
                        "subscribe_logs": c.subscribe_logs,
                        "has_password": c
                            .password
                            .as_deref()
                            .is_some_and(|p| !p.trim().is_empty())
                            || c.has_saved_password
                    })
                })
                .collect();
            tool_text(
                json!({
                    "active_preset_id": snap.active_preset_id,
                    "presets": snap.presets,
                    "eve_accounts": snap.eve_accounts,
                    "channels": redacted_channels,
                    "runtime_settings": snap.runtime_settings
                }),
                false,
            )
        }
        "update_app_settings" => {
            let allowed = state
                .snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .allow_write_settings;
            if !allowed {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            match serde_json::from_value::<AppSettingsPatch>(args) {
                Ok(patch) => {
                    let _ = state.cmd_tx.send(BridgeCommand::PatchAppSettings(patch));
                    tool_text(json!({ "status": "accepted" }), false)
                }
                Err(e) => tool_text(json!(format!("Invalid settings patch: {e}")), true),
            }
        }
        "list_eve_settings" => {
            let (root, backups_dir, cache, running) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.eve_settings_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                    snap.char_name_cache.clone(),
                    snap.eve_running,
                )
            };
            let mut catalog = scan_eve_settings(Path::new(&root));
            for srv in &mut catalog {
                for prof in &mut srv.profiles {
                    for entry in &mut prof.char_dats {
                        if let Some(name) = cache.get(&entry.id_str) {
                            entry.display_name = Some(name.clone());
                        }
                    }
                }
            }
            let backups = list_snapshots(Path::new(&backups_dir));
            tool_text(
                json!({
                    "eve_settings_root": root,
                    "eve_running": running,
                    "servers": catalog,
                    "backups": backups
                }),
                false,
            )
        }
        "inspect_eve_dat" => {
            let (root, cache, screen_w, screen_h) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                let primary = snap
                    .monitors
                    .iter()
                    .find(|m| m.is_primary)
                    .or_else(|| snap.monitors.first());
                let (w, h) = primary
                    .map(|m| (m.work_w.max(1), m.work_h.max(1)))
                    .unwrap_or((2560, 1540));
                (
                    snap.eve_settings_root.clone(),
                    snap.char_name_cache.clone(),
                    w,
                    h,
                )
            };
            let target_path = if let Some(p) = args.get("path").and_then(Value::as_str) {
                Some(PathBuf::from(p))
            } else if let Some(ch) = args.get("character").and_then(Value::as_str) {
                resolve_dat_target(&root, &cache, ch)
            } else {
                None
            };
            let Some(dat_path) = target_path else {
                return rpc_ok(
                    id,
                    tool_text(json!("Provide either 'path' or matching 'character' name/ID"), true),
                );
            };
            let module = args.get("module").and_then(Value::as_str);
            let include_raw = args.get("include_raw").and_then(Value::as_bool).unwrap_or(false);
            match inspect_eve_dat(&dat_path, module, screen_w, screen_h, include_raw) {
                Ok(report) => tool_text(serde_json::to_value(report).unwrap_or_default(), false),
                Err(err) => tool_text(json!(err), true),
            }
        }
        "sync_eve_dat" => {
            let (allow_write, running, root, backups_dir, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_running,
                    snap.eve_settings_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let mode = args.get("mode").and_then(Value::as_str).unwrap_or("");
            let targets = resolve_target_list(args.get("targets"), &root, &cache, DatTargetFilter::Any);
            if targets.is_empty() {
                return rpc_ok(id, tool_text(json!("No valid target .dat files resolved"), true));
            }
            let backup_root = Path::new(&backups_dir);
            let res = match mode {
                "potato" => apply_potato_graphics(&targets, backup_root, running),
                "full_graphics" => enable_full_graphics(&targets, backup_root, running),
                "clone" | "selective" => {
                    let Some(src_str) = args.get("source").and_then(Value::as_str) else {
                        return rpc_ok(id, tool_text(json!("Missing 'source' for clone/selective mode"), true));
                    };
                    let src_path = if Path::new(src_str).exists() {
                        Some(PathBuf::from(src_str))
                    } else {
                        resolve_dat_target(&root, &cache, src_str)
                    };
                    let Some(src) = src_path else {
                        return rpc_ok(id, tool_text(json!(format!("Source .dat not found: {src_str}")), true));
                    };
                    if mode == "clone" {
                        clone_dat_files(&src, &targets, backup_root, running)
                    } else {
                        let mods = parse_sync_modules(args.get("modules"));
                        selective_sync_dat(&src, &targets, &mods, backup_root, running)
                    }
                }
                _ => return rpc_ok(id, tool_text(json!(format!("Unsupported mode: {mode}")), true)),
            };
            match res {
                Ok(rep) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(
                        json!({
                            "backup_name": rep.backup_name,
                            "updated_count": rep.updated_count,
                            "skipped": rep.skipped
                        }),
                        false,
                    )
                }
                Err(err) => tool_text(json!(err), true),
            }
        }
        "patch_eve_dat_layout" => {
            let (allow_write, running, root, backups_dir, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_running,
                    snap.eve_settings_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let targets = resolve_target_list(args.get("targets"), &root, &cache, DatTargetFilter::CharOnly);
            let patches: Vec<WindowPatchSpec> = match args.get("windows") {
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(list) => list,
                    Err(e) => {
                        return rpc_ok(id, tool_text(json!(format!("Invalid windows spec: {e}")), true));
                    }
                },
                None => Vec::new(),
            };
            let stack_public_chats = args
                .get("stack_public_chats")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match patch_eve_char_layout(
                &targets,
                &patches,
                stack_public_chats,
                Path::new(&backups_dir),
                running,
            ) {
                Ok(rep) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(
                        json!({
                            "backup_name": rep.backup_name,
                            "updated_count": rep.updated_count,
                            "skipped": rep.skipped
                        }),
                        false,
                    )
                }
                Err(err) => tool_text(json!(err), true),
            }
        }
        "get_eve_studio_document" => {
            let (root, data_root, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.eve_settings_root.clone(),
                    snap.data_root.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            let include_defaults = args
                .get("include_default_overview_presets")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let loaded = if let Some(pid) = args.get("profile_id").and_then(Value::as_str) {
                match load_eve_profile(&profiles_dir_from_root(&data_root), pid) {
                    Ok(Some((pname, doc))) => Ok((Some(pname), doc)),
                    Ok(None) => Err(format!("EVE profile not found: {pid}")),
                    Err(e) => Err(e),
                }
            } else {
                let (default_char, default_user, default_yaml) = default_studio_paths(&root);
                let char_path = args
                    .get("character")
                    .and_then(Value::as_str)
                    .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::CharOnly))
                    .or(default_char);
                let user_path = args
                    .get("account")
                    .and_then(Value::as_str)
                    .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::UserOnly))
                    .or(default_user);
                let yaml_path = args
                    .get("public_yaml_path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .or(default_yaml);
                load_studio_document(
                    char_path.as_deref(),
                    user_path.as_deref(),
                    yaml_path.as_deref(),
                )
                .map(|doc| (None, doc))
            };

            match loaded {
                Ok((profile_name, mut doc)) => {
                    if let Some(pp_str) = args.get("prefs_ini_path").and_then(Value::as_str) {
                        let pp = PathBuf::from(pp_str);
                        if pp.is_file() {
                            if let Ok(prefs) = load_prefs_ini(&pp) {
                                doc.prefs = prefs;
                            }
                            doc.prefs_ini_path = Some(pp);
                        }
                    }
                    let collisions =
                        detect_studio_collisions(&doc, SimSceneMode::Space, &[], true);
                    let mut hidden_default_preset_count = 0usize;
                    if !include_defaults {
                        let before = doc.user.ov_presets.len();
                        doc.user
                            .ov_presets
                            .retain(|p| !p.name.starts_with("DefaultPreset_"));
                        hidden_default_preset_count = before - doc.user.ov_presets.len();
                    }
                    tool_text(
                        json!({
                            "profile_name": profile_name,
                            "launcher_language": detect_eve_launcher_language(),
                            "hidden_default_preset_count": hidden_default_preset_count,
                            "collisions": collisions,
                            "doc": doc
                        }),
                        false,
                    )
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "apply_eve_studio_document" => {
            let (allow_write, running, root, data_root, backups_dir, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_running,
                    snap.eve_settings_root.clone(),
                    snap.data_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            if running {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: EVE client is running; close all clients before writing .dat/.yaml settings"),
                        true,
                    ),
                );
            }

            let char_targets =
                resolve_target_list(args.get("char_targets"), &root, &cache, DatTargetFilter::CharOnly);
            let user_targets =
                resolve_target_list(args.get("user_targets"), &root, &cache, DatTargetFilter::UserOnly);

            let mut base_doc = if let Some(pid) = args.get("profile_id").and_then(Value::as_str) {
                match load_eve_profile(&profiles_dir_from_root(&data_root), pid) {
                    Ok(Some((_, d))) => d,
                    Ok(None) => {
                        return rpc_ok(
                            id,
                            tool_text(json!(format!("EVE profile not found: {pid}")), true),
                        );
                    }
                    Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
                }
            } else {
                let (default_char, default_user, default_yaml) = default_studio_paths(&root);
                let char_path = args
                    .get("base_character")
                    .and_then(Value::as_str)
                    .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::CharOnly))
                    .or_else(|| char_targets.first().cloned())
                    .or(default_char);
                let user_path = args
                    .get("base_account")
                    .and_then(Value::as_str)
                    .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::UserOnly))
                    .or_else(|| user_targets.first().cloned())
                    .or(default_user);
                match load_studio_document(
                    char_path.as_deref(),
                    user_path.as_deref(),
                    default_yaml.as_deref(),
                ) {
                    Ok(d) => d,
                    Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
                }
            };

            if let Some(pp_str) = args.get("prefs_ini_path").and_then(Value::as_str) {
                let pp = PathBuf::from(pp_str);
                if pp.is_file() {
                    base_doc.prefs_ini_path = Some(pp);
                }
            } else if base_doc.prefs_ini_path.is_none() {
                let (_, _, default_yaml) = default_studio_paths(&root);
                base_doc.prefs_ini_path = default_yaml
                    .as_deref()
                    .and_then(Path::parent)
                    .map(|d| d.join("prefs.ini"))
                    .filter(|p| p.is_file());
            }

            let doc: EveStudioDocument = if let Some(patch_val) = args.get("doc") {
                let mut merged = serde_json::to_value(&base_doc).unwrap_or_else(|_| json!({}));
                merge_json_patch(&mut merged, patch_val.clone());
                match serde_json::from_value(merged) {
                    Ok(d) => d,
                    Err(e) => {
                        return rpc_ok(
                            id,
                            tool_text(json!(format!("Invalid EveStudioDocument patch: {e}")), true),
                        );
                    }
                }
            } else {
                base_doc
            };

            let opts = parse_studio_apply_options(args.get("modules"), char_targets, user_targets);
            match apply_studio_document(&doc, &opts, Path::new(&backups_dir), running) {
                Ok(rep) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(
                        json!({
                            "backup_name": rep.backup_name,
                            "char_updated": rep.char_updated,
                            "user_updated": rep.user_updated,
                            "public_updated": rep.public_updated,
                            "prefs_updated": rep.prefs_updated,
                            "skipped": rep.skipped
                        }),
                        false,
                    )
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "restore_eve_backup" => {
            let (allow_write, running, root, backups_dir) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_running,
                    snap.eve_settings_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let Some(snap_name) = args.get("snapshot_name").and_then(Value::as_str) else {
                return rpc_ok(id, tool_text(json!("Missing 'snapshot_name'"), true));
            };
            let snapshots = list_snapshots(Path::new(&backups_dir));
            let Some(found) = snapshots.into_iter().find(|s| s.name == snap_name) else {
                return rpc_ok(
                    id,
                    tool_text(json!(format!("Backup snapshot not found: {snap_name}")), true),
                );
            };
            let target_dir = if let Some(p) = args.get("target_profile_dir").and_then(Value::as_str) {
                PathBuf::from(p)
            } else {
                let catalog = scan_eve_settings(Path::new(&root));
                match catalog
                    .first()
                    .and_then(|s| s.profiles.first())
                    .map(|p| p.path.clone())
                {
                    Some(d) => d,
                    None => {
                        return rpc_ok(
                            id,
                            tool_text(json!("No EVE profile directory found"), true),
                        );
                    }
                }
            };
            match restore_snapshot(&found.path, &target_dir, running) {
                Ok(restored) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(
                        json!({
                            "snapshot_name": found.name,
                            "target_profile_dir": target_dir.display().to_string(),
                            "restored_files": restored
                        }),
                        false,
                    )
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "list_eve_profiles" => {
            let data_root = state
                .snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .data_root
                .clone();
            let dir = profiles_dir_from_root(&data_root);
            let profiles = list_eve_profiles(&dir);
            tool_text(
                json!({
                    "profiles_dir": dir.display().to_string(),
                    "profiles": profiles
                }),
                false,
            )
        }
        "save_eve_profile" => {
            let (allow_write, root, data_root, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_settings_root.clone(),
                    snap.data_root.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let Some(pid) = args.get("id").and_then(Value::as_str) else {
                return rpc_ok(id, tool_text(json!("Missing 'id'"), true));
            };
            let Some(pname) = args.get("name").and_then(Value::as_str) else {
                return rpc_ok(id, tool_text(json!("Missing 'name'"), true));
            };
            let (default_char, default_user, default_yaml) = default_studio_paths(&root);
            let char_path = args
                .get("source_character")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::CharOnly))
                .or(default_char);
            let user_path = args
                .get("source_account")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::UserOnly))
                .or(default_user);

            let base_doc = load_studio_document(
                char_path.as_deref(),
                user_path.as_deref(),
                default_yaml.as_deref(),
            )
            .unwrap_or_default();
            let doc: EveStudioDocument = if let Some(patch_val) = args.get("doc") {
                let mut merged = serde_json::to_value(&base_doc).unwrap_or_else(|_| json!({}));
                merge_json_patch(&mut merged, patch_val.clone());
                match serde_json::from_value(merged) {
                    Ok(d) => d,
                    Err(e) => {
                        return rpc_ok(
                            id,
                            tool_text(json!(format!("Invalid profile document: {e}")), true),
                        );
                    }
                }
            } else {
                base_doc
            };
            match save_eve_profile(&profiles_dir_from_root(&data_root), pid, pname, &doc) {
                Ok(()) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(json!({ "status": "saved", "id": pid, "name": pname }), false)
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "delete_eve_profile" => {
            let (allow_write, data_root) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (snap.allow_write_settings, snap.data_root.clone())
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let Some(pid) = args.get("id").and_then(Value::as_str) else {
                return rpc_ok(id, tool_text(json!("Missing 'id'"), true));
            };
            match delete_eve_profile(&profiles_dir_from_root(&data_root), pid) {
                Ok(()) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(json!({ "status": "deleted", "id": pid }), false)
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "list_overview_assets" => {
            let (root, data_root, overview_dir, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.eve_settings_root.clone(),
                    snap.data_root.clone(),
                    snap.overview_dir.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            let include_defaults = args
                .get("include_defaults")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let user_path = args
                .get("account")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::UserOnly))
                .or_else(|| default_studio_paths(&root).1);
            let char_path = args
                .get("character")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::CharOnly));
            let doc = match (char_path.as_deref(), user_path.as_deref()) {
                (Some(cp), Some(up)) => match load_studio_document(Some(cp), Some(up), None) {
                    Ok(d) => d,
                    Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
                },
                (None, Some(up)) => match load_studio_document(None, Some(up), None) {
                    Ok(d) => d,
                    Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
                },
                (Some(cp), None) => match load_studio_document(Some(cp), None, None) {
                    Ok(d) => d,
                    Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
                },
                (None, None) => EveStudioDocument::default(),
            };
            let groups_cache =
                EveGroupsCache::load_or_builtin(&groups_cache_path_from_root(&data_root));
            let mut missing_audits: Vec<Value> = Vec::new();
            let mut presets: Vec<Value> = Vec::new();
            let mut hidden_default_preset_count = 0usize;

            for pm in &doc.user.ov_presets {
                let is_default = pm.name.starts_with("DefaultPreset_");
                if is_default && !include_defaults {
                    hidden_default_preset_count += 1;
                    continue;
                }
                if !is_default {
                    let present: HashSet<i64> = pm.groups.iter().copied().collect();
                    for &(cat_id, cat_name) in CORE_CATEGORIES {
                        let Some(cat) = groups_cache.categories.get(&cat_id) else {
                            continue;
                        };
                        let total = cat.group_ids.len();
                        let checked = cat.group_ids.iter().filter(|id| present.contains(id)).count();
                        if total >= 4 && checked * 2 >= total {
                            let missing =
                                audit_preset_missing_in_category(&pm.groups, &groups_cache, cat_id);
                            if !missing.is_empty() {
                                missing_audits.push(json!({
                                    "preset": pm.name,
                                    "category_id": cat_id,
                                    "category_name": cat_name,
                                    "checked": checked,
                                    "total": total,
                                    "missing_group_ids": missing,
                                    "missing_labels": missing
                                        .iter()
                                        .take(15)
                                        .map(|&gid| groups_cache.group_label(gid))
                                        .collect::<Vec<_>>()
                                }));
                            }
                        }
                    }
                }
                presets.push(serde_json::to_value(pm).unwrap_or_default());
            }

            let overview_windows: Vec<Value> = doc
                .windows
                .iter()
                .filter(|w| {
                    w.window_id == "overview"
                        || exbuddy_settings::parse_extra_overview_index(&w.window_id).is_some()
                })
                .map(|w| {
                    json!({
                        "window_id": w.window_id,
                        "label_zh": w.label_zh,
                        "eve_x": w.eve_x,
                        "eve_y": w.eve_y,
                        "eve_w": w.eve_w,
                        "eve_h": w.eve_h,
                        "open": w.open
                    })
                })
                .collect();
            let local_yaml_files = list_overview_files(Path::new(&overview_dir));
            tool_text(
                json!({
                    "account_path": user_path.map(|p| p.display().to_string()),
                    "ov_tabs": doc.user.ov_tabs,
                    "ov_tabs_by_window": doc.user.ov_tabs_by_window,
                    "overview_windows": overview_windows,
                    "presets": presets,
                    "hidden_default_preset_count": hidden_default_preset_count,
                    "ov_columns": doc.user.ov_columns,
                    "globals": {
                        "ov_target_crosshair": doc.user.ov_target_crosshair,
                        "ov_hide_corp_ticker": doc.user.ov_hide_corp_ticker,
                        "ov_use_small_text": doc.user.ov_use_small_text,
                        "ov_broadcasts_to_top": doc.user.ov_broadcasts_to_top,
                        "ov_view_tactical": doc.user.ov_view_tactical,
                        "ov_show_in_target_range": doc.user.ov_show_in_target_range,
                        "ov_show_biggest_damage": doc.user.ov_show_biggest_damage
                    },
                    "missing_audits": missing_audits,
                    "local_yaml_files": local_yaml_files,
                    "overview_dir": overview_dir,
                    "groups_cache": {
                        "count": groups_cache.groups.len(),
                        "updated_at": groups_cache.updated_at
                    }
                }),
                false,
            )
        }
        "update_eve_overview" => {
            let (allow_write, running, root, data_root, backups_dir, cache) = {
                let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
                (
                    snap.allow_write_settings,
                    snap.eve_running,
                    snap.eve_settings_root.clone(),
                    snap.data_root.clone(),
                    snap.backups_eve_settings_dir.clone(),
                    snap.char_name_cache.clone(),
                )
            };
            if !allow_write {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            if running {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: EVE client is running; close all clients before writing overview settings"),
                        true,
                    ),
                );
            }
            let user_targets =
                resolve_target_list(args.get("user_targets"), &root, &cache, DatTargetFilter::UserOnly);
            let char_targets =
                resolve_target_list(args.get("char_targets"), &root, &cache, DatTargetFilter::CharOnly);
            if user_targets.is_empty() {
                return rpc_ok(id, tool_text(json!("No valid user_targets resolved"), true));
            }
            let src_user = args
                .get("source_account")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::UserOnly))
                .or_else(|| user_targets.first().cloned());
            let src_char = args
                .get("source_character")
                .and_then(Value::as_str)
                .and_then(|q| resolve_path_or_query(&root, &cache, q, DatTargetFilter::CharOnly))
                .or_else(|| char_targets.first().cloned());
            let Some(src_path) = src_user else {
                return rpc_ok(id, tool_text(json!("No source user .dat found"), true));
            };
            let mut doc = match load_studio_document(src_char.as_deref(), Some(&src_path), None) {
                Ok(d) => d,
                Err(e) => return rpc_ok(id, tool_text(json!(e), true)),
            };

            let cache_path = groups_cache_path_from_root(&data_root);
            let want_esi = args
                .get("sync_esi_groups")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (groups_cache, esi_synced) = if want_esi {
                let mut unknown_ids: Vec<i64> = Vec::new();
                let pre_cache = EveGroupsCache::load_or_builtin(&cache_path);
                let mut set = HashSet::new();
                for pm in &doc.user.ov_presets {
                    for &gid in &pm.groups {
                        if !pre_cache.groups.contains_key(&gid) {
                            set.insert(gid);
                        }
                    }
                }
                unknown_ids.extend(set);
                unknown_ids.sort_unstable();
                let cp = cache_path.clone();
                match tokio::task::spawn_blocking(move || sync_groups_from_esi(&cp, &unknown_ids))
                    .await
                {
                    Ok(Ok((c, fetched))) => (c, fetched),
                    Ok(Err(e)) => {
                        return rpc_ok(id, tool_text(json!(format!("ESI sync failed: {e}")), true));
                    }
                    Err(e) => {
                        return rpc_ok(
                            id,
                            tool_text(json!(format!("ESI sync task join failed: {e}")), true),
                        );
                    }
                }
            } else {
                (EveGroupsCache::load_or_builtin(&cache_path), 0)
            };

            if let Some(patches) = args.get("preset_patches").and_then(Value::as_array) {
                for patch in patches {
                    let Some(pname) = patch.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(pm) = doc.user.ov_presets.iter_mut().find(|p| p.name == pname) else {
                        continue;
                    };
                    if let Some(add) = patch.get("add_groups").and_then(Value::as_array) {
                        for gid in add.iter().filter_map(Value::as_i64) {
                            if !pm.groups.contains(&gid) {
                                pm.groups.push(gid);
                            }
                        }
                    }
                    if let Some(rem) = patch.get("remove_groups").and_then(Value::as_array) {
                        let rem_set: HashSet<i64> = rem.iter().filter_map(Value::as_i64).collect();
                        pm.groups.retain(|g| !rem_set.contains(g));
                    }
                    if let Some(cats) = patch
                        .get("fill_missing_categories")
                        .and_then(Value::as_array)
                    {
                        for cid in cats.iter().filter_map(Value::as_i64) {
                            for gid in audit_preset_missing_in_category(&pm.groups, &groups_cache, cid) {
                                if !pm.groups.contains(&gid) {
                                    pm.groups.push(gid);
                                }
                            }
                        }
                    }
                    pm.groups.sort_unstable();
                    if let Some(fs_arr) = patch.get("filtered_states").and_then(Value::as_array) {
                        pm.filtered_states = fs_arr.iter().filter_map(Value::as_i64).collect();
                    }
                    if let Some(as_arr) =
                        patch.get("always_shown_states").and_then(Value::as_array)
                    {
                        pm.always_shown_states = as_arr.iter().filter_map(Value::as_i64).collect();
                    }
                }
            }

            if let Some(cols) = args.get("ov_columns").and_then(Value::as_array) {
                doc.user.ov_columns = cols
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            if let Some(g) = args.get("globals").and_then(Value::as_object) {
                if let Some(v) = g.get("ov_target_crosshair").and_then(Value::as_bool) {
                    doc.user.ov_target_crosshair = v;
                }
                if let Some(v) = g.get("ov_hide_corp_ticker").and_then(Value::as_bool) {
                    doc.user.ov_hide_corp_ticker = v;
                }
                if let Some(v) = g.get("ov_use_small_text").and_then(Value::as_bool) {
                    doc.user.ov_use_small_text = v;
                }
                if let Some(v) = g.get("ov_broadcasts_to_top").and_then(Value::as_bool) {
                    doc.user.ov_broadcasts_to_top = v;
                }
                if let Some(v) = g.get("ov_view_tactical").and_then(Value::as_bool) {
                    doc.user.ov_view_tactical = v;
                }
                if let Some(v) = g.get("ov_show_in_target_range").and_then(Value::as_bool) {
                    doc.user.ov_show_in_target_range = v;
                }
                if let Some(v) = g.get("ov_show_biggest_damage").and_then(Value::as_bool) {
                    doc.user.ov_show_biggest_damage = v;
                }
            }

            if let Some(tabs_val) = args.get("ov_tabs")
                && let Ok(tabs) =
                    serde_json::from_value::<Vec<exbuddy_settings::OverviewTabModel>>(tabs_val.clone())
            {
                doc.user.ov_tabs = tabs;
            }
            if let Some(buckets_val) = args.get("ov_tabs_by_window")
                && let Ok(buckets) = serde_json::from_value::<Vec<Vec<i64>>>(buckets_val.clone())
            {
                doc.user.ov_tabs_by_window = buckets;
            }
            if args
                .get("apply_fleet_template")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                doc.apply_fleet_warfare_multi_overview_template();
            }
            if args
                .get("split_all_tabs")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                doc.split_all_tabs_to_individual_windows();
            }
            if args
                .get("merge_all_tabs")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                doc.merge_all_overview_windows_to_main();
            }
            if !doc.user.ov_tabs.is_empty() {
                doc.sync_overview_windows();
            }
            if let Some(cols) = args.get("tile_cols").and_then(Value::as_u64) {
                doc.tile_overview_windows_on_canvas(cols as usize);
            }

            let opts = StudioApplyOptions {
                char_targets,
                user_targets,
                apply_overview: true,
                ..StudioApplyOptions::default()
            };
            match apply_studio_document(&doc, &opts, Path::new(&backups_dir), running) {
                Ok(rep) => {
                    let _ = state.cmd_tx.send(BridgeCommand::NotifyRefreshSettings);
                    tool_text(
                        json!({
                            "backup_name": rep.backup_name,
                            "char_updated": rep.char_updated,
                            "user_updated": rep.user_updated,
                            "overview_window_count": doc.user.ov_tabs_by_window.len().max(1),
                            "skipped": rep.skipped,
                            "esi_synced": esi_synced
                        }),
                        false,
                    )
                }
                Err(e) => tool_text(json!(e), true),
            }
        }
        "list_presets" => {
            let snap = state.snapshot.read().unwrap_or_else(|e| e.into_inner());
            tool_text(
                json!({
                    "active_preset_id": snap.active_preset_id,
                    "presets": snap.presets
                }),
                false,
            )
        }
        "upsert_linked_preset" => {
            let allowed = state
                .snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .allow_write_settings;
            if !allowed {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_write_settings is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let Some(preset_val) = args.get("preset") else {
                return rpc_ok(id, tool_text(json!("Missing 'preset' object"), true));
            };
            match serde_json::from_value::<Preset>(preset_val.clone()) {
                Ok(preset) => {
                    let pid = preset.id.clone();
                    let _ = state.cmd_tx.send(BridgeCommand::UpsertPreset { preset });
                    tool_text(json!({ "status": "accepted", "preset_id": pid }), false)
                }
                Err(e) => tool_text(json!(format!("Invalid preset schema: {e}")), true),
            }
        }
        "switch_client" => {
            let allowed = state
                .snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .allow_switch_window;
            if !allowed {
                return rpc_ok(
                    id,
                    tool_text(
                        json!("Denied: mcp_allow_agent_switch_window is disabled in EXBuddy settings"),
                        true,
                    ),
                );
            }
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let _ = state
                .cmd_tx
                .send(BridgeCommand::SwitchClient { target: target.clone() });
            tool_text(json!({ "status": "queued", "target": target }), false)
        }
        "push_overlay_item" => {
            let item = OverlayFeedItem {
                id: Uuid::new_v4().to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                channel: args
                    .get("channel")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Agent")
                    .to_owned(),
                source_agent: args
                    .get("source_agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("MCP")
                    .to_owned(),
                speaker: args
                    .get("speaker")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Agent")
                    .to_owned(),
                original_text: args
                    .get("original_text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                translated_text: args
                    .get("translated_text")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                level: args
                    .get("level")
                    .and_then(|v| v.as_str())
                    .unwrap_or("info")
                    .to_owned(),
                link_url: args
                    .get("link_url")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            };
            let _ = state
                .cmd_tx
                .send(BridgeCommand::PushOverlayItem(item.clone()));
            tool_text(json!({ "status": "pushed", "id": item.id }), false)
        }
        "trigger_thumbnail_alert" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let color = args
                .get("color")
                .and_then(|v| v.as_str())
                .unwrap_or("#d9a640")
                .to_owned();
            let duration_secs = args
                .get("duration_secs")
                .and_then(|v| v.as_f64())
                .unwrap_or(3.0) as f32;
            let _ = state.cmd_tx.send(BridgeCommand::TriggerThumbnailAlert {
                target: target.clone(),
                color,
                duration_secs,
            });
            tool_text(json!({ "status": "alert_queued", "target": target }), false)
        }
        "stage_reply_clipboard" => {
            let payload = ReplyStagedPayload {
                request_id: args
                    .get("request_id")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                translated_text: args
                    .get("translated_text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                back_check_text: args
                    .get("back_check_text")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                channel: args
                    .get("channel")
                    .and_then(|v| v.as_str())
                    .unwrap_or("回复")
                    .to_owned(),
                auto_copy: args
                    .get("auto_copy")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                return_to_game: args
                    .get("return_to_game")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            };
            let _ = state.cmd_tx.send(BridgeCommand::StageReply(payload));
            tool_text(json!({ "status": "staged" }), false)
        }
        _ => return rpc_err(id, -32602, format!("Unknown tool: {name}")),
    };
    rpc_ok(id, result)
}

#[derive(Debug, Clone, Copy)]
enum DatTargetFilter {
    Any,
    CharOnly,
    UserOnly,
}

fn default_studio_paths(root: &str) -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    let catalog = scan_eve_settings(Path::new(root));
    let Some(prof) = catalog.first().and_then(|s| s.profiles.first()) else {
        return (None, None, None);
    };
    let char_path = prof.char_dats.first().map(|e| e.path.clone());
    let user_path = prof.user_dats.first().map(|e| e.path.clone());
    let yaml = prof.path.join("core_public__.yaml");
    let yaml_opt = if yaml.is_file() { Some(yaml) } else { None };
    (char_path, user_path, yaml_opt)
}

fn resolve_target_list(
    val: Option<&Value>,
    root: &str,
    cache: &std::collections::BTreeMap<String, String>,
    filter: DatTargetFilter,
) -> Vec<PathBuf> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for s in arr.iter().filter_map(Value::as_str) {
        if s.eq_ignore_ascii_case("all") {
            let catalog = scan_eve_settings(Path::new(root));
            for srv in &catalog {
                for prof in &srv.profiles {
                    let iter: Box<dyn Iterator<Item = &PathBuf>> = match filter {
                        DatTargetFilter::CharOnly => {
                            Box::new(prof.char_dats.iter().map(|e| &e.path))
                        }
                        DatTargetFilter::UserOnly => {
                            Box::new(prof.user_dats.iter().map(|e| &e.path))
                        }
                        DatTargetFilter::Any => Box::new(
                            prof.char_dats
                                .iter()
                                .chain(prof.user_dats.iter())
                                .map(|e| &e.path),
                        ),
                    };
                    for p in iter {
                        if !out.contains(p) {
                            out.push(p.clone());
                        }
                    }
                }
            }
        } else if let Some(p) = resolve_path_or_query(root, cache, s, filter)
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

fn resolve_path_or_query(
    root: &str,
    cache: &std::collections::BTreeMap<String, String>,
    query: &str,
    filter: DatTargetFilter,
) -> Option<PathBuf> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let direct = PathBuf::from(q);
    if direct.exists() {
        return Some(direct);
    }
    let catalog = scan_eve_settings(Path::new(root));
    for srv in &catalog {
        for prof in &srv.profiles {
            let entries: Vec<_> = match filter {
                DatTargetFilter::CharOnly => prof.char_dats.iter().collect(),
                DatTargetFilter::UserOnly => prof.user_dats.iter().collect(),
                DatTargetFilter::Any => prof.char_dats.iter().chain(prof.user_dats.iter()).collect(),
            };
            for entry in entries {
                let cached_name = cache.get(&entry.id_str).map(String::as_str);
                let fname = entry
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                if entry.id_str == q
                    || fname.eq_ignore_ascii_case(q)
                    || cached_name.is_some_and(|n| n.eq_ignore_ascii_case(q))
                {
                    return Some(entry.path.clone());
                }
            }
        }
    }
    None
}

fn resolve_dat_target(
    root: &str,
    cache: &std::collections::BTreeMap<String, String>,
    query: &str,
) -> Option<PathBuf> {
    resolve_path_or_query(root, cache, query, DatTargetFilter::Any)
}

fn parse_studio_apply_options(
    modules_val: Option<&Value>,
    char_targets: Vec<PathBuf>,
    user_targets: Vec<PathBuf>,
) -> StudioApplyOptions {
    let empty_map = Map::new();
    let m = modules_val.and_then(Value::as_object).unwrap_or(&empty_map);
    let get_b = |key: &str, default: bool| m.get(key).and_then(Value::as_bool).unwrap_or(default);
    let has_explicit = !m.is_empty();
    StudioApplyOptions {
        apply_public_yaml: get_b("apply_public_yaml", false),
        apply_prefs_ini: get_b("apply_prefs_ini", false),
        apply_window_layout: get_b(
            "apply_window_layout",
            if has_explicit { false } else { !char_targets.is_empty() },
        ),
        apply_stack_public_chats: get_b("apply_stack_public_chats", false),
        apply_overview: get_b("apply_overview", false),
        apply_combat_fx: get_b("apply_combat_fx", false),
        apply_suppress: get_b("apply_suppress", false),
        apply_shortcuts: get_b("apply_shortcuts", false),
        apply_hud_camera_qol: get_b("apply_hud_camera_qol", false),
        clone_neocom_from_source: get_b("clone_neocom_from_source", false),
        clone_info_panels_from_source: get_b("clone_info_panels_from_source", false),
        clone_shortcuts_from_source: get_b("clone_shortcuts_from_source", false),
        clone_damage_msg_from_source: get_b("clone_damage_msg_from_source", false),
        char_targets,
        user_targets,
    }
}

fn parse_sync_modules(val: Option<&Value>) -> Vec<SyncModule> {
    let all = vec![
        SyncModule::WindowLayout,
        SyncModule::Overview,
        SyncModule::Shortcuts,
        SyncModule::GraphicsPotato,
        SyncModule::Audio,
        SyncModule::SuppressedDialogs,
        SyncModule::Channels,
    ];
    let Some(arr) = val.and_then(Value::as_array) else {
        return all;
    };
    let mut out = Vec::new();
    for item in arr.iter().filter_map(Value::as_str) {
        let m = match item.to_ascii_lowercase().as_str() {
            "window_layout" | "windows" => Some(SyncModule::WindowLayout),
            "overview" => Some(SyncModule::Overview),
            "shortcuts" | "hotkeys" => Some(SyncModule::Shortcuts),
            "graphics" | "graphics_potato" => Some(SyncModule::GraphicsPotato),
            "audio" => Some(SyncModule::Audio),
            "suppressed_dialogs" | "suppress" => Some(SyncModule::SuppressedDialogs),
            "channels" | "chat" => Some(SyncModule::Channels),
            _ => None,
        };
        if let Some(module) = m
            && !out.contains(&module)
        {
            out.push(module);
        }
    }
    if out.is_empty() { all } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::RwLock;

    use crate::schema::HubSnapshot;

    fn test_state(allow_write: bool, eve_running: bool, base: &Path) -> Arc<BridgeState> {
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (event_tx, _) = tokio::sync::broadcast::channel(16);
        let snap = HubSnapshot {
            data_root: base.join("data").display().to_string(),
            unified_dir: base.join("data/unified").display().to_string(),
            overview_dir: base.join("overview").display().to_string(),
            eve_settings_root: base.join("eve-settings").display().to_string(),
            backups_eve_settings_dir: base.join("data/backups").display().to_string(),
            allow_write_settings: allow_write,
            eve_running,
            general_channels: vec![exbuddy_core::ChannelEntry {
                id: "ch-1".to_owned(),
                name: "SecretCorp".to_owned(),
                eve_channel_id: Some("12345".to_owned()),
                note: "note".to_owned(),
                password: Some("super-secret-pwd".to_owned()),
                share_across_slots: true,
                subscribe_logs: true,
                has_saved_password: false,
            }],
            ..Default::default()
        };
        Arc::new(BridgeState {
            token: "tok".to_owned(),
            snapshot: Arc::new(RwLock::new(snap)),
            cmd_tx,
            events_tx: event_tx,
            ws_clients: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    #[test]
    fn tools_list_contains_all_26_unique_tools() {
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 26);
        let mut names = HashSet::new();
        for t in tools {
            assert!(names.insert(t["name"].as_str().unwrap().to_owned()));
        }
    }

    #[tokio::test]
    async fn write_tools_blocked_when_write_guard_disabled() {
        let base = std::env::temp_dir().join(format!("exbuddy-mcp-test-{}", Uuid::new_v4()));
        let state = test_state(false, false, &base);
        for tool in [
            ("apply_eve_studio_document", json!({})),
            ("restore_eve_backup", json!({ "snapshot_name": "snap-1" })),
            ("save_eve_profile", json!({ "id": "p1", "name": "Test" })),
            ("delete_eve_profile", json!({ "id": "p1" })),
            ("update_eve_overview", json!({ "user_targets": ["all"] })),
            ("update_app_settings", json!({ "ime_fix_enabled": false })),
        ] {
            let resp = handle_tool_call(
                &state,
                json!(1),
                &json!({ "name": tool.0, "arguments": tool.1 }),
            )
            .await;
            assert_eq!(resp["result"]["isError"], true, "tool {} should be denied", tool.0);
        }
    }

    #[tokio::test]
    async fn eve_write_tools_blocked_when_eve_running() {
        let base = std::env::temp_dir().join(format!("exbuddy-mcp-test-{}", Uuid::new_v4()));
        let state = test_state(true, true, &base);
        for tool in [
            ("apply_eve_studio_document", json!({})),
            ("update_eve_overview", json!({ "user_targets": ["all"] })),
        ] {
            let resp = handle_tool_call(
                &state,
                json!(1),
                &json!({ "name": tool.0, "arguments": tool.1 }),
            )
            .await;
            assert_eq!(resp["result"]["isError"], true, "tool {} should block while running", tool.0);
        }
    }

    #[tokio::test]
    async fn read_only_tools_and_resources_redact_passwords() {
        let base = std::env::temp_dir().join(format!("exbuddy-mcp-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(base.join("overview")).unwrap();
        std::fs::write(base.join("overview/demo.yaml"), b"presets: []").unwrap();
        let state = test_state(false, false, &base);

        let cfg = handle_tool_call(&state, json!(1), &json!({ "name": "get_app_config", "arguments": {} })).await;
        let text = cfg["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"has_password\": true"));
        assert!(!text.contains("super-secret-pwd"));

        let profs = handle_tool_call(&state, json!(2), &json!({ "name": "list_eve_profiles", "arguments": {} })).await;
        assert_eq!(profs["result"]["isError"], false);

        let ov = handle_tool_call(&state, json!(3), &json!({ "name": "list_overview_assets", "arguments": {} })).await;
        let ov_text = ov["result"]["content"][0]["text"].as_str().unwrap();
        assert!(ov_text.contains("demo.yaml"));

        let res = handle_resource_read(&state, json!(4), &json!({ "uri": "exbuddy://overview-files" }));
        assert!(res["result"]["contents"][0]["text"].as_str().unwrap().contains("demo.yaml"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
