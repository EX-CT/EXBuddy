//! 独立拆分的功能页（每页单一职责，清晰易找）：
//! - `render_ime_fix`：中文输入法修复与跟随
//! - `render_performance_audio`：性能调度、三卡驱动限帧与 WASAPI 音量跟随
//! - `render_dps_graph`：实时 DPS 曲线浮窗（类 PyEveLiveDPS）
//! - `render_eve_settings`：EVE 客户端 `.dat` 同步、土豆画质、快照回滚与自有总览
//! - `render_channels`：频道互通清单与可选密码本（密码直存 `config.json`）
//! - `render_logs_sde`：统一日志采集与 SDE 词库
//! - `render_mcp_bridge`：MCP 双向中转枢纽
//! - `render_general`：通用设置

use exbuddy_core::{ThemePreference, ThumbnailDpsMode};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div, px,
};

use crate::app_view::{ExBuddyApp, UiCommand};
use crate::components::{
    choice_button, kv_row, mini, mini_primary, page_title, section, setting_row, status_tag,
};
use crate::theme::colors;

fn bool_toggle_pair(
    id_prefix: &'static str,
    enabled: bool,
    cx: &mut Context<ExBuddyApp>,
    setter: fn(&mut exbuddy_core::AppConfig, bool),
) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(3.))
        .child(
            choice_button(
                gpui::SharedString::from(format!("{id_prefix}-on")),
                "开启",
                enabled,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| setter(c, true));
                cx.notify();
            })),
        )
        .child(
            choice_button(
                gpui::SharedString::from(format!("{id_prefix}-off")),
                "关闭",
                !enabled,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| setter(c, false));
                cx.notify();
            })),
        )
}

/// 1. 中文输入法修复页。
pub fn render_ime_fix(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let g = &app.config.general;

    let ime_card = section("中文输入法候选框修复与光标跟随", Some("零注入合规".into()))
        .child(setting_row(
            "启用中文输入法候选框修复",
            "向默认 IME 窗口补发 WM_IME_SETCONTEXT (0xC000_000F)，解决候选框不显示。",
            bool_toggle_pair("ime-fix", g.ime_fix_enabled, cx, |c, v| {
                c.general.ime_fix_enabled = v;
            }),
        ))
        .child(setting_row(
            "候选框跟随上次单击位置",
            "记录客户端内最后一次单击（排除拖拽与隐藏指针转视角），通过 WM_IME_CONTROL 紧贴输入框。",
            bool_toggle_pair("ime-follow", g.ime_follow_enabled, cx, |c, v| {
                c.general.ime_follow_enabled = v;
            }),
        ));

    let note_card = section("兼容与使用说明", None)
        .child(kv_row(
            "支持输入法",
            "微软拼音 / 五笔 / 微信输入法 / 搜狗 / QQ 拼音 / 小狼毫 / 日语 / 韩语",
            Some(colors::ok()),
        ))
        .child(kv_row(
            "底部防遮挡",
            "靠近屏幕底边时自动抬高并避让 EVE 自绘拼音行",
            None,
        ))
        .child(kv_row(
            "多屏混合 DPI",
            "已自动按目标窗口 DPI 感知空间换算坐标",
            None,
        ))
        .child(kv_row(
            "权限提示",
            "若 EVE 以管理员权限运行，EXBuddy 也需同步提权才能送达消息",
            Some(colors::warn()),
        ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "输入法修复",
            "纯公开 Windows IME 接口，参考官方确认合规的进程外修复方案。",
            Some(status_tag(
                if g.ime_fix_enabled { "运行中" } else { "已关闭" },
                if g.ime_fix_enabled { colors::ok() } else { colors::dim() },
            )),
        ))
        .child(ime_card)
        .child(note_card)
}

/// 2. 性能调度、三卡驱动限帧与 WASAPI 音量跟随页。
pub fn render_performance_audio(
    app: &ExBuddyApp,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let g = &app.config.general;
    let bg_vol = g.background_volume_percent;
    let cur_fps = g.frame_cap_fps;
    let cap_on = g.frame_cap_enabled;

    let mut vol_btns = div().flex().flex_row().flex_none().gap(px(3.));
    for pct in [0u8, 10, 20, 35] {
        let lbl = if pct == 0 {
            "静音".to_owned()
        } else {
            format!("{pct}%")
        };
        vol_btns = vol_btns.child(
            choice_button(
                gpui::SharedString::from(format!("bg-vol-{pct}")),
                lbl,
                bg_vol == pct,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| c.general.background_volume_percent = pct);
                cx.notify();
            })),
        );
    }

    let mut fps_btns = div().flex().flex_row().flex_none().gap(px(3.));
    for fps in [30u32, 45, 60, 90, 120] {
        fps_btns = fps_btns.child(
            choice_button(
                gpui::SharedString::from(format!("fps-{fps}")),
                format!("{fps}"),
                cur_fps == fps,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| c.general.frame_cap_fps = fps);
                if this.config.general.frame_cap_enabled {
                    this.emit_command(UiCommand::ApplyFrameCap { enabled: true, fps });
                }
                cx.notify();
            })),
        );
    }

    let audio_card = section("WASAPI 智能音量跟随", None)
        .child(setting_row(
            "启用前后台音量跟随",
            format!("前台客户端 100% 音量，后台多开自动降至 {bg_vol}%（退出自动恢复）。"),
            bool_toggle_pair("vol-follow", g.volume_follow_enabled, cx, |c, v| {
                c.general.volume_follow_enabled = v;
            }),
        ))
        .child(setting_row("后台客户端目标音量", "0% 表示完全静音。", vol_btns));

    let perf_card = section("后台调度与三卡驱动限帧", None)
        .child(setting_row(
            "后台 EcoQoS 效率模式与低优先级调度",
            "前台满血 NORMAL 优先级；后台小号切至 BELOW_NORMAL + EcoQoS（零注入）。",
            bool_toggle_pair("eco-qos", g.eco_qos_background, cx, |c, v| {
                c.general.eco_qos_background = v;
            }),
        ))
        .child(kv_row("检测到的显卡驱动", app.gpu_vendor_label.clone(), Some(colors::info())))
        .child(setting_row(
            "非侵入显卡驱动限帧",
            format!("当前状态：{} · 退出 EXBuddy 时自动还原原始驱动设置。", app.frame_cap_status),
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .child(fps_btns)
                .child(
                    mini_primary("fps-apply", if cap_on { "还原默认" } else { "启用限帧" }).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let next = !this.config.general.frame_cap_enabled;
                            let target = this.config.general.frame_cap_fps;
                            this.mutate_config(|c| c.general.frame_cap_enabled = next);
                            this.emit_command(UiCommand::ApplyFrameCap {
                                enabled: next,
                                fps: target,
                            });
                            cx.notify();
                        }),
                    ),
                ),
        ));

    let mut telemetry_card = section(
        "在线 EVE 客户端实时负载（CPU / 内存 / GPU）",
        Some(format!("{} 个进程", app.perf_metrics.len()).into()),
    );
    if app.perf_metrics.is_empty() {
        telemetry_card = telemetry_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("当前无在线 EVE 客户端；启动后自动每秒采样。"),
        );
    } else {
        for m in &app.perf_metrics {
            let char_name = app
                .live_assignments
                .iter()
                .find(|a| a.client.pid == m.pid)
                .and_then(|a| a.client.character_name.clone())
                .unwrap_or_else(|| format!("PID {}", m.pid));
            let gpu_str = m
                .gpu_percent
                .map(|g| format!("{g:.1}%"))
                .unwrap_or_else(|| "N/A".to_owned());
            telemetry_card = telemetry_card.child(kv_row(
                format!("{char_name} (PID {})", m.pid),
                format!("CPU {:.1}% · 内存 {:.0} MB · GPU {gpu_str}", m.cpu_percent, m.memory_mb),
                Some(colors::fg()),
            ));
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "性能与控音",
            "纯公开 Windows / 显卡驱动 API，零注入、退出自动还原。",
            Option::<gpui::Div>::None,
        ))
        .child(audio_card)
        .child(perf_card)
        .child(telemetry_card)
}

/// 3. 实时 DPS 曲线浮窗页（独立模块）。
pub fn render_dps_graph(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let dps = &app.config.general.dps_overlay;
    let mut win_btns = div().flex().flex_row().flex_none().gap(px(3.));
    for secs in [5u32, 10, 20, 30, 60] {
        win_btns = win_btns.child(
            choice_button(
                gpui::SharedString::from(format!("dps-win-{secs}")),
                format!("{secs}s"),
                dps.avg_window_secs == secs,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| c.general.dps_overlay.avg_window_secs = secs);
                cx.notify();
            })),
        );
    }
    let mut span_btns = div().flex().flex_row().flex_none().gap(px(3.));
    for (secs, label) in [(60u32, "60s"), (180, "3m"), (300, "5m")] {
        span_btns = span_btns.child(
            choice_button(
                gpui::SharedString::from(format!("dps-span-{secs}")),
                label,
                dps.graph_span_secs == secs,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| c.general.dps_overlay.graph_span_secs = secs);
                cx.notify();
            })),
        );
    }

    let dps_card = section(
        "悬浮曲线窗控制",
        Some(if dps.enabled { "显示中" } else { "已隐藏" }.into()),
    )
    .child(setting_row(
        "独立原生 Win32 DPS 曲线浮窗",
        "类 PyEveLiveDPS 极低占用设计（零额外 GPU SwapChain，空闲不重绘）。",
        div()
            .flex()
            .flex_row()
            .gap(px(3.))
            .child(
                mini_primary(
                    "dps-toggle-win",
                    if dps.enabled { "隐藏浮窗" } else { "打开浮窗" },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.emit_command(UiCommand::ToggleDpsOverlay);
                    cx.notify();
                })),
            )
            .child(mini("dps-demo", "演示波形").on_click(cx.listener(|this, _, _, cx| {
                this.emit_command(UiCommand::DemoDpsBurst);
                cx.notify();
            })))
            .child(mini("dps-reset", "清空统计").on_click(cx.listener(|this, _, _, cx| {
                this.emit_command(UiCommand::ResetDpsStats);
                cx.notify();
            }))),
    ))
    .child(setting_row("滑动平滑窗口", "越短响应越快，越长曲线越平滑。", win_btns))
    .child(setting_row("时间轴跨度", "固定 300s 环形缓冲区（单角色约 16 KB）。", span_btns))
    .child(setting_row(
        "紧凑模式（单行数值 + 迷你曲线）",
        "适合贴在屏幕边缘或总览旁。",
        bool_toggle_pair("dps-compact", dps.compact_mode, cx, |c, v| {
            c.general.dps_overlay.compact_mode = v;
        }),
    ))
    .child(setting_row(
        "叠加远程维修曲线（HPS 收 / 出）",
        "蓝色代表被修，金色代表修他人（支持护盾 / 装甲 / 结构）。",
        bool_toggle_pair("dps-rep", dps.show_repairs, cx, |c, v| {
            c.general.dps_overlay.show_repairs = v;
        }),
    ))
    .child(setting_row(
        "叠加吸电 / 毁电 / 传电曲线（GJ/s）",
        "紫色代表电容正流入与受压速率。",
        bool_toggle_pair("dps-cap", dps.show_cap, cx, |c, v| {
            c.general.dps_overlay.show_cap = v;
        }),
    ))
    .child(setting_row(
        "角色缩略图 DPS 叠加模式",
        "战斗时在对应账号槽位 DWM 缩略图底部显示实时 OUT / IN 数字或 45 秒双色迷你波形（脱战 0 绘制开销）。",
        {
            let cur_mode = dps.effective_thumbnail_dps_mode();
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(3.))
                .child(
                    choice_button("dps-thumb-off", "关闭", cur_mode == ThumbnailDpsMode::Off)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mutate_config(|c| {
                                c.general.dps_overlay.set_thumbnail_dps_mode(ThumbnailDpsMode::Off);
                            });
                            cx.notify();
                        })),
                )
                .child(
                    choice_button("dps-thumb-num", "数字角标", cur_mode == ThumbnailDpsMode::Numeric)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mutate_config(|c| {
                                c.general.dps_overlay.set_thumbnail_dps_mode(ThumbnailDpsMode::Numeric);
                            });
                            cx.notify();
                        })),
                )
                .child(
                    choice_button(
                        "dps-thumb-spark",
                        "迷你曲线 + 数字",
                        cur_mode == ThumbnailDpsMode::Sparkline,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mutate_config(|c| {
                            c.general.dps_overlay.set_thumbnail_dps_mode(ThumbnailDpsMode::Sparkline);
                        });
                        cx.notify();
                    })),
                )
        },
    ))
    .child(setting_row(
        "挂载在预设功能窗槽位",
        "DPS 曲线作为预设第 4 格「功能窗」参与 2×2 网格拼接、缩放与磁吸，后续可扩展其他模块。",
        mini("dps-snap-to-slot", "归位到功能槽").on_click(cx.listener(|this, _, _, cx| {
            this.mutate_config(|c| {
                c.sync_utility_slot_to_widget();
            });
            cx.notify();
        })),
    ))
    .child(setting_row(
        "仅在 EVE 窗口前置时显示",
        "没有打开任何 EVE 客户端时自动隐藏；开启后仅在 EVE 位于前台时显示（点「演示波形」可临时预览 30 秒）。",
        bool_toggle_pair("dps-only-eve-fg", dps.hide_when_eve_not_frontmost, cx, |c, v| {
            c.general.dps_overlay.hide_when_eve_not_frontmost = v;
        }),
    ))
    .child(setting_row(
        "锁定浮窗位置与尺寸",
        "防止团战时误拖。",
        bool_toggle_pair("dps-lock", dps.lock_position, cx, |c, v| {
            c.general.dps_overlay.lock_position = v;
        }),
    ));

    let guide_card = section("交互说明", None)
        .child(kv_row("移动 / 缩放", "右键按住浮窗拖动移动；右键拖动右下角 14px 缩放尺寸", None))
        .child(kv_row("快捷菜单", "右键短点浮窗可切换「全部汇总 / 单角色」、窗口、跨度与曲线开关", None))
        .child(kv_row("语言兼容", "输出/承伤依据全局颜色标签解析，中/英/日/俄等全语言客户端通用，无需导入总览", Some(colors::ok())));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "实时 DPS 曲线",
            "按秒统计输出 DPS、承伤 DPS、远程维修 HPS 与吸电/毁电 GJ/s。",
            Some(status_tag(
                if dps.enabled { "浮窗已开启" } else { "已隐藏" },
                if dps.enabled { colors::ok() } else { colors::dim() },
            )),
        ))
        .child(dps_card)
        .child(guide_card)
}

/// 4. 自动快照备份与一键回滚卡片（供「EVE 配置工作台」第 4 页直接复用）。
pub fn render_backup_snapshots_card(
    app: &ExBuddyApp,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let mut backup_card = section(
        "历史快照与一键回滚",
        Some(format!("{} 份快照", app.backup_snapshots.len()).into()),
    );
    if app.backup_snapshots.is_empty() {
        backup_card = backup_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("每次执行下发前会自动生成回滚快照；如需撤销，随时在此一键还原。"),
        );
    } else {
        let default_target_dir = app
            .settings_catalog
            .first()
            .and_then(|s| s.profiles.first())
            .map(|p| p.path.clone());
        for snap in app.backup_snapshots.iter().take(8) {
            let snap_dir = snap.path.clone();
            let tgt_dir = default_target_dir.clone();
            backup_card = backup_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .py(px(2.))
                    .border_b_1()
                    .border_color(colors::line())
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::fg())
                            .child(format!(
                                "{} · {} ({} 文件)",
                                snap.created_at, snap.label, snap.file_count
                            )),
                    )
                    .child(
                        mini(
                            gpui::SharedString::from(format!("restore-{}", snap.name)),
                            "回滚",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(target_profile_dir) = tgt_dir.clone() {
                                this.emit_command(UiCommand::RestoreSnapshot {
                                    snapshot_dir: snap_dir.clone(),
                                    target_profile_dir,
                                });
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
    }
    backup_card
}

/// 5. 频道互通与一键复制页（默认全部公共频道自动采集与互通；一键复制频道名给小号加入，加密频道可备忘密码）。
pub fn render_channels(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    use std::collections::BTreeSet;

    // 汇总所有已知角色名（全局账号归组 + ESI 解析角色名 + 日志里出现过的监听者）
    let mut known_chars: Vec<String> = Vec::new();
    let mut push_char = |name: &str| {
        let clean = name.trim();
        if !clean.is_empty() && !known_chars.iter().any(|c| c.eq_ignore_ascii_case(clean)) {
            known_chars.push(clean.to_owned());
        }
    };
    for acc in &app.config.general.eve_accounts {
        for c in &acc.characters {
            push_char(c);
        }
    }
    for srv in &app.settings_catalog {
        for prof in &srv.profiles {
            for entry in &prof.char_dats {
                if let Some(ref name) = entry.display_name {
                    push_char(name);
                }
            }
        }
    }
    for sc in &app.scanned_channels {
        for c in &sc.joined_characters {
            push_char(c);
        }
    }
    known_chars.sort_by_key(|s| s.to_ascii_lowercase());

    // 合并自定义频道视图：扫描历史日志 + 实时发现 + 手动密码本条目（排除 builtin-*）
    struct UnifiedChannelRow {
        key: String,
        name: String,
        joined: Vec<String>,
        last_seen: String,
        saved_entry_id: Option<String>,
        password: Option<String>,
        note: String,
        from_logs: bool,
    }

    let mut rows: Vec<UnifiedChannelRow> = Vec::new();
    let mut system_names: BTreeSet<String> = BTreeSet::new();

    for sc in &app.scanned_channels {
        if !sc.is_custom {
            system_names.insert(sc.channel_name.clone());
            continue;
        }
        let key = sc.channel_name.to_ascii_lowercase();
        if !rows.iter().any(|r| r.key == key) {
            rows.push(UnifiedChannelRow {
                key,
                name: sc.channel_name.clone(),
                joined: sc.joined_characters.clone(),
                last_seen: sc.last_seen.clone(),
                saved_entry_id: None,
                password: None,
                note: String::new(),
                from_logs: true,
            });
        }
    }
    for d in &app.discovered_channels {
        if exbuddy_logs::is_system_channel_id(&d.channel_id) {
            system_names.insert(d.channel_name.clone());
            continue;
        }
        let key = d.channel_name.to_ascii_lowercase();
        if !rows.iter().any(|r| r.key == key) {
            rows.push(UnifiedChannelRow {
                key,
                name: d.channel_name.clone(),
                joined: Vec::new(),
                last_seen: "刚刚".to_owned(),
                saved_entry_id: None,
                password: None,
                note: String::new(),
                from_logs: true,
            });
        }
    }
    for ch in &app.config.general.channels {
        if ch.id.starts_with("builtin-") {
            continue;
        }
        let key = ch.name.to_ascii_lowercase();
        let pwd = ch.password.clone().filter(|p| !p.trim().is_empty());
        if let Some(existing) = rows.iter_mut().find(|r| r.key == key) {
            existing.saved_entry_id = Some(ch.id.clone());
            existing.password = pwd;
            existing.note = ch.note.clone();
        } else {
            rows.push(UnifiedChannelRow {
                key,
                name: ch.name.clone(),
                joined: Vec::new(),
                last_seen: String::new(),
                saved_entry_id: Some(ch.id.clone()),
                password: pwd,
                note: ch.note.clone(),
                from_logs: false,
            });
        }
    }

    let all_copy_text = rows
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let custom_total = rows.len();

    let mut list_card = section(
        "已自动识别的自定义频道（给小号一键复制加入）",
        Some(format!("{custom_total} 个自定义频道").into()),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(colors::dim())
                    .child("点「复制频道名」后切到小号游戏里粘贴即可进房；下方会对比显示哪些号还没进。"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .child(mini("ch-rescan", "重新扫描日志").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.refresh_scanned_channels();
                            cx.notify();
                        },
                    )))
                    .when(!all_copy_text.is_empty(), |el| {
                        el.child(
                            mini_primary("ch-copy-all", "复制全部频道名").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let _ = exbuddy_win32::clipboard::set_clipboard_text(
                                        &all_copy_text,
                                    );
                                    this.status_notice = Some((
                                        format!("已复制全部 {custom_total} 个自定义频道名"),
                                        false,
                                    ));
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            ),
    );

    if rows.is_empty() {
        list_card = list_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("暂未在 Chatlogs 中识别到自定义频道；进游戏打开任意自建频道后点「重新扫描日志」即可自动出现。"),
        );
    } else {
        for r in rows {
            let missing_chars: Vec<String> = known_chars
                .iter()
                .filter(|c| !r.joined.iter().any(|j| j.eq_ignore_ascii_case(c)))
                .cloned()
                .collect();
            let joined_text = if r.joined.is_empty() {
                "日志暂无记录".to_owned()
            } else {
                format!("已加: {}", r.joined.join(", "))
            };
            let missing_text = if missing_chars.is_empty() || known_chars.is_empty() {
                None
            } else if missing_chars.len() > 6 {
                Some(format!(
                    "未加: {} 等 {} 人",
                    missing_chars[..6].join(", "),
                    missing_chars.len()
                ))
            } else {
                Some(format!("未加: {}", missing_chars.join(", ")))
            };

            let name_for_copy = r.name.clone();
            let name_for_copy_notice = r.name.clone();
            let name_for_pwd = r.name.clone();
            let row_key = r.key.clone();
            let saved_id_clr = r.saved_entry_id.clone();
            let saved_id_del = r.saved_entry_id.clone();

            let mut actions = div().flex().flex_row().flex_none().gap(px(3.)).child(
                mini_primary(
                    gpui::SharedString::from(format!("ch-cpname-{row_key}")),
                    "复制频道名",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = exbuddy_win32::clipboard::set_clipboard_text(&name_for_copy);
                    this.status_notice = Some((
                        format!("已复制频道名「{name_for_copy_notice}」，切到游戏里粘贴即可加入"),
                        false,
                    ));
                    cx.notify();
                })),
            );

            if let Some(pwd) = r.password.clone() {
                let name_pwd_notice = r.name.clone();
                actions = actions
                    .child(
                        mini(
                            gpui::SharedString::from(format!("ch-cppwd-{row_key}")),
                            "复制密码",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = exbuddy_win32::clipboard::set_clipboard_text(&pwd);
                            this.status_notice = Some((
                                format!("已复制「{name_pwd_notice}」的频道密码"),
                                false,
                            ));
                            cx.notify();
                        })),
                    )
                    .when(saved_id_clr.is_some(), |el| {
                        let cid = saved_id_clr.unwrap_or_default();
                        el.child(
                            mini(
                                gpui::SharedString::from(format!("ch-clrpwd-{row_key}")),
                                "清密码",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id_c = cid.clone();
                                this.mutate_config(|c| {
                                    if let Some(x) =
                                        c.general.channels.iter_mut().find(|x| x.id == id_c)
                                    {
                                        x.password = None;
                                    }
                                });
                                cx.notify();
                            })),
                        )
                    });
            } else {
                actions = actions.child(
                    mini(
                        gpui::SharedString::from(format!("ch-setpwd-{row_key}")),
                        "存密码",
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.prefill_channel_form(&name_for_pwd, window, cx);
                        cx.notify();
                    })),
                );
            }

            if !r.from_logs
                && let Some(cid) = saved_id_del
            {
                actions = actions.child(
                    mini(
                        gpui::SharedString::from(format!("ch-del-{row_key}")),
                        "删除",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id_c = cid.clone();
                        this.mutate_config(|c| {
                            c.general.channels.retain(|x| x.id != id_c);
                        });
                        cx.notify();
                    })),
                );
            }

            let meta_line = if r.last_seen.is_empty() {
                r.note.clone()
            } else if r.note.is_empty() {
                format!("最近活跃 {}", r.last_seen)
            } else {
                format!("{} · 最近活跃 {}", r.note, r.last_seen)
            };

            list_card = list_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(colors::line())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(colors::fg())
                                            .child(r.name.clone()),
                                    )
                                    .when(r.password.is_some(), |el| {
                                        el.child(status_tag("已存密码", colors::accent2()))
                                    })
                                    .when(!meta_line.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(colors::dim())
                                                .child(meta_line),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .text_size(px(10.5))
                                    .child(
                                        div()
                                            .text_color(if r.joined.is_empty() {
                                                colors::dim()
                                            } else {
                                                colors::ok()
                                            })
                                            .child(joined_text),
                                    )
                                    .when_some(missing_text, |el, txt| {
                                        el.child(div().text_color(colors::muted()).child(format!("· {txt}")))
                                    }),
                            ),
                    )
                    .child(actions),
            );
        }
    }

    let sys_summary = if system_names.is_empty() {
        "系统自带频道（本地 / 军团 / 舰队 / 联盟 / 入侵）：游戏自动加入，已默认全部采集与跨号互通，无需手动管理。".to_owned()
    } else {
        format!(
            "系统自带频道（{}）：已默认全部采集与跨号互通（私聊严格排除），无需手动加入清单。",
            system_names.into_iter().collect::<Vec<_>>().join(" / ")
        )
    };
    list_card = list_card.child(
        div()
            .pt(px(4.))
            .text_size(px(10.5))
            .text_color(colors::dim())
            .child(sys_summary),
    );

    let pwd_card = section("频道密码本 / 手动补充频道（选填）", None)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().child(Input::new(&app.ch_name_input)))
                .child(div().flex_1().min_w_0().child(Input::new(&app.ch_pass_input)))
                .child(div().flex_1().min_w_0().child(Input::new(&app.ch_note_input)))
                .child(
                    mini_primary("ch-add-btn", "保存").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.add_custom_channel(window, cx);
                            cx.notify();
                        },
                    )),
                ),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(colors::dim())
                .child("只有带密码的加密频道才需要在这里记密码（直存 config.json）；普通公开频道直接点上方「复制频道名」即可。"),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "频道互通与一键复制",
            "默认自动采集并跨号互通全部公共频道（私聊自动排除）；自动识别各角色已进频道，一键复制给小号加入。",
            Some(status_tag("全部公共频道默认互通", colors::ok())),
        ))
        .child(list_card)
        .child(pwd_card)
}

/// 6. 统一日志采集与 SDE 词库页。
pub fn render_logs_sde(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let paths = &app.data_paths;
    let unified_dir = paths.unified_dir();

    let out_card = section("统一标准化落盘目录（实时写入中）", Some("UTF-8 JSONL".into()))
        .child(kv_row(
            "实时聊天总流",
            paths.unified_chat_dir().join("latest.jsonl").display().to_string(),
            None,
        ))
        .child(kv_row(
            "按频道归档目录",
            paths.unified_chat_channels_dir().display().to_string(),
            None,
        ))
        .child(kv_row(
            "实时战斗总流",
            paths.unified_combat_dir().join("latest.jsonl").display().to_string(),
            None,
        ))
        .child(kv_row(
            "战斗会话导出目录",
            paths.unified_combat_sessions_dir().display().to_string(),
            None,
        ))
        .child(
            div()
                .pt(px(2.))
                .flex()
                .flex_row()
                .gap(px(4.))
                .child(
                    mini("logs-open-unified", "打开 unified/ 目录").on_click(move |_, _, _| {
                        exbuddy_win32::shell::open_folder_in_explorer(&unified_dir);
                    }),
                )
                .child(
                    mini("logs-test-alert", "测试受击闪烁").on_click(cx.listener(|this, _, _, cx| {
                        this.emit_command(UiCommand::TriggerTestAlert);
                        cx.notify();
                    })),
                ),
        );

    let mut combat_card = section(
        "实时战斗日志预览（Gamelogs）",
        Some(format!("{} 条", app.recent_combat.len()).into()),
    );
    if app.recent_combat.is_empty() {
        combat_card = combat_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("等待游戏写入战斗事件（承伤 / 输出 / 未命中 / 远程维修 / 电子战 / 跳星系）…"),
        );
    } else {
        for ev in app.recent_combat.iter().rev().take(8) {
            combat_card = combat_card.child(kv_row(
                format!("[{}] {}", ev.character, ev.timestamp_utc),
                ev.raw_text.clone(),
                None,
            ));
        }
    }

    let mut chat_card = section(
        "实时公共聊天预览（已排除私聊 · 含 SDE 术语标注）",
        Some(format!("{} 条", app.recent_chat.len()).into()),
    );
    if app.recent_chat.is_empty() {
        chat_card = chat_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("等待游戏写入公共频道聊天记录…"),
        );
    } else {
        for msg in app.recent_chat.iter().rev().take(8) {
            let terms = if msg.sde_terms.is_empty() {
                String::new()
            } else {
                let list: Vec<String> = msg
                    .sde_terms
                    .iter()
                    .map(|t| format!("{}={}", t.zh, t.en))
                    .collect();
                format!(" [SDE: {}]", list.join(", "))
            };
            chat_card = chat_card.child(kv_row(
                format!("[{}] {}", msg.channel_name, msg.speaker),
                format!("{}{terms}", msg.text),
                None,
            ));
        }
    }

    let glossary_count = exbuddy_logs::built_in_glossary().len();
    let sde_card = section(
        "内置轻量 SDE 静态词库",
        Some(format!("{glossary_count} 词条").into()),
    )
    .child(kv_row(
        "覆盖范围",
        "五大贸易枢纽 / 高频星域 / 常用舰船 / 诱导·蹲门·反跳·泡泡等战术行话",
        Some(colors::ok()),
    ))
    .child(kv_row(
        "自定义词库扩展路径",
        paths.root().join("sde-glossary-custom.json").display().to_string(),
        None,
    ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "日志与词库",
            "多编码增量采集、跨号去重落盘、轻量受击提醒与 SDE 上下文注入。",
            Some(status_tag("采集运行中", colors::ok())),
        ))
        .child(out_card)
        .child(combat_card)
        .child(chat_card)
        .child(sde_card)
}

/// 7. MCP 双向中转枢纽页。
pub fn render_mcp_bridge(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let g = &app.config.general;
    let port = g.mcp_port;
    let allow_write = g.mcp_allow_agent_write_settings;
    let token_copy = g.mcp_token.clone();
    let mcp_url = format!("http://127.0.0.1:{port}/mcp");
    let ws_url = format!("ws://127.0.0.1:{port}/ws");
    let mcp_url_copy = mcp_url.clone();
    let ws_url_copy = ws_url.clone();

    let guard_card = section("本地安全与权限护栏", Some(format!("127.0.0.1:{port}").into()))
        .child(setting_row(
            "启用本地 MCP 中转服务",
            "默认仅绑定回环地址 127.0.0.1，搭配 Bearer Token 鉴权。",
            bool_toggle_pair("mcp-enable", g.mcp_enabled, cx, |c, v| {
                c.general.mcp_enabled = v;
            }),
        ))
        .child(setting_row(
            "允许外部 Agent 修改 EVE 预设 / .dat 设置",
            "高权限写操作总开关。开启后每次修改仍会先自动备份并受进程锁保护。",
            bool_toggle_pair("mcp-write", allow_write, cx, |c, v| {
                c.general.mcp_allow_agent_write_settings = v;
            }),
        ))
        .child(setting_row(
            "允许外部 Agent 请求切换窗口焦点",
            "仅执行合规前景焦点切换，绝不模拟键盘或鼠标输入。",
            bool_toggle_pair("mcp-switch", g.mcp_allow_agent_switch_window, cx, |c, v| {
                c.general.mcp_allow_agent_switch_window = v;
            }),
        ));

    let api_card = section(
        "已上线接入端点与调试工具",
        Some(format!("{} WS 在线", app.ws_client_count).into()),
    )
    .child(kv_row("Streamable HTTP MCP", mcp_url, Some(colors::info())))
    .child(kv_row("本地 WebSocket 事件流", ws_url, Some(colors::info())))
    .child(kv_row(
        "Bearer Token（已脱敏）",
        format!("{}…", &g.mcp_token[..g.mcp_token.len().min(8)]),
        Some(colors::muted()),
    ))
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.))
            .pt(px(4.))
            .child(mini("mcp-copy-url", "复制 MCP URL").on_click(move |_, _, _| {
                let _ = exbuddy_win32::clipboard::set_clipboard_text(&mcp_url_copy);
            }))
            .child(mini("mcp-copy-ws", "复制 WS URL").on_click(move |_, _, _| {
                let _ = exbuddy_win32::clipboard::set_clipboard_text(&ws_url_copy);
            }))
            .child(mini("mcp-copy-tok", "复制 Token").on_click(move |_, _, _| {
                let _ = exbuddy_win32::clipboard::set_clipboard_text(&token_copy);
            }))
            .child(
                mini_primary("mcp-toggle-ov", "打开/隐藏通用浮窗").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.emit_command(UiCommand::ToggleOverlay);
                        cx.notify();
                    },
                )),
            )
            .child(mini("mcp-push-test", "推送测试卡片到浮窗").on_click(cx.listener(
                |this, _, _, cx| {
                    this.emit_command(UiCommand::PushTestOverlay);
                    cx.notify();
                },
            )))
            .child(mini("mcp-alert-test", "触发测试闪烁").on_click(cx.listener(
                |this, _, _, cx| {
                    this.emit_command(UiCommand::TriggerTestAlert);
                    cx.notify();
                },
            ))),
    );

    let tools_card = section("已注册 MCP 工具（26 个 · 全功能覆盖）", None)
        .child(kv_row("状态与拓扑", "list_clients / get_screen_topology", None))
        .child(kv_row(
            "EVE 配置工作台",
            "get_eve_studio_document / apply_eve_studio_document / restore_eve_backup",
            Some(colors::accent2()),
        ))
        .child(kv_row(
            "独立 EVE 方案库",
            "list_eve_profiles / save_eve_profile / delete_eve_profile",
            Some(colors::accent2()),
        ))
        .child(kv_row(
            "总览工坊与词典",
            "list_overview_assets / update_eve_overview",
            Some(colors::accent2()),
        ))
        .child(kv_row(
            "底层 .dat 工具",
            "list_eve_settings / inspect_eve_dat / sync_eve_dat / patch_eve_dat_layout",
            None,
        ))
        .child(kv_row(
            "日志、DPS 与频道",
            "get_recent_combat_events / get_combat_dps_series / get_recent_chat_messages / list_chat_channels",
            None,
        ))
        .child(kv_row(
            "槽位、账号与运行设置",
            "list_presets / upsert_linked_preset / get_app_config / update_app_settings / switch_client",
            None,
        ))
        .child(kv_row(
            "反向推送",
            "push_overlay_item / trigger_thumbnail_alert / stage_reply_clipboard",
            None,
        ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "MCP 中转枢纽",
            "连接 AI Agent / Web 端与 EVE 多开客户端的双向本地网关。",
            Some(status_tag(
                if app.mcp_listening_addr.is_some() {
                    "监听运行中"
                } else {
                    "未启动"
                },
                if app.mcp_listening_addr.is_some() {
                    colors::ok()
                } else {
                    colors::warn()
                },
            )),
        ))
        .child(guard_card)
        .child(api_card)
        .child(tools_card)
}

/// 8. 通用设置与外观区块（合并展示于「环境与系统」页下方）。
pub fn render_general_sections(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let current_theme = app.config.general.theme;
    let data_root = app.data_paths.root().to_path_buf();
    let cfg_file = app.config_store.path().display().to_string();

    let mut theme_btns = div().flex().flex_row().flex_none().gap(px(3.));
    for (pref, label) in [
        (ThemePreference::Dark, "暗金 (EXFA)"),
        (ThemePreference::System, "跟随系统"),
        (ThemePreference::Light, "浅色"),
    ] {
        let active = current_theme == pref;
        theme_btns = theme_btns.child(
            choice_button(
                gpui::SharedString::from(format!("theme-btn-{pref:?}")),
                label,
                active,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.mutate_config(|c| c.general.theme = pref);
                crate::theme::apply_theme_preference(pref, Some(window), cx);
                cx.notify();
            })),
        );
    }

    let appearance_card = section("外观与字体", Some("EXFA 风格".into()))
        .child(setting_row(
            "界面主题",
            "默认采用与 EXFA 一致的暗金战术色板（#0b0807 / #d9a640）。",
            theme_btns,
        ))
        .child(kv_row(
            "中文回退字体栈",
            "Microsoft YaHei UI → Microsoft YaHei → Noto Sans SC",
            Some(colors::ok()),
        ))
        .child(kv_row("等宽字体", cx.theme_mono_font_label(), None));

    let data_card = section("配置与数据位置", None)
        .child(kv_row("主配置文件", cfg_file, None))
        .child(kv_row("数据根目录", data_root.display().to_string(), None))
        .child(
            div().pt(px(2.)).child(
                mini("general-open-data", "打开配置目录").on_click(move |_, _, _| {
                    exbuddy_win32::shell::open_folder_in_explorer(&data_root);
                }),
            ),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(appearance_card)
        .child(data_card)
}

/// 9. 关于 EXBuddy 页面（版本、自动更新与镜像、EX-CT 仓库、合规声明、技术栈与参考致谢）。
pub fn render_about(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    const REPO_URL: &str = "https://github.com/EX-CT/EXBuddy";
    const ORG_URL: &str = "https://github.com/EX-CT";
    const DEV_GITHUB_URL: &str = "https://github.com/elwina";
    const DEV_EVE_NAME: &str = "Vardal";
    let data_root = app.data_paths.root().to_path_buf();
    let logs_dir = app.data_paths.logs_dir();
    let info_text = format!(
        "EXBuddy v{VERSION} (Windows x64 / Rust + GPUI)\nDeveloper: elwina ({DEV_GITHUB_URL})\nIn-game: {DEV_EVE_NAME}\nOrg: EX-CT ({ORG_URL})\nRepo: {REPO_URL}\nLicense: GPL-3.0-or-later\nUpdate Mirror: {}\nData: {}",
        app.config.general.update.mirror_base_url,
        data_root.display()
    );

    let hero_card = section("EXBuddy · EVE Online 多开套件", Some(format!("v{VERSION}").into()))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .py(px(4.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(crate::components::brand_lockup())
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(colors::muted())
                                .child("纯净重写的 Windows 原生 EVE Online 多开管家、可视化配置工作台、实时 DPS 浮窗与本地 MCP 中转枢纽。"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(status_tag("EX-CT", colors::accent2()))
                        .child(status_tag("GPL-3.0", colors::ok()))
                        .child(status_tag("零 WebView", colors::info())),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .pt(px(2.))
                .child(mini_primary("about-open-repo", "打开仓库主页").on_click(cx.listener(
                    |this, _, _, _| {
                        this.emit_command(UiCommand::OpenExternalUrl(REPO_URL.to_owned()));
                    },
                )))
                .child(mini("about-copy-repo", "复制仓库地址").on_click(cx.listener(
                    |this, _, _, cx| {
                        let _ = exbuddy_win32::clipboard::set_clipboard_text(REPO_URL);
                        this.status_notice = Some((format!("已复制 {REPO_URL}"), false));
                        cx.notify();
                    },
                )))
                .child(mini("about-copy-info", "复制版本信息").on_click(cx.listener(
                    move |this, _, _, cx| {
                        let _ = exbuddy_win32::clipboard::set_clipboard_text(&info_text);
                        this.status_notice = Some(("已复制版本与环境信息".to_owned(), false));
                        cx.notify();
                    },
                )))
                .child(mini("about-open-logs", "打开运行日志").on_click(move |_, _, _| {
                    exbuddy_win32::shell::open_folder_in_explorer(&logs_dir);
                }))
                .child(mini("about-open-data", "打开数据目录").on_click(move |_, _, _| {
                    exbuddy_win32::shell::open_folder_in_explorer(&data_root);
                })),
        );

    let upd_cfg = &app.config.general.update;
    let upd_status = &app.update_status;
    let is_busy = upd_status.is_busy();
    let mirror_display = if upd_cfg.mirror_base_url.trim().is_empty() {
        "（未配置，仅直连 GitHub 官方源）".to_owned()
    } else {
        upd_cfg.mirror_base_url.clone()
    };
    let is_default_mirror = upd_cfg.mirror_base_url.trim() == exbuddy_core::DEFAULT_UPDATE_MIRROR_URL;

    let (status_label, status_color, status_detail): (String, _, Option<String>) = match upd_status {
        exbuddy_core::UpdateStatus::Idle => (
            "未检查".to_owned(),
            colors::muted(),
            Some("启动后将自动静默检查一次；也可点击下方按钮手动检查。".to_owned()),
        ),
        exbuddy_core::UpdateStatus::Checking => (
            "正在检查…".to_owned(),
            colors::info(),
            Some("正在请求更新镜像与 Release 元数据…".to_owned()),
        ),
        exbuddy_core::UpdateStatus::UpToDate { checked_at, source } => (
            "已是最新版".to_owned(),
            colors::ok(),
            Some(format!("当前 v{VERSION} 已是最新（{checked_at} · {source}）")),
        ),
        exbuddy_core::UpdateStatus::NoReleaseYet { checked_at, source } => (
            "暂无正式版".to_owned(),
            colors::muted(),
            Some(format!("远端尚未发布 GitHub Release（{checked_at} · {source}）")),
        ),
        exbuddy_core::UpdateStatus::Available {
            release,
            checked_at,
        } => {
            let size_mb = release.exe_size as f64 / (1024.0 * 1024.0);
            let src_label = if release.source == "cloudflare-mirror" {
                "Cloudflare 镜像"
            } else {
                "GitHub 官方"
            };
            (
                format!("发现 {}", release.tag),
                colors::accent2(),
                Some(format!(
                    "{} · {:.1} MB · {src_label}（检查于 {checked_at}）",
                    release.name, size_mb
                )),
            )
        }
        exbuddy_core::UpdateStatus::Downloading {
            tag,
            downloaded_bytes,
            total_bytes,
        } => {
            let dl_mb = *downloaded_bytes as f64 / (1024.0 * 1024.0);
            if *total_bytes > 0 {
                let pct = ((*downloaded_bytes as f64 / *total_bytes as f64) * 100.0).min(100.0);
                let tot_mb = *total_bytes as f64 / (1024.0 * 1024.0);
                (
                    format!("下载中 {pct:.0}%"),
                    colors::info(),
                    Some(format!("{tag}：{dl_mb:.1} / {tot_mb:.1} MB（下载完成后自动校验 SHA-256）")),
                )
            } else {
                (
                    "下载中…".to_owned(),
                    colors::info(),
                    Some(format!("{tag}：已下载 {dl_mb:.1} MB")),
                )
            }
        }
        exbuddy_core::UpdateStatus::Verifying { tag } => (
            "校验哈希…".to_owned(),
            colors::accent2(),
            Some(format!("正在对 {tag} 执行 SHA-256 完整性强校验…")),
        ),
        exbuddy_core::UpdateStatus::Applying { tag } => (
            "正在重启…".to_owned(),
            colors::accent2(),
            Some(format!("已通过校验，正在原子替换 {tag} 并拉起新版本…")),
        ),
        exbuddy_core::UpdateStatus::Error(err) => (
            "检查/更新失败".to_owned(),
            colors::bad(),
            Some(err.clone()),
        ),
    };

    let available_release = match upd_status {
        exbuddy_core::UpdateStatus::Available { release, .. } => Some(release.as_ref().clone()),
        _ => None,
    };

    let mut update_card = section("自动更新与 Cloudflare 镜像", Some(status_label.clone().into()))
        .child(kv_row("当前版本", format!("v{VERSION}"), Some(colors::fg())))
        .child(kv_row("更新状态", status_label, Some(status_color)))
        .child(kv_row("加速镜像", mirror_display, Some(colors::info())))
        .when_some(status_detail, |el, detail| {
            el.child(
                div()
                    .text_size(px(11.))
                    .text_color(colors::muted())
                    .child(detail),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .pt(px(2.))
                .child(
                    mini("about-upd-check", if is_busy { "处理中…" } else { "检查更新" }).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !this.update_status.is_busy() {
                                this.emit_command(UiCommand::CheckForUpdates);
                                cx.notify();
                            }
                        }),
                    ),
                )
                .when_some(available_release.clone(), |el, rel| {
                    let rel_dl = rel.clone();
                    let rel_url = rel.html_url.clone();
                    el.child(
                        mini_primary("about-upd-install", "立即下载并更新").on_click(cx.listener(
                            move |this, _, _, cx| {
                                if !this.update_status.is_busy() {
                                    this.emit_command(UiCommand::StartUpdateDownload(rel_dl.clone()));
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .when(!rel_url.is_empty(), |el2| {
                        el2.child(mini("about-upd-notes-link", "查看发布说明").on_click(
                            cx.listener(move |this, _, _, _| {
                                this.emit_command(UiCommand::OpenExternalUrl(rel_url.clone()));
                            }),
                        ))
                    })
                })
                .child(mini("about-upd-releases", "打开发布页").on_click(cx.listener(
                    |this, _, _, _| {
                        this.emit_command(UiCommand::OpenExternalUrl(
                            exbuddy_core::GITHUB_RELEASES_PAGE.to_owned(),
                        ));
                    },
                )))
                .child(
                    choice_button(
                        "about-upd-auto",
                        "启动静默检查",
                        upd_cfg.auto_check_on_startup,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mutate_config(|c| {
                            c.general.update.auto_check_on_startup =
                                !c.general.update.auto_check_on_startup;
                        });
                        cx.notify();
                    })),
                )
                .child(
                    choice_button(
                        "about-upd-fallback",
                        "失败回退 GitHub",
                        upd_cfg.fallback_to_github,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mutate_config(|c| {
                            c.general.update.fallback_to_github =
                                !c.general.update.fallback_to_github;
                        });
                        cx.notify();
                    })),
                )
                .when(!is_default_mirror, |el| {
                    el.child(mini("about-upd-reset-mirror", "恢复默认镜像").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mutate_config(|c| {
                                c.general.update.mirror_base_url =
                                    exbuddy_core::DEFAULT_UPDATE_MIRROR_URL.to_owned();
                            });
                            cx.notify();
                        },
                    )))
                }),
        );

    if let Some(rel) = available_release
        && !rel.notes.trim().is_empty()
    {
        update_card = update_card.child(
            div()
                .mt(px(4.))
                .p(px(6.))
                .rounded(px(2.))
                .bg(colors::bg())
                .border_1()
                .border_color(colors::line())
                .text_size(px(11.))
                .text_color(colors::muted())
                .child(rel.notes),
        );
    }

    let dev_card = section("开发者与游戏内 ISK 捐赠", Some("欢迎打赏支持".into()))
        .child(kv_row("开发者", "elwina", Some(colors::fg())))
        .child(kv_row("开发者 GitHub 主页", DEV_GITHUB_URL, Some(colors::info())))
        .child(kv_row("所属组织主页", ORG_URL, Some(colors::info())))
        .child(kv_row(
            "EVE 游戏内角色名",
            "Vardal（欢迎在游戏内搜角色名捐赠 ISK 支持持续开发！）",
            Some(colors::accent2()),
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .pt(px(2.))
                .child(mini_primary("about-copy-vardal", "复制角色名 Vardal").on_click(cx.listener(
                    |this, _, _, cx| {
                        let _ = exbuddy_win32::clipboard::set_clipboard_text(DEV_EVE_NAME);
                        this.status_notice = Some((
                            "已复制角色名 Vardal，感谢在游戏内捐赠 ISK 支持！".to_owned(),
                            false,
                        ));
                        cx.notify();
                    },
                )))
                .child(mini("about-copy-dev", "复制开发者 GitHub").on_click(cx.listener(
                    |this, _, _, cx| {
                        let _ = exbuddy_win32::clipboard::set_clipboard_text(DEV_GITHUB_URL);
                        this.status_notice = Some((format!("已复制 {DEV_GITHUB_URL}"), false));
                        cx.notify();
                    },
                )))
                .child(mini("about-copy-org", "复制 EX-CT 主页").on_click(cx.listener(
                    |this, _, _, cx| {
                        let _ = exbuddy_win32::clipboard::set_clipboard_text(ORG_URL);
                        this.status_notice = Some((format!("已复制 {ORG_URL}"), false));
                        cx.notify();
                    },
                ))),
        );

    let meta_card = section("发布与仓库信息", None)
        .child(kv_row("版本号", format!("v{VERSION}（首发预览版）"), Some(colors::accent2())))
        .child(kv_row("所属组织", "EX-CT（GitHub）", Some(colors::fg())))
        .child(kv_row("开源仓库", REPO_URL, Some(colors::info())))
        .child(kv_row("开源协议", "GPL-3.0-or-later（强传染性 Copyleft：衍生分发必须开源）", Some(colors::ok())))
        .child(kv_row("运行平台", "Windows 10 / 11 (x64 · Per-Monitor DPI v2)", None));

    let eula_card = section("EVE EULA 合规与安全声明", Some("严格进程外".into()))
        .child(kv_row("绝不注入 / 读内存", "仅调用公开 Windows DWM、IME、WASAPI、显卡驱动与文件系统接口", Some(colors::ok())))
        .child(kv_row("绝不广播输入", "每次切窗均为单次合法前台焦点切换，绝不模拟键盘/鼠标连发", Some(colors::ok())))
        .child(kv_row("配置写入安全锁", "修改 .dat / .yaml 前强制检测 EVE 已退出，自动创建回滚快照并执行 blue-marshal 回编校验", Some(colors::ok())))
        .child(kv_row("隐私与本地优先", "MCP 网关默认仅绑定 127.0.0.1 + Bearer Token，私聊日志严格排除，外部 Agent 写设置默认锁定", Some(colors::ok())));

    let stack_card = section("技术栈与开源参考致谢", None)
        .child(kv_row("核心框架", "Rust (Edition 2024) · GPUI / gpui-kit · Direct3D 11", None))
        .child(kv_row("关键组件", "blue-marshal · axum (Streamable HTTP MCP) · windows-rs · ureq · sha2", None))
        .child(kv_row("参考与致谢", "eve-o-preview · wangym5106/eve-ime-fix · PyEveLiveDPS · EVE-O Setting Manager · CCP ESI API", None));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "关于 EXBuddy",
            "版本信息、自动更新与 Cloudflare 加速镜像、EX-CT 仓库地址与开源致谢。",
            Some(status_tag(format!("v{VERSION}"), colors::accent2())),
        ))
        .child(hero_card)
        .child(update_card)
        .child(dev_card)
        .child(meta_card)
        .child(eula_card)
        .child(stack_card)
}

trait MonoFontLabel {
    fn theme_mono_font_label(&self) -> gpui::SharedString;
}

impl MonoFontLabel for Context<'_, ExBuddyApp> {
    fn theme_mono_font_label(&self) -> gpui::SharedString {
        use gpui_kit::component::ActiveTheme;
        self.theme().mono_font_family.clone()
    }
}
