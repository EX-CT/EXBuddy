//! 环境自检中心页面（EXFA 暗金战术风）。

use exbuddy_core::{CheckSeverity, EnvironmentReport, LogFolderStatus};
use gpui_kit::{Context, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div, px};

use crate::app_view::ExBuddyApp;
use crate::components::{kv_row, mini, mini_primary, page_title, section, severity_color, status_tag};
use crate::theme::colors;

fn summary_label(severity: CheckSeverity) -> &'static str {
    match severity {
        CheckSeverity::Ok => "环境健康",
        CheckSeverity::Info => "提示信息",
        CheckSeverity::Warn => "待注意项",
        CheckSeverity::Error => "关键异常",
    }
}

fn log_folder_row(
    id: &'static str,
    title: &'static str,
    status: &LogFolderStatus,
) -> impl IntoElement {
    let badge_text = if !status.exists {
        "缺失"
    } else if status.recently_active {
        "24h 活跃"
    } else {
        "已就绪"
    };
    let badge_color = if !status.exists {
        colors::warn()
    } else if status.recently_active {
        colors::ok()
    } else {
        colors::muted()
    };
    let detail = if status.exists {
        let modified = status
            .latest_modified_text
            .as_deref()
            .unwrap_or("暂无文件");
        format!("{} · {} 个文件 · 最新 {}", status.path.display(), status.file_count, modified)
    } else {
        format!("{} · 未找到该目录", status.path.display())
    };
    let open_path = status.path.clone();

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(4.))
        .border_b_1()
        .border_color(colors::line())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors::fg())
                                .child(title),
                        )
                        .child(status_tag(badge_text, badge_color)),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors::muted())
                        .child(detail),
                ),
        )
        .child(mini(id, "打开目录").on_click(move |_, _, _| {
            exbuddy_win32::shell::open_folder_in_explorer(&open_path);
        }))
}

/// 渲染「环境自检」页。
pub fn render(report: &EnvironmentReport, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let overall = report.summary_severity();
    let uac_mismatch = report.uac_mismatch_count();
    let data_root = report.unified_data_root.clone();
    let settings_root = report.eve_settings_root.clone();

    let header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(status_tag(summary_label(overall), severity_color(overall)))
        .child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child(format!("检查 {}", report.checked_at)),
        )
        .child(
            mini_primary("env-recheck", "重新体检").on_click(cx.listener(|this, _, _, cx| {
                this.refresh_environment();
                cx.notify();
            })),
        );

    // 1. UAC 权限与运行中的 EVE 客户端
    let mut uac_card = section(
        "01 · UAC 权限与运行中的 EVE 客户端",
        Some(
            if report.running_clients.is_empty() {
                "0 运行中".to_owned()
            } else {
                format!("{} 运行中", report.running_clients.len())
            }
            .into(),
        ),
    )
    .child(kv_row(
        "EXBuddy 权限",
        if report.self_elevated {
            "管理员权限"
        } else {
            "标准用户权限"
        },
        Some(if report.self_elevated {
            colors::ok()
        } else {
            colors::fg()
        }),
    ));

    if uac_mismatch > 0 {
        let mut warn_bg = colors::bad();
        warn_bg.a = 0.14;
        uac_card = uac_card.child(
            div()
                .p(px(6.))
                .rounded(px(2.))
                .border_1()
                .border_color(colors::bad())
                .bg(warn_bg)
                .text_size(px(11.5))
                .text_color(colors::bad())
                .child(format!(
                    "检测到 {uac_mismatch} 个 EVE 客户端以管理员运行，而 EXBuddy 为标准权限，会导致无法切窗与热键失效。请以管理员身份重启 EXBuddy。"
                )),
        );
    }

    if report.running_clients.is_empty() {
        uac_card = uac_card.child(kv_row("在线客户端", "当前未检测到 exefile.exe", Some(colors::dim())));
    } else {
        for client in &report.running_clients {
            let label = match (&client.character_name, client.is_login_screen) {
                (Some(name), _) => format!("{} (PID {})", name, client.pid),
                (None, true) => format!("登录 / 选人界面 (PID {})", client.pid),
                (None, false) => format!("{} (PID {})", client.title, client.pid),
            };
            let priv_text = match client.is_elevated {
                Some(true) => "管理员",
                Some(false) => "标准",
                None => "未知",
            };
            let mismatch = !report.self_elevated && client.is_elevated == Some(true);
            uac_card = uac_card.child(kv_row(
                label,
                priv_text,
                Some(if mismatch { colors::bad() } else { colors::muted() }),
            ));
        }
    }

    // 2. 多显示器与 DPI 拓扑
    let mut display_card = section(
        "02 · 多显示器与 DPI 拓扑",
        Some(format!("{} 屏", report.monitors.len()).into()),
    )
    .child(kv_row(
        "混合 DPI 状态",
        if report.has_mixed_dpi {
            "混合缩放（已启用 Per-Monitor DPI v2）"
        } else {
            "各屏缩放一致"
        },
        Some(if report.has_mixed_dpi {
            colors::warn()
        } else {
            colors::ok()
        }),
    ));
    for (idx, m) in report.monitors.iter().enumerate() {
        let tag = if m.is_primary { "主屏" } else { "副屏" };
        display_card = display_card.child(kv_row(
            format!("显示器 {}（{}）· {}", idx + 1, tag, m.name),
            format!("{}×{} @ ({}, {}) · {}%", m.width, m.height, m.x, m.y, m.scale_percent),
            Some(colors::fg()),
        ));
    }
    display_card = display_card.child(
        div()
            .pt(px(2.))
            .text_size(px(11.))
            .text_color(colors::dim())
            .child("提示：EVE 客户端建议使用「固定窗口」或「窗口模式」，避免独占全屏导致缩略图异常或切窗闪屏。"),
    );

    // 3. EVE 日志与总览目录链路
    let logs_card = section("03 · EVE 日志与总览目录链路", None)
        .child(log_folder_row("open-gamelogs", "战斗日志 (Gamelogs)", &report.gamelogs))
        .child(log_folder_row("open-chatlogs", "聊天日志 (Chatlogs)", &report.chatlogs))
        .child(log_folder_row("open-overview", "总览目录 (Overview)", &report.overview_dir));

    // 4. EVE 设置目录 (.dat)
    let mut settings_card = section(
        "04 · EVE 设置目录（.dat 扫描）",
        Some(
            if report.eve_settings_exists {
                "已发现"
            } else {
                "未找到"
            }
            .into(),
        ),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .py(px(3.))
            .border_b_1()
            .border_color(colors::line())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(colors::fg())
                                    .child(report.eve_settings_root.display().to_string()),
                            )
                            .child(status_tag(
                                if report.running_clients.is_empty() {
                                    "可安全同步"
                                } else {
                                    "进程锁定"
                                },
                                if report.running_clients.is_empty() {
                                    colors::ok()
                                } else {
                                    colors::warn()
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::muted())
                            .child(if report.running_clients.is_empty() {
                                "当前无运行中的 EVE 客户端，后续 M3 可安全写入 .dat。"
                            } else {
                                "检测到 EVE 正在运行，设置同步写入将被安全锁拦截。"
                            }),
                    ),
            )
            .child(mini("open-eve-settings", "打开目录").on_click(move |_, _, _| {
                exbuddy_win32::shell::open_folder_in_explorer(&settings_root);
            })),
    );
    if report.eve_server_dirs.is_empty() {
        settings_card = settings_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("未扫描到欧服 / 国服 / 测试服 settings_* 配置目录。"),
        );
    } else {
        for srv in &report.eve_server_dirs {
            settings_card = settings_card.child(kv_row(
                format!("{} ({})", srv.server_name, srv.profile_folders.join(", ")),
                format!("账号 {} · 角色 {}", srv.user_dat_count, srv.char_dat_count),
                Some(colors::ok()),
            ));
        }
    }

    // 5. EXBuddy 统一数据目录
    let data_card = section(
        "05 · EXBuddy 统一数据目录",
        Some(if report.unified_data_writable { "可读写" } else { "异常" }.into()),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .py(px(3.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(colors::fg())
                            .child(report.unified_data_root.display().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::muted())
                            .child("unified/chat · unified/combat · backups/eve-settings · backups/overview · logs"),
                    ),
            )
            .child(mini("open-exbuddy-data", "打开目录").on_click(move |_, _, _| {
                exbuddy_win32::shell::open_folder_in_explorer(&data_root);
            })),
    );

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "环境自检中心",
            "核查 UAC 权限一致性、多屏 DPI、EVE 日志活跃度、.dat 设置目录与统一输出目录。",
            Some(header_actions),
        ))
        .child(uac_card)
        .child(display_card)
        .child(logs_card)
        .child(settings_card)
        .child(data_card)
}
