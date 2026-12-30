//! EXBuddy Windows 原生主程序入口（`exbuddy.exe`）。

#![cfg_attr(windows, windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod updater;

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use exbuddy_bridge::{
    BridgeCommand, BridgeServerHandle, HubEvent, HubSnapshot, OverlayFeedItem, PerfMetricView,
    ReplyStagedPayload, schema::SlotAssignmentView,
};
use exbuddy_core::{
    AppConfig, ConfigStore, DataPaths, HotkeySpec, LoadStatus, MonitorInfo, Preset, SlotAssignment,
    SlotBinder, layout, next_cycle_slot,
};
use exbuddy_logs::{CombatDpsTracker, CombatEventKind, LogCollectorHandle, LogStreamEvent};
use exbuddy_settings::{
    CharNameCache, EveServerCatalog, SyncModule, apply_potato_graphics, clone_dat_files,
    resolve_character_names, restore_snapshot, selective_sync_dat,
};
use exbuddy_ui::{ExBuddyApp, OverlayAction, OverlayView, Page, UiCommand, theme};
use exbuddy_win32::dps_graph::{
    DpsGraphEvent, DpsGraphPayload, DpsGraphPoint, DpsGraphServiceHandle,
};
use exbuddy_win32::dwm_thumbnail::{
    ThumbnailEvent, ThumbnailItem, ThumbnailServiceHandle, ThumbnailSyncPayload,
};
use exbuddy_win32::hotkeys_win::{HotkeyAction, HotkeyBinding, HotkeyServiceHandle};
use exbuddy_win32::perf::ProcessLoadSampler;
use exbuddy_win32::tray::TrayCommand;
use exbuddy_win32::{activation, audio, clipboard, frame_cap, ime_fix, perf, process, screens, shell};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TitlebarOptions, WindowBounds, WindowOptions,
    px, size,
};
use uuid::Uuid;

const ALL_SYNC_MODULES: [SyncModule; 7] = [
    SyncModule::WindowLayout,
    SyncModule::Overview,
    SyncModule::Shortcuts,
    SyncModule::GraphicsPotato,
    SyncModule::Audio,
    SyncModule::SuppressedDialogs,
    SyncModule::Channels,
];

struct FileWriter(&'static Mutex<fs::File>);

impl io::Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.flush()
    }
}

fn init_logging(logs_dir: &Path) {
    let _ = fs::create_dir_all(logs_dir);
    let log_file = logs_dir.join("exbuddy.log");
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&log_file) {
        let shared: &'static Mutex<fs::File> = Box::leak(Box::new(Mutex::new(file)));
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(move || FileWriter(shared))
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
    }
}

enum BgResult {
    FrameCap {
        status: String,
        notice: String,
        is_error: bool,
    },
    EsiResolved {
        cache: CharNameCache,
        added: usize,
        error: Option<String>,
    },
    SettingsOp {
        notice: String,
        is_error: bool,
        refresh_catalog: bool,
    },
    EveGroupsSynced {
        cache: exbuddy_settings::EveGroupsCache,
        fetched: usize,
        error: Option<String>,
    },
    StudioApplied {
        notice: String,
        is_error: bool,
    },
    UpdateStatusChanged(exbuddy_core::UpdateStatus),
    UpdateReadyToApply {
        tag: String,
        new_exe_path: std::path::PathBuf,
    },
}

fn apply_char_name_cache(catalog: &mut [EveServerCatalog], cache: &CharNameCache) {
    for srv in catalog.iter_mut() {
        for prof in &mut srv.profiles {
            for entry in &mut prof.char_dats {
                if let Some(name) = cache.names.get(&entry.id_str) {
                    entry.display_name = Some(name.clone());
                }
            }
        }
    }
}

fn collect_char_ids(catalog: &[EveServerCatalog]) -> Vec<String> {
    let mut ids = Vec::new();
    for srv in catalog {
        for prof in &srv.profiles {
            for entry in &prof.char_dats {
                if !ids.contains(&entry.id_str) {
                    ids.push(entry.id_str.clone());
                }
            }
        }
    }
    ids
}

fn build_hotkey_bindings(config: &AppConfig) -> Vec<HotkeyBinding> {
    let mut bindings = Vec::new();
    let Some(preset) = config.active_preset() else {
        return bindings;
    };
    let hk = &preset.hotkeys;
    if let Some(s) = hk.toggle_hide_all.as_deref().and_then(HotkeySpec::parse) {
        bindings.push(HotkeyBinding {
            spec: s,
            action: HotkeyAction::ToggleHideAll,
        });
    }
    if let Some(s) = hk.minimize_all.as_deref().and_then(HotkeySpec::parse) {
        bindings.push(HotkeyBinding {
            spec: s,
            action: HotkeyAction::MinimizeAll,
        });
    }
    if let Some(s) = hk.cycle_login_clients.as_deref().and_then(HotkeySpec::parse) {
        bindings.push(HotkeyBinding {
            spec: s,
            action: HotkeyAction::CycleLoginClients,
        });
    }
    if let Some(s) = hk.open_reply_bar.as_deref().and_then(HotkeySpec::parse) {
        bindings.push(HotkeyBinding {
            spec: s,
            action: HotkeyAction::OpenReplyBar,
        });
    }
    if let Some(s) = hk.reset_positions.as_deref().and_then(HotkeySpec::parse) {
        bindings.push(HotkeyBinding {
            spec: s,
            action: HotkeyAction::ResetPositions,
        });
    }
    for group in &preset.cycle_groups {
        if let Some(s) = group.forward_hotkey.as_deref().and_then(HotkeySpec::parse) {
            bindings.push(HotkeyBinding {
                spec: s,
                action: HotkeyAction::CycleForward {
                    group_id: group.id.clone(),
                },
            });
        }
        if let Some(s) = group.backward_hotkey.as_deref().and_then(HotkeySpec::parse) {
            bindings.push(HotkeyBinding {
                spec: s,
                action: HotkeyAction::CycleBackward {
                    group_id: group.id.clone(),
                },
            });
        }
    }
    for slot in &preset.slots {
        if let Some(s) = slot.direct_hotkey.as_deref().and_then(HotkeySpec::parse) {
            bindings.push(HotkeyBinding {
                spec: s,
                action: HotkeyAction::FocusSlot {
                    slot_id: slot.id.clone(),
                },
            });
        }
    }
    bindings
}

fn build_thumbnail_payload(
    config: &AppConfig,
    assignments: &[SlotAssignment],
    fg_hwnd: isize,
    force_hidden: bool,
    monitors: &[MonitorInfo],
    dps_tracker: &CombatDpsTracker,
    now_sec: u64,
) -> ThumbnailSyncPayload {
    let Some(preset) = config.active_preset() else {
        return ThumbnailSyncPayload {
            visible: false,
            always_on_top: true,
            lock_layout: false,
            sync_resize: false,
            minimize_inactive_on_switch: false,
            show_title: true,
            border_thickness: 2,
            snap_gap_px: 0,
            opacity: 0.92,
            monitors: monitors.to_vec(),
            extra_snap_rects: Vec::new(),
            items: Vec::new(),
        };
    };

    let fg_is_eve = assignments.iter().any(|a| a.client.hwnd == fg_hwnd);
    let visible = preset.thumbnails_enabled
        && !force_hidden
        && !assignments.is_empty()
        && (!preset.hide_when_eve_not_frontmost || fg_is_eve);

    let items = assignments
        .iter()
        .filter(|a| !(preset.hide_active_thumbnail && a.client.hwnd == fg_hwnd))
        .map(|a| {
            let char_label = a
                .client
                .character_name
                .as_deref()
                .unwrap_or(if a.client.is_login_screen {
                    "选人界面"
                } else {
                    "EVE"
                });
            let skip_tag = if a.skip_cycle { " [跳过]" } else { "" };
            let (dps_line, dps_sparkline) = match config.general.dps_overlay.effective_thumbnail_dps_mode() {
                exbuddy_core::ThumbnailDpsMode::Off => (None, Vec::new()),
                exbuddy_core::ThumbnailDpsMode::Numeric => (
                    a.client.character_name.as_deref().and_then(|name| {
                        dps_tracker.thumbnail_summary(
                            name,
                            now_sec,
                            config.general.dps_overlay.avg_window_secs,
                        )
                    }),
                    Vec::new(),
                ),
                exbuddy_core::ThumbnailDpsMode::Sparkline => {
                    let line = a.client.character_name.as_deref().and_then(|name| {
                        dps_tracker.thumbnail_summary(
                            name,
                            now_sec,
                            config.general.dps_overlay.avg_window_secs,
                        )
                    });
                    let spark = a
                        .client
                        .character_name
                        .as_deref()
                        .map(|name| {
                            dps_tracker.thumbnail_sparkline(
                                name,
                                now_sec,
                                config.general.dps_overlay.avg_window_secs,
                                45,
                            )
                        })
                        .unwrap_or_default();
                    (line, spark)
                }
            };
            ThumbnailItem {
                slot_id: a.slot_id.clone(),
                target_hwnd: a.client.hwnd,
                title: format!("S{} · {}{}", a.slot_index + 1, char_label, skip_tag),
                rect: layout::clamp_rect_to_monitors(a.rect, monitors),
                highlight_color: a.highlight_color.clone(),
                is_active: a.client.hwnd == fg_hwnd,
                dps_line,
                dps_sparkline,
                is_skipped: a.skip_cycle,
            }
        })
        .collect();

    ThumbnailSyncPayload {
        visible,
        always_on_top: preset.always_on_top,
        lock_layout: preset.lock_layout,
        sync_resize: preset.sync_resize,
        minimize_inactive_on_switch: preset.minimize_inactive_on_switch,
        show_title: preset.show_title,
        border_thickness: preset.border_thickness,
        snap_gap_px: preset.snap_gap_px,
        opacity: preset.thumbnail_opacity,
        monitors: monitors.to_vec(),
        extra_snap_rects: if preset.utility_slot.enabled && config.general.dps_overlay.enabled {
            vec![config.general.dps_overlay.rect]
        } else {
            Vec::new()
        },
        items,
    }
}

fn find_assignment_by_target<'a>(
    assignments: &'a [SlotAssignment],
    target: &str,
) -> Option<&'a SlotAssignment> {
    let q = target.trim();
    if q.is_empty() {
        return None;
    }
    assignments.iter().find(|a| {
        a.slot_id.eq_ignore_ascii_case(q)
            || a.slot_name.eq_ignore_ascii_case(q)
            || a.client
                .character_name
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case(q))
    })
}

fn upsert_preset_in_config(config: &mut AppConfig, preset: Preset) {
    if let Some(existing) = config.presets.iter_mut().find(|p| p.id == preset.id) {
        *existing = preset;
    } else {
        config.presets.push(preset);
    }
}

fn compute_dps_overlay_visible(
    dps_cfg: &exbuddy_core::DpsOverlaySettings,
    assignments: &[SlotAssignment],
    fg_hwnd: isize,
    dps_hwnd: isize,
    hide_all_override: bool,
    demo_active: bool,
) -> bool {
    if !dps_cfg.enabled || hide_all_override {
        return false;
    }
    if demo_active {
        return true;
    }
    if assignments.is_empty() {
        return false;
    }
    if dps_cfg.hide_when_eve_not_frontmost {
        assignments.iter().any(|a| a.client.hwnd == fg_hwnd)
            || (dps_hwnd != 0 && fg_hwnd == dps_hwnd)
    } else {
        true
    }
}

fn build_dps_graph_payload(
    cfg: &AppConfig,
    dps_snap: &exbuddy_logs::DpsSnapshot,
    visible: bool,
    monitors: &[MonitorInfo],
) -> DpsGraphPayload {
    let dps_cfg = &cfg.general.dps_overlay;
    DpsGraphPayload {
        visible,
        rect: dps_cfg.rect,
        always_on_top: dps_cfg.always_on_top,
        lock_position: dps_cfg.lock_position,
        compact_mode: dps_cfg.compact_mode,
        opacity: dps_cfg.opacity,
        show_repairs: dps_cfg.show_repairs,
        show_cap: dps_cfg.show_cap,
        character_label: dps_snap.character_label.clone(),
        available_characters: dps_snap.available_characters.clone(),
        avg_window_secs: dps_snap.avg_window_secs,
        graph_span_secs: dps_snap.graph_span_secs,
        out_dps: dps_snap.out_dps,
        in_dps: dps_snap.in_dps,
        rep_in_hps: dps_snap.rep_in_hps,
        rep_out_hps: dps_snap.rep_out_hps,
        cap_in_gjs: dps_snap.cap_in_gjs,
        cap_out_gjs: dps_snap.cap_out_gjs,
        out_max_hit: dps_snap.out_max_hit,
        in_max_hit: dps_snap.in_max_hit,
        peak_out_dps: dps_snap.peak_out_dps,
        peak_in_dps: dps_snap.peak_in_dps,
        series: dps_snap
            .series
            .iter()
            .map(|pt| DpsGraphPoint {
                out_dps: pt.out_dps,
                in_dps: pt.in_dps,
                rep_in: pt.rep_in,
                rep_out: pt.rep_out,
                cap_in: pt.cap_in,
                cap_out: pt.cap_out,
            })
            .collect(),
        monitors: monitors.to_vec(),
        snap_peers: cfg
            .active_preset()
            .map(|p| p.slots.iter().map(|s| s.thumbnail_rect).collect())
            .unwrap_or_default(),
        snap_gap_px: cfg.active_preset().map(|p| p.snap_gap_px).unwrap_or(0),
    }
}

fn build_runtime_settings_json(cfg: &AppConfig) -> serde_json::Value {
    let g = &cfg.general;
    serde_json::json!({
        "ime_fix_enabled": g.ime_fix_enabled,
        "ime_follow_enabled": g.ime_follow_enabled,
        "volume_follow_enabled": g.volume_follow_enabled,
        "background_volume_percent": g.background_volume_percent,
        "eco_qos_background": g.eco_qos_background,
        "frame_cap_enabled": g.frame_cap_enabled,
        "frame_cap_fps": g.frame_cap_fps,
        "dps_overlay_enabled": g.dps_overlay.enabled,
        "dps_hide_when_eve_not_frontmost": g.dps_overlay.hide_when_eve_not_frontmost,
        "thumbnail_dps_mode": g.dps_overlay.effective_thumbnail_dps_mode(),
        "dps_compact_mode": g.dps_overlay.compact_mode,
        "dps_show_repairs": g.dps_overlay.show_repairs,
        "dps_show_cap": g.dps_overlay.show_cap,
        "dps_avg_window_secs": g.dps_overlay.avg_window_secs,
        "dps_graph_span_secs": g.dps_overlay.graph_span_secs,
        "mcp_allow_agent_write_settings": g.mcp_allow_agent_write_settings,
        "mcp_allow_agent_switch_window": g.mcp_allow_agent_switch_window,
        "update_auto_check_on_startup": g.update.auto_check_on_startup,
        "update_mirror_base_url": g.update.mirror_base_url,
        "update_fallback_to_github": g.update.fallback_to_github
    })
}

fn spawn_frame_cap_job(
    root: std::path::PathBuf,
    enabled: bool,
    fps: u32,
    tx: mpsc::Sender<BgResult>,
    managed_flag: Arc<Mutex<bool>>,
) {
    thread::spawn(move || {
        let res = if enabled {
            frame_cap::apply_frame_cap(&root, fps)
        } else {
            frame_cap::restore_frame_cap(&root)
        };
        match res {
            Ok(msg) => {
                *managed_flag.lock().unwrap_or_else(|e| e.into_inner()) = enabled;
                let _ = tx.send(BgResult::FrameCap {
                    status: if enabled {
                        format!("已限帧 {fps} FPS")
                    } else {
                        "未接管".to_owned()
                    },
                    notice: msg,
                    is_error: false,
                });
            }
            Err(err) => {
                let _ = tx.send(BgResult::FrameCap {
                    status: "应用失败".to_owned(),
                    notice: err,
                    is_error: true,
                });
            }
        }
    });
}

fn sync_snapshot_config(snapshot: &Arc<RwLock<HubSnapshot>>, cfg: &AppConfig) {
    if let Ok(mut snap) = snapshot.write() {
        snap.presets = cfg.presets.clone();
        snap.active_preset_id = cfg.active_preset_id.clone();
        snap.eve_accounts = cfg.general.eve_accounts.clone();
        snap.general_channels = cfg.general.channels.clone();
        snap.runtime_settings = build_runtime_settings_json(cfg);
        snap.allow_write_settings = cfg.general.mcp_allow_agent_write_settings;
        snap.allow_switch_window = cfg.general.mcp_allow_agent_switch_window;
    }
}

fn restore_runtime_overrides(data_root: &Path, active_pids: &[u32], frame_cap_managed: bool) {
    if !active_pids.is_empty() {
        let _ = audio::apply_eve_volume_follow(active_pids, None, false, 100);
        perf::apply_background_scheduling(active_pids, None, false);
    }
    let ownership_exists = data_root.join("frame_cap_ownership.json").exists();
    if frame_cap_managed || ownership_exists {
        match frame_cap::restore_frame_cap(data_root) {
            Ok(msg) => tracing::info!(%msg, "已安全还原显卡驱动限帧状态"),
            Err(err) => tracing::warn!(error = %err, "退出时还原显卡驱动限帧失败"),
        }
    }
}

fn main() {
    // 隔离的驱动限帧子进程入口（必须在单实例锁之前拦截）
    let cli_args: Vec<String> = std::env::args().collect();
    if cli_args.get(1).map(String::as_str) == Some("--frame-cap-helper") {
        std::process::exit(frame_cap::run_helper_entrypoint(&cli_args[2..]));
    }

    #[cfg(windows)]
    exbuddy_win32::dpi::enable_per_monitor_dpi();

    #[cfg(windows)]
    let Some(instance_guard_raw) = exbuddy_win32::single_instance::acquire() else {
        exbuddy_win32::single_instance::notify_existing();
        return;
    };
    #[cfg(windows)]
    let instance_guard_shared = Arc::new(Mutex::new(Some(instance_guard_raw)));

    updater::cleanup_old_binary();

    let data_paths = DataPaths::default_from_env();
    let _ = data_paths.ensure_dirs();
    init_logging(&data_paths.logs_dir());

    let config_store = ConfigStore::new(data_paths.config_file());
    let (config, config_writable, initial_notice) = match config_store.load() {
        Ok((cfg, LoadStatus::Loaded)) => {
            tracing::info!(path = %config_store.path().display(), "已加载配置");
            (cfg, true, None)
        }
        Ok((cfg, LoadStatus::CreatedDefault)) => {
            tracing::info!(path = %config_store.path().display(), "首次启动，已生成默认配置");
            (cfg, true, Some(("已生成默认配置".to_owned(), false)))
        }
        Ok((cfg, LoadStatus::QuarantinedCorrupt(backup))) => {
            tracing::warn!(backup = %backup.display(), "检测到损坏配置，已隔离备份并恢复默认");
            (cfg, true, Some(("原配置损坏已备份恢复".to_owned(), true)))
        }
        Err(err) => {
            tracing::error!(error = %err, "配置加载失败，进入只读保护模式");
            (
                AppConfig::new_default(),
                false,
                Some(("配置只读保护模式".to_owned(), true)),
            )
        }
    };

    let env_boot = exbuddy_win32::eve_paths::collect_environment_report(&data_paths);
    let char_cache_path = data_paths.root().join("char-names-cache.json");
    let initial_char_cache = CharNameCache::load(&char_cache_path);

    let (tray_handle_raw, tray_rx) = match exbuddy_win32::tray::start_tray("EXBuddy — EVE 多开管家") {
        Ok((handle, rx)) => {
            tracing::info!("系统托盘线程已启动");
            (Some(handle), Some(rx))
        }
        Err(err) => {
            tracing::error!(error = %err, "启动系统托盘失败");
            (None, None)
        }
    };
    let tray_handle_shared = Arc::new(Mutex::new(tray_handle_raw));
    let tray_handle_for_loop = Arc::clone(&tray_handle_shared);

    let ime_handle = match ime_fix::ImeFixHandle::start(
        config.general.ime_fix_enabled,
        config.general.ime_follow_enabled,
    ) {
        Ok(h) => {
            tracing::info!("中文输入法修复与跟随线程已启动");
            Some(h)
        }
        Err(err) => {
            tracing::error!(error = %err, "启动输入法修复线程失败");
            None
        }
    };

    let (thumb_handle, thumb_rx) = match ThumbnailServiceHandle::start() {
        Ok((h, rx)) => {
            tracing::info!("DWM 缩略图线程已启动");
            (Some(h), Some(rx))
        }
        Err(err) => {
            tracing::error!(error = %err, "启动 DWM 缩略图线程失败");
            (None, None)
        }
    };

    let (dps_graph_handle, dps_graph_rx) = match DpsGraphServiceHandle::start() {
        Ok((h, rx)) => {
            tracing::info!("实时 DPS 曲线浮窗线程已启动");
            (Some(h), Some(rx))
        }
        Err(err) => {
            tracing::error!(error = %err, "启动 DPS 曲线浮窗线程失败");
            (None, None)
        }
    };

    let (hotkey_handle, hotkey_rx) = match HotkeyServiceHandle::start() {
        Ok((h, rx)) => {
            h.apply_bindings(build_hotkey_bindings(&config));
            tracing::info!("热键与鼠标侧键监听已启动");
            (Some(h), Some(rx))
        }
        Err(err) => {
            tracing::error!(error = %err, "启动热键服务失败");
            (None, None)
        }
    };

    // M4：后台统一日志采集器
    let (log_handle_raw, log_rx) = match LogCollectorHandle::start(
        env_boot.gamelogs.path.clone(),
        env_boot.chatlogs.path.clone(),
        data_paths.unified_dir(),
        data_paths.root().join("sde-glossary-custom.json"),
    ) {
        Ok((h, rx)) => {
            tracing::info!(
                gamelogs = %env_boot.gamelogs.path.display(),
                chatlogs = %env_boot.chatlogs.path.display(),
                "统一日志采集线程已启动"
            );
            (Some(h), Some(rx))
        }
        Err(err) => {
            tracing::error!(error = %err, "启动统一日志采集线程失败");
            (None, None)
        }
    };
    let log_handle_shared = Arc::new(Mutex::new(log_handle_raw));
    let log_handle_for_loop = Arc::clone(&log_handle_shared);

    // M5：MCP / WebSocket 双向中转枢纽
    let initial_scanned_channels: Vec<serde_json::Value> =
        exbuddy_logs::scan_chatlog_channels(&env_boot.chatlogs.path, 300)
            .into_iter()
            .filter_map(|c| serde_json::to_value(c).ok())
            .collect();
    let hub_snapshot = Arc::new(RwLock::new(HubSnapshot {
        presets: config.presets.clone(),
        active_preset_id: config.active_preset_id.clone(),
        eve_accounts: config.general.eve_accounts.clone(),
        general_channels: config.general.channels.clone(),
        channels: initial_scanned_channels,
        runtime_settings: build_runtime_settings_json(&config),
        allow_write_settings: config.general.mcp_allow_agent_write_settings,
        allow_switch_window: config.general.mcp_allow_agent_switch_window,
        unified_dir: data_paths.unified_dir().display().to_string(),
        data_root: data_paths.root().display().to_string(),
        overview_dir: env_boot.overview_dir.path.display().to_string(),
        eve_settings_root: env_boot.eve_settings_root.display().to_string(),
        backups_eve_settings_dir: data_paths.backups_eve_settings_dir().display().to_string(),
        char_name_cache: initial_char_cache.names.clone(),
        eve_running: false,
        ..Default::default()
    }));
    let (bridge_cmd_tx, bridge_cmd_rx) = mpsc::channel::<BridgeCommand>();
    let initial_bridge = if config.general.mcp_enabled {
        match BridgeServerHandle::start(
            config.general.mcp_port,
            config.general.mcp_token.clone(),
            Arc::clone(&hub_snapshot),
            bridge_cmd_tx.clone(),
        ) {
            Ok(srv) => {
                tracing::info!(addr = %srv.local_addr, "MCP / WebSocket 中转枢纽已启动");
                Some(srv)
            }
            Err(err) => {
                tracing::error!(error = %err, "启动 MCP 中转枢纽失败");
                None
            }
        }
    } else {
        None
    };

    let initial_mcp_addr = initial_bridge.as_ref().map(|s| s.local_addr.to_string());
    let initial_mcp_port = config.general.mcp_port;
    let initial_mcp_token = config.general.mcp_token.clone();
    let initial_frame_cap_enabled = config.general.frame_cap_enabled;
    let theme_pref = config.general.theme;
    let (ui_cmd_tx, ui_cmd_rx) = mpsc::channel::<UiCommand>();
    let (overlay_action_tx, overlay_action_rx) = mpsc::channel::<OverlayAction>();
    let (bg_result_tx, bg_result_rx) = mpsc::channel::<BgResult>();
    if config.general.update.auto_check_on_startup {
        let tx = bg_result_tx.clone();
        let upd_cfg = config.general.update.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(5));
            let status = updater::check_for_updates(env!("CARGO_PKG_VERSION"), &upd_cfg);
            let _ = tx.send(BgResult::UpdateStatusChanged(status));
        });
    }

    let data_paths_cleanup = data_paths.clone();
    let last_pids_shared: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let last_pids_for_loop = Arc::clone(&last_pids_shared);
    let frame_cap_managed_shared: Arc<Mutex<bool>> =
        Arc::new(Mutex::new(initial_frame_cap_enabled));
    let frame_cap_managed_for_loop = Arc::clone(&frame_cap_managed_shared);
    #[cfg(windows)]
    let instance_guard_for_loop = Arc::clone(&instance_guard_shared);

    gpui_kit::application()
        .with_assets(exbuddy_ui::ExBuddyAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply_exfa_theme(cx);

            let bounds = Bounds::centered(None, size(px(1360.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1020.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("EXBuddy".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            let data_paths_for_win = data_paths.clone();
            let config_store_for_win = config_store.clone();
            let config_for_win = config.clone();
            let notice_for_win = initial_notice.clone();
            let cache_for_win = initial_char_cache.clone();

            cx.spawn(async move |cx| {
                let Ok((window_handle, view_entity)) = cx
                    .update(|cx| {
                        gpui_kit::open_window(options, cx, move |window, cx| {
                            theme::apply_theme_preference(theme_pref, Some(window), cx);
                            cx.new(|cx| {
                                let mut app = ExBuddyApp::new(
                                    window,
                                    cx,
                                    config_for_win,
                                    config_store_for_win,
                                    config_writable,
                                    data_paths_for_win,
                                    notice_for_win,
                                );
                                app.set_command_sender(ui_cmd_tx);
                                app.mcp_listening_addr = initial_mcp_addr.clone();
                                apply_char_name_cache(&mut app.settings_catalog, &cache_for_win);
                                app
                            })
                        })
                    })
                    .await
                else {
                    tracing::error!("打开 EXBuddy 主窗口失败");
                    cx.update(|cx| cx.quit());
                    return;
                };

                let mut bridge_handle = initial_bridge;
                let mut current_mcp_port = initial_mcp_port;
                let mut current_mcp_token = initial_mcp_token;
                let mut binder = SlotBinder::new();
                let mut perf_sampler = ProcessLoadSampler::new();
                let mut dps_tracker = CombatDpsTracker::new();
                let boot_instant = Instant::now();
                let mut dps_dirty = true;
                let mut dps_was_visible = false;
                let mut dps_was_active = false;
                let mut dps_demo_until: Option<Instant> = None;
                let mut last_fg_hwnd: isize = 0;
                let mut hide_all_override = false;
                let mut last_poll = Instant::now() - Duration::from_secs(10);
                let mut last_perf_tick = Instant::now() - Duration::from_secs(10);
                let mut cached_assignments: Vec<SlotAssignment> = Vec::new();
                let mut cached_monitors: Vec<MonitorInfo> = screens::enumerate_monitors();
                let mut char_systems: HashMap<String, String> = HashMap::new();
                let mut last_login_hwnd: Option<isize> = None;
                let mut last_active_eve_hwnd: Option<isize> = None;
                let mut char_cache = initial_char_cache;
                let mut overlay_window: Option<(AnyWindowHandle, Entity<OverlayView>)> = None;
                let mut pending_overlay_items: Vec<OverlayFeedItem> = Vec::new();
                let mut pending_staged_reply: Option<ReplyStagedPayload> = None;

                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;

                    // 检查副浮窗是否已被用户手动关闭
                    if let Some((ov_win, _)) = overlay_window.as_ref() {
                        let alive = cx.update(|cx| ov_win.update(cx, |_, _, _| {}).is_ok());
                        if !alive {
                            overlay_window = None;
                        }
                    }

                    // 1. 托盘事件
                    if let Some(rx) = &tray_rx {
                        while let Ok(cmd) = rx.try_recv() {
                            match cmd {
                                TrayCommand::ShowMain => {
                                    cx.update(|cx| {
                                        let _ = window_handle.update(cx, |_, window, _| {
                                            window.activate_window();
                                        });
                                    });
                                }
                                TrayCommand::ShowEnvironment => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.set_page(Page::EnvironmentSystem);
                                            app.refresh_environment();
                                            apply_char_name_cache(
                                                &mut app.settings_catalog,
                                                &char_cache,
                                            );
                                            cx.notify();
                                        });
                                        let _ = window_handle.update(cx, |_, window, _| {
                                            window.activate_window();
                                        });
                                    });
                                }
                                TrayCommand::Quit => {
                                    tracing::info!("收到托盘退出指令，准备优雅退出");
                                    let pids: Vec<u32> =
                                        cached_assignments.iter().map(|a| a.client.pid).collect();
                                    let managed = *frame_cap_managed_for_loop
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    restore_runtime_overrides(
                                        data_paths.root(),
                                        &pids,
                                        managed,
                                    );
                                    drop(bridge_handle.take());
                                    cx.update(|cx| cx.quit());
                                    return;
                                }
                            }
                        }
                    }

                    // 2. 后台异步操作结果
                    while let Ok(res) = bg_result_rx.try_recv() {
                        match res {
                            BgResult::FrameCap {
                                status,
                                notice,
                                is_error,
                            } => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.frame_cap_status = status;
                                        app.status_notice = Some((notice, is_error));
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::EsiResolved {
                                cache,
                                added,
                                error,
                            } => {
                                char_cache = cache;
                                let _ = char_cache.save(&char_cache_path);
                                if let Ok(mut snap) = hub_snapshot.write() {
                                    snap.char_name_cache = char_cache.names.clone();
                                }
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        apply_char_name_cache(
                                            &mut app.settings_catalog,
                                            &char_cache,
                                        );
                                        app.status_notice = Some(match error {
                                            Some(e) => (format!("ESI 解析失败: {e}"), true),
                                            None => (format!("ESI 已新增识别 {added} 个角色名"), false),
                                        });
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::SettingsOp {
                                notice,
                                is_error,
                                refresh_catalog,
                            } => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        if refresh_catalog {
                                            app.refresh_environment();
                                            apply_char_name_cache(
                                                &mut app.settings_catalog,
                                                &char_cache,
                                            );
                                        }
                                        app.status_notice = Some((notice, is_error));
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::EveGroupsSynced {
                                cache,
                                fetched,
                                error,
                            } => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.studio.esi_syncing = false;
                                        match error {
                                            Some(err) => {
                                                app.status_notice = Some((
                                                    format!("ESI 实体组同步失败: {err}"),
                                                    true,
                                                ));
                                            }
                                            None => {
                                                let total = cache.groups.len();
                                                app.studio.groups_cache = cache;
                                                app.status_notice = Some((
                                                    format!("ESI 同步完成：新增 {fetched} 项中文实体组（共 {total} 项）"),
                                                    false,
                                                ));
                                            }
                                        }
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::StudioApplied { notice, is_error } => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.refresh_environment();
                                        apply_char_name_cache(
                                            &mut app.settings_catalog,
                                            &char_cache,
                                        );
                                        if !is_error {
                                            app.studio.dirty = false;
                                        }
                                        app.status_notice = Some((notice, is_error));
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::UpdateStatusChanged(status) => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.update_status = status;
                                        cx.notify();
                                    });
                                });
                            }
                            BgResult::UpdateReadyToApply { tag, new_exe_path } => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.update_status = exbuddy_core::UpdateStatus::Applying {
                                            tag: tag.clone(),
                                        };
                                        app.status_notice = Some((
                                            format!("正在应用更新 {tag} 并重启 EXBuddy…"),
                                            false,
                                        ));
                                        cx.notify();
                                    });
                                });
                                let pids: Vec<u32> =
                                    cached_assignments.iter().map(|a| a.client.pid).collect();
                                let managed = *frame_cap_managed_for_loop
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                let swap_res = updater::swap_and_relaunch(&new_exe_path, || {
                                    restore_runtime_overrides(data_paths.root(), &pids, managed);
                                    drop(bridge_handle.take());
                                    drop(
                                        tray_handle_for_loop
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take(),
                                    );
                                    drop(
                                        log_handle_for_loop
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take(),
                                    );
                                    #[cfg(windows)]
                                    drop(
                                        instance_guard_for_loop
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take(),
                                    );
                                });
                                match swap_res {
                                    Ok(()) => {
                                        tracing::info!(%tag, "自动更新热替换完成，准备退出旧实例");
                                        cx.update(|cx| cx.quit());
                                        return;
                                    }
                                    Err(err) => {
                                        tracing::error!(error = %err, %tag, "自动更新应用失败");
                                        cx.update(|cx| {
                                            view_entity.update(cx, |app, cx| {
                                                app.update_status =
                                                    exbuddy_core::UpdateStatus::Error(err.clone());
                                                app.status_notice = Some((err, true));
                                                cx.notify();
                                            });
                                        });
                                    }
                                }
                            }
                        }
                    }

                    // 3. UI 指令处理
                    let mut force_sync = false;
                    let mut need_open_overlay = false;
                    let mut need_focus_reply = false;
                    while let Ok(cmd) = ui_cmd_rx.try_recv() {
                        match cmd {
                            UiCommand::ConfigChanged => {
                                force_sync = true;
                                dps_dirty = true;
                                let cfg = cx.update(|cx| view_entity.read(cx).config.clone());
                                if let Some(ime) = &ime_handle {
                                    ime.update_settings(
                                        cfg.general.ime_fix_enabled,
                                        cfg.general.ime_follow_enabled,
                                    );
                                }
                                if let Some(hk) = &hotkey_handle {
                                    hk.apply_bindings(build_hotkey_bindings(&cfg));
                                }
                                sync_snapshot_config(&hub_snapshot, &cfg);

                                // 动态启停/重启 MCP 服务
                                let should_restart = bridge_handle.is_none()
                                    || current_mcp_port != cfg.general.mcp_port
                                    || current_mcp_token != cfg.general.mcp_token;
                                if !cfg.general.mcp_enabled {
                                    if bridge_handle.take().is_some() {
                                        tracing::info!("MCP 中转服务已按设置关闭");
                                        cx.update(|cx| {
                                            view_entity.update(cx, |app, cx| {
                                                app.mcp_listening_addr = None;
                                                cx.notify();
                                            });
                                        });
                                    }
                                } else if should_restart {
                                    drop(bridge_handle.take());
                                    match BridgeServerHandle::start(
                                        cfg.general.mcp_port,
                                        cfg.general.mcp_token.clone(),
                                        Arc::clone(&hub_snapshot),
                                        bridge_cmd_tx.clone(),
                                    ) {
                                        Ok(srv) => {
                                            let addr_s = srv.local_addr.to_string();
                                            current_mcp_port = cfg.general.mcp_port;
                                            current_mcp_token = cfg.general.mcp_token.clone();
                                            bridge_handle = Some(srv);
                                            cx.update(|cx| {
                                                view_entity.update(cx, |app, cx| {
                                                    app.mcp_listening_addr = Some(addr_s);
                                                    cx.notify();
                                                });
                                            });
                                        }
                                        Err(err) => {
                                            cx.update(|cx| {
                                                view_entity.update(cx, |app, cx| {
                                                    app.mcp_listening_addr = None;
                                                    app.status_notice = Some((
                                                        format!("MCP 服务启动失败: {err}"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                });
                                            });
                                        }
                                    }
                                }
                            }
                            UiCommand::ToggleOverlay => {
                                if let Some((ov_win, _)) = overlay_window.take() {
                                    cx.update(|cx| {
                                        let _ = ov_win.update(cx, |_, window, _| {
                                            window.remove_window();
                                        });
                                    });
                                } else {
                                    need_open_overlay = true;
                                }
                            }
                            UiCommand::ToggleDpsOverlay => {
                                let mut now_enabled = false;
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.mutate_config(|c| {
                                            c.general.dps_overlay.enabled =
                                                !c.general.dps_overlay.enabled;
                                            now_enabled = c.general.dps_overlay.enabled;
                                        });
                                        cx.notify();
                                    });
                                });
                                if !now_enabled {
                                    dps_demo_until = None;
                                }
                                dps_dirty = true;
                            }
                            UiCommand::ResetDpsStats => {
                                dps_tracker.reset();
                                dps_demo_until = None;
                                dps_dirty = true;
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.status_notice =
                                            Some(("已清空实时 DPS 统计与峰值".to_owned(), false));
                                        cx.notify();
                                    });
                                });
                            }
                            UiCommand::DemoDpsBurst => {
                                let now_sec = boot_instant.elapsed().as_secs();
                                dps_tracker.inject_demo_burst(now_sec);
                                dps_demo_until = Some(Instant::now() + Duration::from_secs(30));
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.mutate_config(|c| {
                                            c.general.dps_overlay.enabled = true;
                                        });
                                        app.status_notice =
                                            Some(("已注入 30 秒模拟战斗波形".to_owned(), false));
                                        cx.notify();
                                    });
                                });
                                dps_dirty = true;
                                force_sync = true;
                            }
                            UiCommand::PushTestOverlay => {
                                let item = OverlayFeedItem {
                                    id: Uuid::new_v4().to_string(),
                                    timestamp: Local::now().format("%H:%M:%S").to_string(),
                                    channel: "预警".to_owned(),
                                    source_agent: "EXBuddy 自检".to_owned(),
                                    speaker: "System".to_owned(),
                                    original_text: "Test intel relay from EXBuddy local hub."
                                        .to_owned(),
                                    translated_text: Some(
                                        "来自 EXBuddy 本地中转枢纽的测试预警卡片。".to_owned(),
                                    ),
                                    level: "warn".to_owned(),
                                    link_url: None,
                                };
                                pending_overlay_items.push(item);
                                need_open_overlay = true;
                            }
                            UiCommand::TriggerTestAlert => {
                                let (slot_id, color, secs) = cx.update(|cx| {
                                    let cfg = &view_entity.read(cx).config;
                                    let p = cfg.active_preset();
                                    let id = cached_assignments
                                        .first()
                                        .map(|a| a.slot_id.clone())
                                        .or_else(|| p.and_then(|pr| pr.slots.first()).map(|s| s.id.clone()))
                                        .unwrap_or_default();
                                    let col = p
                                        .map(|pr| pr.alert_flash_color.clone())
                                        .unwrap_or_else(|| "#e5484d".to_owned());
                                    let d = p.map(|pr| pr.alert_duration_secs).unwrap_or(2.5);
                                    (id, col, d)
                                });
                                if let Some(th) = &thumb_handle
                                    && !slot_id.is_empty()
                                {
                                    th.trigger_alert(slot_id, &color, secs);
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.status_notice = Some((
                                                "已向缩略图发送测试闪烁信号".to_owned(),
                                                false,
                                            ));
                                            cx.notify();
                                        });
                                    });
                                }
                            }
                            UiCommand::ApplyFrameCap { enabled, fps } => {
                                spawn_frame_cap_job(
                                    data_paths.root().to_path_buf(),
                                    enabled,
                                    fps,
                                    bg_result_tx.clone(),
                                    Arc::clone(&frame_cap_managed_for_loop),
                                );
                            }
                            UiCommand::RefreshSettingsCatalog => {
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.refresh_environment();
                                        apply_char_name_cache(
                                            &mut app.settings_catalog,
                                            &char_cache,
                                        );
                                        cx.notify();
                                    });
                                });
                            }
                            UiCommand::ResolveEsiNames => {
                                let ids = cx.update(|cx| {
                                    collect_char_ids(&view_entity.read(cx).settings_catalog)
                                });
                                let mut cache_clone = char_cache.clone();
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    match resolve_character_names(&ids, &mut cache_clone) {
                                        Ok(added) => {
                                            let _ = tx.send(BgResult::EsiResolved {
                                                cache: cache_clone,
                                                added,
                                                error: None,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::EsiResolved {
                                                cache: cache_clone,
                                                added: 0,
                                                error: Some(err),
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::RunSettingsSync {
                                source,
                                targets,
                                selective,
                            } => {
                                let eve_running = !cached_assignments.is_empty();
                                let backup_root = data_paths.backups_eve_settings_dir();
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    let res = if selective {
                                        selective_sync_dat(
                                            &source,
                                            &targets,
                                            &ALL_SYNC_MODULES,
                                            &backup_root,
                                            eve_running,
                                        )
                                    } else {
                                        clone_dat_files(&source, &targets, &backup_root, eve_running)
                                    };
                                    match res {
                                        Ok(rep) => {
                                            let skip_note = if rep.skipped.is_empty() {
                                                String::new()
                                            } else {
                                                format!("，跳过 {} 项", rep.skipped.len())
                                            };
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: format!(
                                                    "同步完成：更新 {} 文件{}（备份 {}）",
                                                    rep.updated_count, skip_note, rep.backup_name
                                                ),
                                                is_error: false,
                                                refresh_catalog: true,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: err,
                                                is_error: true,
                                                refresh_catalog: false,
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::ApplyPotatoGraphics { targets } => {
                                let eve_running = !cached_assignments.is_empty();
                                let backup_root = data_paths.backups_eve_settings_dir();
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    match apply_potato_graphics(&targets, &backup_root, eve_running)
                                    {
                                        Ok(rep) => {
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: format!(
                                                    "已对 {} 个账号套用土豆画质预设（备份 {}）",
                                                    rep.updated_count, rep.backup_name
                                                ),
                                                is_error: false,
                                                refresh_catalog: true,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: err,
                                                is_error: true,
                                                refresh_catalog: false,
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::RestoreSnapshot {
                                snapshot_dir,
                                target_profile_dir,
                            } => {
                                let eve_running = !cached_assignments.is_empty();
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    match restore_snapshot(
                                        &snapshot_dir,
                                        &target_profile_dir,
                                        eve_running,
                                    ) {
                                        Ok(count) => {
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: format!("已回滚还原 {count} 个 .dat 文件"),
                                                is_error: false,
                                                refresh_catalog: true,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::SettingsOp {
                                                notice: err,
                                                is_error: true,
                                                refresh_catalog: false,
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::OpenUnifiedDir => {
                                shell::open_folder_in_explorer(&data_paths.unified_dir());
                            }
                            UiCommand::SyncEveGroupsEsi { extra_unknown_ids } => {
                                let cache_path = data_paths.root().join("eve-groups-cache.json");
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    match exbuddy_settings::sync_groups_from_esi(
                                        &cache_path,
                                        &extra_unknown_ids,
                                    ) {
                                        Ok((cache, fetched)) => {
                                            let _ = tx.send(BgResult::EveGroupsSynced {
                                                cache,
                                                fetched,
                                                error: None,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::EveGroupsSynced {
                                                cache: exbuddy_settings::EveGroupsCache::load_or_builtin(&cache_path),
                                                fetched: 0,
                                                error: Some(err),
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::ApplyEveStudio { doc, opts } => {
                                let backups = data_paths.backups_eve_settings_dir();
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    let eve_running = !process::discover_eve_clients().is_empty();
                                    match exbuddy_settings::apply_studio_document(
                                        &doc,
                                        &opts,
                                        &backups,
                                        eve_running,
                                    ) {
                                        Ok(rep) => {
                                            let skip_txt = if rep.skipped.is_empty() {
                                                String::new()
                                            } else {
                                                format!("（跳过 {} 项）", rep.skipped.len())
                                            };
                                            let yaml_txt = if rep.public_updated { " + YAML" } else { "" };
                                            let prefs_txt = if rep.prefs_updated { " + prefs.ini" } else { "" };
                                            let _ = tx.send(BgResult::StudioApplied {
                                                notice: format!(
                                                    "写入成功：{} 角色 / {} 账号{yaml_txt}{prefs_txt} · 备份 {}{skip_txt}",
                                                    rep.char_updated,
                                                    rep.user_updated,
                                                    rep.backup_name
                                                ),
                                                is_error: false,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::StudioApplied {
                                                notice: err,
                                                is_error: true,
                                            });
                                        }
                                    }
                                });
                            }
                            UiCommand::CheckForUpdates => {
                                let upd_cfg = cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.update_status = exbuddy_core::UpdateStatus::Checking;
                                        cx.notify();
                                        app.config.general.update.clone()
                                    })
                                });
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    let status = updater::check_for_updates(
                                        env!("CARGO_PKG_VERSION"),
                                        &upd_cfg,
                                    );
                                    let _ = tx.send(BgResult::UpdateStatusChanged(status));
                                });
                            }
                            UiCommand::StartUpdateDownload(release) => {
                                let tag = release.tag.clone();
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.update_status =
                                            exbuddy_core::UpdateStatus::Downloading {
                                                tag: tag.clone(),
                                                downloaded_bytes: 0,
                                                total_bytes: release.exe_size,
                                            };
                                        cx.notify();
                                    });
                                });
                                let tx = bg_result_tx.clone();
                                thread::spawn(move || {
                                    let tx_prog = tx.clone();
                                    let tag_prog = tag.clone();
                                    let tx_ver = tx.clone();
                                    let tag_ver = tag.clone();
                                    let res = updater::download_and_verify_update(
                                        &release,
                                        move |downloaded_bytes, total_bytes| {
                                            let _ = tx_prog.send(BgResult::UpdateStatusChanged(
                                                exbuddy_core::UpdateStatus::Downloading {
                                                    tag: tag_prog.clone(),
                                                    downloaded_bytes,
                                                    total_bytes,
                                                },
                                            ));
                                        },
                                        move || {
                                            let _ = tx_ver.send(BgResult::UpdateStatusChanged(
                                                exbuddy_core::UpdateStatus::Verifying {
                                                    tag: tag_ver,
                                                },
                                            ));
                                        },
                                    );
                                    match res {
                                        Ok(new_exe_path) => {
                                            let _ = tx.send(BgResult::UpdateReadyToApply {
                                                tag,
                                                new_exe_path,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(BgResult::UpdateStatusChanged(
                                                exbuddy_core::UpdateStatus::Error(err),
                                            ));
                                        }
                                    }
                                });
                            }
                            UiCommand::OpenExternalUrl(url) => {
                                let _ = shell::open_url(&url);
                            }
                        }
                    }

                    // 4. 缩略图用户交互事件回写
                    if let Some(rx) = &thumb_rx {
                        while let Ok(evt) = rx.try_recv() {
                            match evt {
                                ThumbnailEvent::SlotRectChanged { slot_id, rect } => {
                                    let found = cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            let mut matched = false;
                                            app.mutate_config(|c| {
                                                if let Some(p) = c.active_preset_mut()
                                                    && let Some(s) =
                                                        p.slots.iter_mut().find(|s| s.id == slot_id)
                                                {
                                                    s.thumbnail_rect = rect;
                                                    matched = true;
                                                }
                                            });
                                            cx.notify();
                                            matched
                                        })
                                    });
                                    if !found {
                                        binder.set_overflow_rect(&slot_id, rect);
                                    }
                                    force_sync = true;
                                }
                                ThumbnailEvent::SlotsResized { width, height } => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                if let Some(p) = c.active_preset_mut() {
                                                    layout::sync_resize_slots_with_utility(
                                                        &mut p.slots,
                                                        Some(&mut p.utility_slot),
                                                        width,
                                                        height,
                                                    );
                                                }
                                                c.sync_utility_slot_to_widget();
                                            });
                                            cx.notify();
                                        });
                                    });
                                    force_sync = true;
                                }
                                ThumbnailEvent::ToggleSkipSlot { slot_id } => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                if let Some(p) = c.active_preset_mut()
                                                    && let Some(s) =
                                                        p.slots.iter_mut().find(|s| s.id == slot_id)
                                                {
                                                    s.skip_cycle = !s.skip_cycle;
                                                }
                                            });
                                            cx.notify();
                                        });
                                    });
                                    force_sync = true;
                                }
                                ThumbnailEvent::HideAllRequested => {
                                    hide_all_override = true;
                                    force_sync = true;
                                }
                                ThumbnailEvent::Activated { target_hwnd, .. } => {
                                    last_active_eve_hwnd = Some(target_hwnd);
                                    force_sync = true;
                                }
                            }
                        }
                    }

                    // 4b. DPS 曲线浮窗用户交互回写
                    if let Some(rx) = &dps_graph_rx {
                        while let Ok(evt) = rx.try_recv() {
                            match evt {
                                DpsGraphEvent::RectChanged(rect) => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.rect = rect;
                                                c.sync_dps_rect_to_utility_slot();
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::SetCharacterFilter(filter) => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.character_filter = filter;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::SetAvgWindow(secs) => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.avg_window_secs = secs;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::SetGraphSpan(secs) => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.graph_span_secs = secs;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::ToggleCompact => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.compact_mode =
                                                    !c.general.dps_overlay.compact_mode;
                                                if c.general.dps_overlay.compact_mode {
                                                    c.general.dps_overlay.rect.height = 76;
                                                } else if c.general.dps_overlay.rect.height < 130 {
                                                    c.general.dps_overlay.rect.height = 175;
                                                }
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::ToggleRepairs => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.show_repairs =
                                                    !c.general.dps_overlay.show_repairs;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::ToggleCap => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.show_cap =
                                                    !c.general.dps_overlay.show_cap;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::ToggleLock => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.lock_position =
                                                    !c.general.dps_overlay.lock_position;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                                DpsGraphEvent::ResetStats => {
                                    dps_tracker.reset();
                                }
                                DpsGraphEvent::HideRequested => {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                c.general.dps_overlay.enabled = false;
                                            });
                                            cx.notify();
                                        });
                                    });
                                }
                            }
                            dps_dirty = true;
                        }
                    }

                    // 5. 全局热键与鼠标侧键动作
                    if let Some(rx) = &hotkey_rx {
                        while let Ok(action) = rx.try_recv() {
                            match action {
                                HotkeyAction::ToggleHideAll => {
                                    hide_all_override = !hide_all_override;
                                    force_sync = true;
                                }
                                HotkeyAction::MinimizeAll => {
                                    for a in &cached_assignments {
                                        activation::minimize_window(a.client.hwnd);
                                    }
                                }
                                HotkeyAction::CycleLoginClients => {
                                    let logins: Vec<isize> = cached_assignments
                                        .iter()
                                        .filter(|a| a.client.is_login_screen)
                                        .map(|a| a.client.hwnd)
                                        .collect();
                                    if !logins.is_empty() {
                                        let next = last_login_hwnd
                                            .and_then(|h| logins.iter().position(|&x| x == h))
                                            .map(|i| logins[(i + 1) % logins.len()])
                                            .unwrap_or(logins[0]);
                                        last_login_hwnd = Some(next);
                                        let _ = activation::activate_window(next);
                                    }
                                }
                                HotkeyAction::ResetPositions => {
                                    let mons = screens::enumerate_monitors();
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                if let Some(p) = c.active_preset_mut() {
                                                    layout::rescue_all_slots_to_primary(
                                                        &mut p.slots,
                                                        &mons,
                                                    );
                                                }
                                            });
                                            cx.notify();
                                        });
                                    });
                                    force_sync = true;
                                }
                                HotkeyAction::FocusSlot { slot_id } => {
                                    if let Some(a) =
                                        cached_assignments.iter().find(|a| a.slot_id == slot_id)
                                    {
                                        last_active_eve_hwnd = Some(a.client.hwnd);
                                        let _ = activation::activate_window(a.client.hwnd);
                                    }
                                }
                                HotkeyAction::CycleForward { ref group_id }
                                | HotkeyAction::CycleBackward { ref group_id } => {
                                    let forward =
                                        matches!(action, HotkeyAction::CycleForward { .. });
                                    let group_id = group_id.clone();
                                    let fg = activation::foreground_hwnd();
                                    let active_slot = cached_assignments
                                        .iter()
                                        .find(|a| a.client.hwnd == fg)
                                        .map(|a| a.slot_id.clone());
                                    let online_ids: Vec<String> = cached_assignments
                                        .iter()
                                        .map(|a| a.slot_id.clone())
                                        .collect();
                                    let skipped_ids: Vec<String> = cached_assignments
                                        .iter()
                                        .filter(|a| a.skip_cycle)
                                        .map(|a| a.slot_id.clone())
                                        .collect();
                                    let group_slots: Vec<String> = cx.update(|cx| {
                                        view_entity
                                            .read(cx)
                                            .config
                                            .active_preset()
                                            .and_then(|p| {
                                                p.cycle_groups.iter().find(|g| g.id == group_id)
                                            })
                                            .map(|g| g.slot_ids.clone())
                                            .unwrap_or_default()
                                    });
                                    if let Some(target_slot) = next_cycle_slot(
                                        &group_slots,
                                        active_slot.as_deref(),
                                        &online_ids,
                                        &skipped_ids,
                                        forward,
                                    ) && let Some(a) = cached_assignments
                                        .iter()
                                        .find(|a| a.slot_id == target_slot)
                                    {
                                        last_active_eve_hwnd = Some(a.client.hwnd);
                                        let _ = activation::activate_window(a.client.hwnd);
                                    }
                                }
                                HotkeyAction::OpenReplyBar => {
                                    need_open_overlay = true;
                                    need_focus_reply = true;
                                }
                            }
                        }
                    }

                    // 6. M4：统一日志事件流
                    if let Some(rx) = &log_rx {
                        let mut ui_dirty = false;
                        while let Ok(evt) = rx.try_recv() {
                            match evt {
                                LogStreamEvent::Combat(ev) => {
                                    dps_tracker.record_event(&ev, boot_instant.elapsed().as_secs());
                                    dps_dirty = true;
                                    if ev.kind == CombatEventKind::SystemJump
                                        && let Some(sys) = &ev.system_name
                                    {
                                        char_systems
                                            .insert(ev.character.to_ascii_lowercase(), sys.clone());
                                    }
                                    if let Ok(json) = serde_json::to_value(&ev) {
                                        if let Ok(mut snap) = hub_snapshot.write() {
                                            snap.recent_combat.push(json.clone());
                                            if snap.recent_combat.len() > 500 {
                                                let drop_n = snap.recent_combat.len() - 500;
                                                snap.recent_combat.drain(0..drop_n);
                                            }
                                        }
                                        if let Some(srv) = &bridge_handle {
                                            srv.broadcast(HubEvent::CombatEvent(json));
                                        }
                                    }
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, _| {
                                            app.recent_combat.push(ev);
                                            if app.recent_combat.len() > 200 {
                                                let drop_n = app.recent_combat.len() - 200;
                                                app.recent_combat.drain(0..drop_n);
                                            }
                                        });
                                    });
                                    ui_dirty = true;
                                }
                                LogStreamEvent::CombatAlert(sig) => {
                                    let (min_dmg, inc_miss, color, secs) = cx.update(|cx| {
                                        view_entity
                                            .read(cx)
                                            .config
                                            .active_preset()
                                            .map(|p| {
                                                (
                                                    p.alert_min_damage,
                                                    p.alert_include_misses,
                                                    p.alert_flash_color.clone(),
                                                    p.alert_duration_secs,
                                                )
                                            })
                                            .unwrap_or((1, true, "#e5484d".to_owned(), 3.0))
                                    });
                                    let triggered = if sig.is_miss {
                                        inc_miss
                                    } else {
                                        sig.damage >= min_dmg
                                    };
                                    if triggered
                                        && let Some(a) = find_assignment_by_target(
                                            &cached_assignments,
                                            &sig.character,
                                        )
                                        && let Some(th) = &thumb_handle
                                    {
                                        th.trigger_alert(a.slot_id.clone(), &color, secs);
                                    }
                                }
                                LogStreamEvent::Chat(msg) => {
                                    if let Ok(json) = serde_json::to_value(&msg) {
                                        if let Ok(mut snap) = hub_snapshot.write() {
                                            snap.recent_chat.push(json.clone());
                                            if snap.recent_chat.len() > 500 {
                                                let drop_n = snap.recent_chat.len() - 500;
                                                snap.recent_chat.drain(0..drop_n);
                                            }
                                        }
                                        if let Some(srv) = &bridge_handle {
                                            srv.broadcast(HubEvent::ChatMessage(json));
                                        }
                                    }
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, _| {
                                            app.recent_chat.push(msg);
                                            if app.recent_chat.len() > 200 {
                                                let drop_n = app.recent_chat.len() - 200;
                                                app.recent_chat.drain(0..drop_n);
                                            }
                                        });
                                    });
                                    ui_dirty = true;
                                }
                                LogStreamEvent::ChannelDiscovered(ch) => {
                                    if let Ok(json) = serde_json::to_value(&ch)
                                        && let Ok(mut snap) = hub_snapshot.write()
                                    {
                                        snap.channels.push(json);
                                    }
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, _| {
                                            app.discovered_channels.push(ch);
                                        });
                                    });
                                    ui_dirty = true;
                                }
                            }
                        }
                        if ui_dirty {
                            cx.update(|cx| {
                                view_entity.update(cx, |_, cx| cx.notify());
                            });
                        }
                    }

                    // 7. M5：外部 Agent / Web 反向指令
                    while let Ok(bcmd) = bridge_cmd_rx.try_recv() {
                        match bcmd {
                            BridgeCommand::SwitchClient { target } => {
                                let allow = cx.update(|cx| {
                                    view_entity.read(cx).config.general.mcp_allow_agent_switch_window
                                });
                                if allow
                                    && let Some(a) =
                                        find_assignment_by_target(&cached_assignments, &target)
                                {
                                    last_active_eve_hwnd = Some(a.client.hwnd);
                                    let _ = activation::activate_window(a.client.hwnd);
                                }
                            }
                            BridgeCommand::UpsertPreset { preset } => {
                                let allow = cx.update(|cx| {
                                    view_entity
                                        .read(cx)
                                        .config
                                        .general
                                        .mcp_allow_agent_write_settings
                                });
                                if allow {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                upsert_preset_in_config(c, preset);
                                                c.sync_utility_slot_to_widget();
                                            });
                                            app.status_notice = Some((
                                                "外部 Agent 已更新联合预设".to_owned(),
                                                false,
                                            ));
                                            cx.notify();
                                        });
                                    });
                                    force_sync = true;
                                }
                            }
                            BridgeCommand::PatchAppSettings(patch) => {
                                let allow = cx.update(|cx| {
                                    view_entity
                                        .read(cx)
                                        .config
                                        .general
                                        .mcp_allow_agent_write_settings
                                });
                                if allow {
                                    let frame_cap_update = patch.frame_cap_enabled.is_some()
                                        || patch.frame_cap_fps.is_some();
                                    let (fc_enabled, fc_fps) = cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.mutate_config(|c| {
                                                if let Some(pid) = patch.active_preset_id {
                                                    c.set_active_preset(&pid);
                                                }
                                                if let Some(accounts) = patch.eve_accounts {
                                                    c.general.eve_accounts = accounts;
                                                }
                                                if let Some(v) = patch.ime_fix_enabled {
                                                    c.general.ime_fix_enabled = v;
                                                }
                                                if let Some(v) = patch.ime_follow_enabled {
                                                    c.general.ime_follow_enabled = v;
                                                }
                                                if let Some(v) = patch.volume_follow_enabled {
                                                    c.general.volume_follow_enabled = v;
                                                }
                                                if let Some(v) = patch.background_volume_percent {
                                                    c.general.background_volume_percent =
                                                        v.min(100);
                                                }
                                                if let Some(v) = patch.eco_qos_background {
                                                    c.general.eco_qos_background = v;
                                                }
                                                if let Some(v) = patch.frame_cap_enabled {
                                                    c.general.frame_cap_enabled = v;
                                                }
                                                if let Some(v) = patch.frame_cap_fps {
                                                    c.general.frame_cap_fps = v.clamp(15, 240);
                                                }
                                                if let Some(v) = patch.dps_overlay_enabled {
                                                    c.general.dps_overlay.enabled = v;
                                                }
                                                if let Some(v) =
                                                    patch.dps_hide_when_eve_not_frontmost
                                                {
                                                    c.general
                                                        .dps_overlay
                                                        .hide_when_eve_not_frontmost = v;
                                                }
                                                if let Some(m) = patch.thumbnail_dps_mode {
                                                    c.general
                                                        .dps_overlay
                                                        .set_thumbnail_dps_mode(m);
                                                }
                                                if let Some(v) = patch.dps_compact_mode {
                                                    c.general.dps_overlay.compact_mode = v;
                                                }
                                                if let Some(v) = patch.dps_show_repairs {
                                                    c.general.dps_overlay.show_repairs = v;
                                                }
                                                if let Some(v) = patch.dps_show_cap {
                                                    c.general.dps_overlay.show_cap = v;
                                                }
                                                if let Some(v) = patch.dps_avg_window_secs {
                                                    c.general.dps_overlay.avg_window_secs =
                                                        v.clamp(1, 300);
                                                }
                                                if let Some(v) = patch.dps_graph_span_secs {
                                                    c.general.dps_overlay.graph_span_secs =
                                                        v.clamp(10, 300);
                                                }
                                                if let Some(ch) = patch.upsert_channel {
                                                    if let Some(existing) = c
                                                        .general
                                                        .channels
                                                        .iter_mut()
                                                        .find(|x| x.id == ch.id)
                                                    {
                                                        *existing = ch;
                                                    } else {
                                                        c.general.channels.push(ch);
                                                    }
                                                }
                                                if let Some(rem_id) = patch.remove_channel_id {
                                                    c.general
                                                        .channels
                                                        .retain(|x| x.id != rem_id);
                                                }
                                                c.sync_utility_slot_to_widget();
                                            });
                                            app.status_notice = Some((
                                                "外部 Agent 已更新 EXBuddy 配置".to_owned(),
                                                false,
                                            ));
                                            cx.notify();
                                            (
                                                app.config.general.frame_cap_enabled,
                                                app.config.general.frame_cap_fps,
                                            )
                                        })
                                    });
                                    if frame_cap_update {
                                        spawn_frame_cap_job(
                                            data_paths.root().to_path_buf(),
                                            fc_enabled,
                                            fc_fps,
                                            bg_result_tx.clone(),
                                            Arc::clone(&frame_cap_managed_for_loop),
                                        );
                                    }
                                    force_sync = true;
                                }
                            }
                            BridgeCommand::NotifyRefreshSettings => {
                                let groups_path =
                                    data_paths.root().join("eve-groups-cache.json");
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.refresh_environment();
                                        apply_char_name_cache(
                                            &mut app.settings_catalog,
                                            &char_cache,
                                        );
                                        app.refresh_eve_profiles();
                                        app.studio.groups_cache =
                                            exbuddy_settings::EveGroupsCache::load_or_builtin(
                                                &groups_path,
                                            );
                                        cx.notify();
                                    });
                                });
                            }
                            BridgeCommand::PushOverlayItem(item) => {
                                pending_overlay_items.push(item);
                                need_open_overlay = true;
                            }
                            BridgeCommand::TriggerThumbnailAlert {
                                target,
                                color,
                                duration_secs,
                            } => {
                                if let Some(th) = &thumb_handle {
                                    let slot_id = find_assignment_by_target(
                                        &cached_assignments,
                                        &target,
                                    )
                                    .map(|a| a.slot_id.clone())
                                    .unwrap_or(target);
                                    th.trigger_alert(slot_id, &color, duration_secs);
                                }
                            }
                            BridgeCommand::StageReply(payload) => {
                                if payload.auto_copy {
                                    let _ = clipboard::set_clipboard_text(&payload.translated_text);
                                }
                                let return_to_game = payload.return_to_game;
                                pending_staged_reply = Some(payload);
                                need_open_overlay = true;
                                if return_to_game
                                    && let Some(hwnd) = last_active_eve_hwnd
                                {
                                    let _ = activation::activate_window(hwnd);
                                }
                            }
                        }
                    }

                    // 8. 副浮窗动作回传
                    while let Ok(oact) = overlay_action_rx.try_recv() {
                        match oact {
                            OverlayAction::SendReplyRequest(req) => {
                                if let Some(srv) = &bridge_handle {
                                    srv.broadcast(HubEvent::ReplyRequested(req));
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.status_notice = Some((
                                                "回复翻译请求已广播至外部 Agent".to_owned(),
                                                false,
                                            ));
                                            cx.notify();
                                        });
                                    });
                                } else {
                                    cx.update(|cx| {
                                        view_entity.update(cx, |app, cx| {
                                            app.status_notice = Some((
                                                "MCP 中转服务未启动，无法发送翻译请求".to_owned(),
                                                true,
                                            ));
                                            cx.notify();
                                        });
                                    });
                                }
                            }
                            OverlayAction::CopyAndReturnToGame(text) => {
                                let _ = clipboard::set_clipboard_text(&text);
                                if let Some(hwnd) = last_active_eve_hwnd {
                                    let _ = activation::activate_window(hwnd);
                                }
                            }
                        }
                    }

                    // 统一打开或更新通用透明浮窗
                    if need_open_overlay && overlay_window.is_none() {
                        let opacity = cx.update(|cx| {
                            view_entity.read(cx).config.general.overlay_opacity
                        });
                        let tx = overlay_action_tx.clone();
                        let opened = cx
                            .update(|cx| {
                                let bounds = Bounds::centered(None, size(px(440.), px(340.)), cx);
                                let options = WindowOptions {
                                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                                    window_min_size: Some(size(px(320.), px(220.))),
                                    titlebar: Some(TitlebarOptions {
                                        title: Some("EXBuddy 浮窗".into()),
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                };
                                gpui_kit::open_window(options, cx, move |window, cx| {
                                    cx.new(|cx| OverlayView::new(window, cx, Some(tx), opacity))
                                })
                            })
                            .await;
                        if let Ok((ov_win, ov_entity)) = opened {
                            overlay_window = Some((ov_win, ov_entity));
                        }
                    }
                    if let Some((ov_win, ov_entity)) = overlay_window.as_ref() {
                        if !pending_overlay_items.is_empty()
                            || pending_staged_reply.is_some()
                            || need_focus_reply
                        {
                            let items: Vec<OverlayFeedItem> =
                                std::mem::take(&mut pending_overlay_items);
                            let staged = pending_staged_reply.take();
                            let ov_win = *ov_win;
                            let ov_entity = ov_entity.clone();
                            cx.update(|cx| {
                                let _ = ov_win.update(cx, |_, window, cx| {
                                    ov_entity.update(cx, |ov, cx| {
                                        for it in items {
                                            ov.push_item(it);
                                        }
                                        if let Some(rp) = staged {
                                            ov.set_staged_reply(rp);
                                        }
                                        if need_focus_reply {
                                            ov.focus_reply(window, cx);
                                        }
                                        cx.notify();
                                    });
                                    if need_focus_reply {
                                        window.activate_window();
                                    }
                                });
                            });
                        }
                    } else if pending_overlay_items.len() > 200 {
                        let drop_n = pending_overlay_items.len() - 200;
                        pending_overlay_items.drain(0..drop_n);
                    }

                    // 9. 定期轮询 EVE 客户端与显示器，并在前台窗口变化时立即同步缩略图与 DPS 浮窗显隐
                    let cur_fg = activation::foreground_hwnd();
                    if cur_fg != last_fg_hwnd {
                        last_fg_hwnd = cur_fg;
                        force_sync = true;
                    }
                    if force_sync || last_poll.elapsed() >= Duration::from_millis(500) {
                        last_poll = Instant::now();
                        let clients = process::discover_eve_clients();
                        cached_monitors = screens::enumerate_monitors();
                        let fg = cur_fg;
                        let cfg_snapshot = cx.update(|cx| view_entity.read(cx).config.clone());
                        if let Some(preset) = cfg_snapshot.active_preset() {
                            let assignments = binder.assign_with_accounts(
                                preset,
                                &cfg_snapshot.general.eve_accounts,
                                &clients,
                            );
                            if let Some(active) = assignments.iter().find(|a| a.client.hwnd == fg) {
                                last_active_eve_hwnd = Some(active.client.hwnd);
                            }
                            if assignments != cached_assignments {
                                cached_assignments = assignments.clone();
                                *last_pids_for_loop
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()) =
                                    assignments.iter().map(|a| a.client.pid).collect();
                                cx.update(|cx| {
                                    view_entity.update(cx, |app, cx| {
                                        app.set_live_assignments(assignments);
                                        cx.notify();
                                    });
                                });
                                if let Some(srv) = &bridge_handle {
                                    let views: Vec<serde_json::Value> = cached_assignments
                                        .iter()
                                        .filter_map(|a| {
                                            let sys = a
                                                .client
                                                .character_name
                                                .as_deref()
                                                .and_then(|n| {
                                                    char_systems.get(&n.to_ascii_lowercase())
                                                })
                                                .cloned();
                                            serde_json::to_value(
                                                SlotAssignmentView::from_assignment(a, sys),
                                            )
                                            .ok()
                                        })
                                        .collect();
                                    srv.broadcast(HubEvent::ClientsUpdated(views));
                                }
                            }
                        }
                        if let Some(th) = &thumb_handle {
                            th.sync_state(build_thumbnail_payload(
                                &cfg_snapshot,
                                &cached_assignments,
                                fg,
                                hide_all_override,
                                &cached_monitors,
                                &dps_tracker,
                                boot_instant.elapsed().as_secs(),
                            ));
                        }
                        if let Some(dg) = &dps_graph_handle {
                            let demo_active =
                                dps_demo_until.is_some_and(|until| Instant::now() < until);
                            if !demo_active {
                                dps_demo_until = None;
                            }
                            let eff_visible = compute_dps_overlay_visible(
                                &cfg_snapshot.general.dps_overlay,
                                &cached_assignments,
                                fg,
                                dg.hwnd(),
                                hide_all_override,
                                demo_active,
                            );
                            if eff_visible != dps_was_visible {
                                let now_sec = boot_instant.elapsed().as_secs();
                                let dps_cfg = &cfg_snapshot.general.dps_overlay;
                                let dps_snap = dps_tracker.snapshot(
                                    now_sec,
                                    dps_cfg.character_filter.as_deref(),
                                    dps_cfg.avg_window_secs,
                                    dps_cfg.graph_span_secs,
                                );
                                dg.sync_state(build_dps_graph_payload(
                                    &cfg_snapshot,
                                    &dps_snap,
                                    eff_visible,
                                    &cached_monitors,
                                ));
                                dps_was_visible = eff_visible;
                                dps_was_active = dps_snap.is_active;
                                dps_dirty = false;
                            }
                        }
                    }

                    // 10. 1s 性能采样、WASAPI 音量跟随、EcoQoS 调度与 MCP 快照刷新
                    if last_perf_tick.elapsed() >= Duration::from_secs(1) {
                        last_perf_tick = Instant::now();
                        let pids: Vec<u32> =
                            cached_assignments.iter().map(|a| a.client.pid).collect();
                        let fg = activation::foreground_hwnd();
                        let fg_pid = cached_assignments
                            .iter()
                            .find(|a| a.client.hwnd == fg)
                            .map(|a| a.client.pid);
                        let cfg = cx.update(|cx| view_entity.read(cx).config.clone());

                        let metrics: Vec<PerfMetricView> = perf_sampler
                            .sample(&pids)
                            .into_iter()
                            .map(|s| PerfMetricView {
                                pid: s.pid,
                                cpu_percent: s.cpu_percent,
                                memory_mb: s.memory_mb,
                                gpu_percent: s.gpu_percent,
                            })
                            .collect();

                        if !pids.is_empty() {
                            let _ = audio::apply_eve_volume_follow(
                                &pids,
                                fg_pid,
                                cfg.general.volume_follow_enabled,
                                cfg.general.background_volume_percent,
                            );
                            perf::apply_background_scheduling(
                                &pids,
                                fg_pid,
                                cfg.general.eco_qos_background,
                            );
                        }

                        let ws_count = bridge_handle
                            .as_ref()
                            .map(|s| s.ws_client_count())
                            .unwrap_or(0);

                        // 实时 DPS 曲线快照（仅在启用或有活跃数据时推送，空闲零重绘）
                        let now_sec = boot_instant.elapsed().as_secs();
                        let dps_cfg = &cfg.general.dps_overlay;
                        let dps_snap = dps_tracker.snapshot(
                            now_sec,
                            dps_cfg.character_filter.as_deref(),
                            dps_cfg.avg_window_secs,
                            dps_cfg.graph_span_secs,
                        );
                        let dps_json = serde_json::to_value(&dps_snap).ok();

                        if let Some(dg) = &dps_graph_handle {
                            let demo_active =
                                dps_demo_until.is_some_and(|until| Instant::now() < until);
                            if !demo_active {
                                dps_demo_until = None;
                            }
                            let eff_visible = compute_dps_overlay_visible(
                                dps_cfg,
                                &cached_assignments,
                                fg,
                                dg.hwnd(),
                                hide_all_override,
                                demo_active,
                            );
                            let should_push = (eff_visible != dps_was_visible)
                                || (eff_visible
                                    && (dps_dirty || dps_snap.is_active || dps_was_active));
                            if should_push {
                                dg.sync_state(build_dps_graph_payload(
                                    &cfg,
                                    &dps_snap,
                                    eff_visible,
                                    &cached_monitors,
                                ));
                                dps_was_visible = eff_visible;
                                dps_was_active = dps_snap.is_active;
                                dps_dirty = false;
                            }
                        }

                        if let Ok(mut snap) = hub_snapshot.write() {
                            snap.assignments = cached_assignments
                                .iter()
                                .map(|a| {
                                    let sys = a
                                        .client
                                        .character_name
                                        .as_deref()
                                        .and_then(|n| char_systems.get(&n.to_ascii_lowercase()))
                                        .cloned();
                                    SlotAssignmentView::from_assignment(a, sys)
                                })
                                .collect();
                            snap.monitors = cached_monitors.clone();
                            snap.perf = metrics.clone();
                            snap.dps_snapshot = dps_json;
                            snap.eve_running = !cached_assignments.is_empty();
                        }

                        cx.update(|cx| {
                            view_entity.update(cx, |app, cx| {
                                let changed = app.perf_metrics != metrics
                                    || app.ws_client_count != ws_count;
                                app.perf_metrics = metrics;
                                app.ws_client_count = ws_count;
                                if changed {
                                    cx.notify();
                                }
                            });
                        });
                    }
                }
            })
            .detach();
        });

    let last_pids = last_pids_shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let frame_cap_managed = *frame_cap_managed_shared
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    restore_runtime_overrides(data_paths_cleanup.root(), &last_pids, frame_cap_managed);
    drop(
        log_handle_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(),
    );
    drop(
        tray_handle_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(),
    );
    tracing::info!("EXBuddy 已优雅退出");
}
