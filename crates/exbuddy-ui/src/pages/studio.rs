//! 「EVE 窗口与全量设置模拟器」（EVE Studio）交互式编排页面。
//!
//! - 一块真实比例画布同时模拟 EVE 游戏内窗口（太空 / 进站 / 组队 / 全部叠加）、HUD 禁区与 EXBuddy 浮窗；
//! - 支持鼠标左键直接拖拽平移、右下角金色手柄缩放、0px 自动磁吸（按住 `Shift` 临时取消吸附）与实时碰撞检测；
//! - 整合总览（动态 CCP ESI 中文实体组同步 + 新版缺失实体审计）、分辨率/UI 缩放/画质/音量、战斗特效、弹窗屏蔽、快捷键与安全批量写入。

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use exbuddy_core::PixelRect;
use exbuddy_settings::{
    CORE_CATEGORIES, EVE_SHORTCUT_CATALOG, KNOWN_EVE_LANGUAGES, KNOWN_SUPPRESS_KEYS,
    OVERVIEW_COLUMNS, SHORTCUT_CATEGORIES, SimSceneMode, SimWindow, SimWindowTier,
    StudioApplyOptions, audit_preset_missing_in_category, detect_shortcut_conflicts,
    detect_studio_collisions, eve_cmd_label_zh, overview_column_label, overview_state_label,
    suppress_label_zh, vk_tuple_to_label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled, div, px,
};

use crate::app_view::{
    ExBuddyApp, KeyCaptureTarget, StudioDragMode, StudioDragState, StudioSelectedTarget, StudioTab,
    StudioWindowListTab, UiCommand,
};
use crate::components::{
    choice_button, kv_row, mini, mini_primary, page_title, parse_hex_color, section,
    setting_row, status_tag,
};
use crate::theme::colors;

const CANVAS_W: f32 = 760.0;
const CLIENT_ORIGIN_Y: f32 = 34.0;

fn phys_scale(app: &ExBuddyApp) -> (f32, f32, f32, f32) {
    let doc = &app.studio.doc;
    let primary = app
        .env_report
        .monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| app.env_report.monitors.first());
    let mon_x = primary.map(|m| m.x as f32).unwrap_or(0.0);
    let mon_w = primary.map(|m| m.width as f32).unwrap_or(doc.public.window_width as f32);
    let mon_h = primary
        .map(|m| (m.work_h as f32 - CLIENT_ORIGIN_Y).max(600.0))
        .unwrap_or(doc.public.window_height as f32);
    let sx = (mon_w / doc.desktop_w.max(1) as f32).max(0.25);
    let sy = (mon_h / doc.desktop_h.max(1) as f32).max(0.25);
    (mon_x, CLIENT_ORIGIN_Y, sx, sy)
}

fn phys_to_eve(app: &ExBuddyApp, r: PixelRect) -> (i64, i64, i64, i64) {
    let (mx, oy, sx, sy) = phys_scale(app);
    (
        ((r.x as f32 - mx) / sx).round() as i64,
        ((r.y as f32 - oy) / sy).round() as i64,
        (r.width as f32 / sx).round().max(40.0) as i64,
        (r.height as f32 / sy).round().max(30.0) as i64,
    )
}

fn eve_to_phys(app: &ExBuddyApp, r: (i64, i64, i64, i64)) -> PixelRect {
    let (mx, oy, sx, sy) = phys_scale(app);
    PixelRect::new(
        (mx + r.0 as f32 * sx).round() as i32,
        (oy + r.1 as f32 * sy).round() as i32,
        (r.2 as f32 * sx).round().max(120.0) as u32,
        (r.3 as f32 * sy).round().max(68.0) as u32,
    )
}

fn snap_eve_rect(
    mut cand: (i64, i64, i64, i64),
    peers: &[(i64, i64, i64, i64)],
    neocom_w: i64,
    desktop_w: i64,
    desktop_h: i64,
    threshold: i64,
) -> (i64, i64, i64, i64) {
    let mut best_dx: Option<(i64, i64)> = None;
    let mut best_dy: Option<(i64, i64)> = None;
    let mut try_x = |delta: i64| {
        let a = delta.abs();
        if a <= threshold && best_dx.is_none_or(|(p, _)| a < p) {
            best_dx = Some((a, delta));
        }
    };
    let mut try_y = |delta: i64| {
        let a = delta.abs();
        if a <= threshold && best_dy.is_none_or(|(p, _)| a < p) {
            best_dy = Some((a, delta));
        }
    };

    try_x(-cand.0);
    try_x(neocom_w - cand.0);
    try_x(desktop_w - (cand.0 + cand.2));
    try_y(-cand.1);
    try_y(desktop_h - (cand.1 + cand.3));

    for &(px, py, pw, ph) in peers {
        try_x(px - cand.0);
        try_x((px + pw) - (cand.0 + cand.2));
        try_x((px + pw) - cand.0);
        try_x(px - (cand.0 + cand.2));
        try_y(py - cand.1);
        try_y((py + ph) - (cand.1 + cand.3));
        try_y((py + ph) - cand.1);
        try_y(py - (cand.1 + cand.3));
    }
    if let Some((_, dx)) = best_dx {
        cand.0 += dx;
    }
    if let Some((_, dy)) = best_dy {
        cand.1 += dy;
    }
    cand.0 = cand.0.clamp(0, (desktop_w - cand.2).max(0));
    cand.1 = cand.1.clamp(0, (desktop_h - cand.3).max(0));
    cand
}

fn collect_exbuddy_logical_rects(app: &ExBuddyApp) -> Vec<(String, (i64, i64, i64, i64))> {
    let mut out = Vec::new();
    if let Some(p) = app.config.active_preset() {
        for (i, s) in p.slots.iter().enumerate() {
            let lbl = s
                .characters
                .first()
                .map(|c| format!("S{} · {c}", i + 1))
                .unwrap_or_else(|| format!("S{}", i + 1));
            out.push((lbl, phys_to_eve(app, s.thumbnail_rect)));
        }
        if p.utility_slot.enabled {
            out.push((
                format!("功能窗({})", p.utility_slot.widget.label()),
                phys_to_eve(app, p.utility_slot.rect),
            ));
        }
    }
    out
}

fn collect_all_char_dats(app: &ExBuddyApp) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for srv in &app.settings_catalog {
        for prof in &srv.profiles {
            for c in &prof.char_dats {
                let name = c
                    .display_name
                    .clone()
                    .unwrap_or_else(|| format!("ID {}", c.id_str));
                out.push((c.path.clone(), name));
            }
        }
    }
    out
}

fn collect_all_user_dats(app: &ExBuddyApp) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for srv in &app.settings_catalog {
        for prof in &srv.profiles {
            for u in &prof.user_dats {
                out.push((u.path.clone(), format!("账号 {}", u.id_str)));
            }
        }
    }
    out
}

fn apply_drag_update(
    app: &mut ExBuddyApp,
    ev: &MouseMoveEvent,
) {
    let Some(drag) = app.studio.drag.clone() else {
        return;
    };
    let doc_w = app.studio.doc.desktop_w.max(1) as f32;
    let doc_h = app.studio.doc.desktop_h.max(1);
    let scale = CANVAS_W / doc_w;
    let dx_px = f32::from(ev.position.x) - drag.start_mouse_x;
    let dy_px = f32::from(ev.position.y) - drag.start_mouse_y;
    if (dx_px.abs() > 2.0 || dy_px.abs() > 2.0)
        && let Some(d) = app.studio.drag.as_mut()
    {
        d.moved = true;
    }
    let dx = (dx_px / scale).round() as i64;
    let dy = (dy_px / scale).round() as i64;
    let (sx, sy, sw, sh) = drag.start_rect;
    let dw = app.studio.doc.desktop_w;
    let use_snap = app.studio.snap_enabled && !ev.modifiers.shift;

    match drag.target {
        StudioSelectedTarget::EveWindow(ref win_id) => {
            let group_stack = app
                .studio
                .doc
                .windows
                .iter()
                .find(|w| w.window_id == *win_id)
                .filter(|w| w.tier == SimWindowTier::Core)
                .and_then(|w| w.stack_id.clone())
                .filter(|s| !s.is_empty());

            let next = match drag.mode {
                StudioDragMode::Move => {
                    let raw = (sx + dx, sy + dy, sw, sh);
                    if use_snap {
                        let mut peers = Vec::new();
                        for w in &app.studio.doc.windows {
                            if !w.is_shown_on_canvas(app.studio.scene) || w.window_id == *win_id {
                                continue;
                            }
                            if group_stack.is_some() && w.stack_id == group_stack {
                                continue;
                            }
                            peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                        }
                        if app.studio.show_exbuddy_overlays {
                            for (_, er) in collect_exbuddy_logical_rects(app) {
                                peers.push(er);
                            }
                        }
                        snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
                    } else {
                        (
                            raw.0.clamp(0, (dw - raw.2).max(0)),
                            raw.1.clamp(0, (doc_h - raw.3).max(0)),
                            raw.2,
                            raw.3,
                        )
                    }
                }
                StudioDragMode::ResizeBR => (
                    sx,
                    sy,
                    (sw + dx).clamp(120, (dw - sx).max(120)),
                    (sh + dy).clamp(80, (doc_h - sy).max(80)),
                ),
            };

            for w in &mut app.studio.doc.windows {
                let matched = w.window_id == *win_id
                    || (group_stack.is_some() && w.stack_id == group_stack);
                if matched {
                    w.eve_x = next.0;
                    w.eve_y = next.1;
                    w.eve_w = next.2;
                    w.eve_h = next.3;
                }
            }
            app.studio.dirty = true;
        }
        StudioSelectedTarget::ExBuddySlot(ref slot_id) => {
            let raw = match drag.mode {
                StudioDragMode::Move => (sx + dx, sy + dy, sw, sh),
                StudioDragMode::ResizeBR => (
                    sx,
                    sy,
                    (sw + dx).clamp(120, 800),
                    (sh + dy).clamp(68, 500),
                ),
            };
            let next = if drag.mode == StudioDragMode::Move && use_snap {
                let mut peers = Vec::new();
                for w in &app.studio.doc.windows {
                    if w.is_shown_on_canvas(app.studio.scene) {
                        peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                    }
                }
                if let Some(p) = app.config.active_preset() {
                    for s in &p.slots {
                        if s.id != *slot_id {
                            peers.push(phys_to_eve(app, s.thumbnail_rect));
                        }
                    }
                    if p.utility_slot.enabled {
                        peers.push(phys_to_eve(app, p.utility_slot.rect));
                    }
                }
                snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
            } else {
                raw
            };
            let phys = eve_to_phys(app, next);
            if let Some(p) = app.config.active_preset_mut()
                && let Some(s) = p.slots.iter_mut().find(|s| s.id == *slot_id)
            {
                s.thumbnail_rect = phys;
            }
        }
        StudioSelectedTarget::ExBuddyUtility => {
            let raw = match drag.mode {
                StudioDragMode::Move => (sx + dx, sy + dy, sw, sh),
                StudioDragMode::ResizeBR => (
                    sx,
                    sy,
                    (sw + dx).clamp(176, 800),
                    (sh + dy).clamp(54, 480),
                ),
            };
            let next = if drag.mode == StudioDragMode::Move && use_snap {
                let mut peers = Vec::new();
                for w in &app.studio.doc.windows {
                    if w.is_shown_on_canvas(app.studio.scene) {
                        peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                    }
                }
                if let Some(p) = app.config.active_preset() {
                    for s in &p.slots {
                        peers.push(phys_to_eve(app, s.thumbnail_rect));
                    }
                }
                snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
            } else {
                raw
            };
            let phys = eve_to_phys(app, next);
            if let Some(p) = app.config.active_preset_mut() {
                p.utility_slot.rect = phys;
            }
            app.config.sync_utility_slot_to_widget();
        }
        StudioSelectedTarget::TargetAnchor => {
            let raw = (sx + dx, sy + dy, 36, 36);
            let next = if use_snap {
                let mut peers = Vec::new();
                for w in &app.studio.doc.windows {
                    if w.is_shown_on_canvas(app.studio.scene) {
                        peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                    }
                }
                if app.studio.show_exbuddy_overlays {
                    for (_, er) in collect_exbuddy_logical_rects(app) {
                        peers.push(er);
                    }
                }
                snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
            } else {
                raw
            };
            let nx = (next.0 as f64 / dw.max(1) as f64).clamp(0.02, 0.98);
            let ny = (next.1 as f64 / doc_h.max(1) as f64).clamp(0.02, 0.98);
            app.studio.doc.user.target_origin = (nx, ny);
            app.studio.dirty = true;
        }
        StudioSelectedTarget::NotificationBadge => {
            let raw = (sx + dx, sy + dy, 36, 36);
            let next = if use_snap {
                let mut peers = Vec::new();
                for w in &app.studio.doc.windows {
                    if w.is_shown_on_canvas(app.studio.scene) {
                        peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                    }
                }
                if app.studio.show_exbuddy_overlays {
                    for (_, er) in collect_exbuddy_logical_rects(app) {
                        peers.push(er);
                    }
                }
                snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
            } else {
                (
                    raw.0.clamp(0, (dw - 36).max(0)),
                    raw.1.clamp(0, (doc_h - 36).max(0)),
                    36,
                    36,
                )
            };
            let ox = (dw - next.0 - 36).clamp(0, dw);
            let oy = (doc_h - next.1 - 36).clamp(0, doc_h);
            app.studio.doc.notification_badge_offset = (ox, oy);
            app.studio.dirty = true;
        }
        StudioSelectedTarget::DamageMessages | StudioSelectedTarget::GeneralMessages => {
            let msg_w = 240i64;
            let msg_h = if matches!(drag.target, StudioSelectedTarget::DamageMessages) {
                38i64
            } else {
                36i64
            };
            let raw = (sx + dx, sy + dy, msg_w, msg_h);
            let next = if use_snap {
                let mut peers = Vec::new();
                for w in &app.studio.doc.windows {
                    if w.is_shown_on_canvas(app.studio.scene) {
                        peers.push((w.eve_x, w.eve_y, w.eve_w, w.eve_h));
                    }
                }
                snap_eve_rect(raw, &peers, app.studio.doc.neocom_width, dw, doc_h, 12)
            } else {
                (
                    raw.0.clamp(0, (dw - msg_w).max(0)),
                    raw.1.clamp(0, (doc_h - msg_h).max(0)),
                    msg_w,
                    msg_h,
                )
            };
            let offset_x = (next.0 + msg_w / 2) - dw / 2;
            let pos_y = next.1.clamp(0, (doc_h - msg_h).max(0));
            if matches!(drag.target, StudioSelectedTarget::DamageMessages) {
                app.studio.doc.damage_messages.offset_x = offset_x;
                app.studio.doc.damage_messages.pos_y = pos_y;
            } else {
                app.studio.doc.general_messages.offset_x = offset_x;
                app.studio.doc.general_messages.pos_y = pos_y;
            }
            app.studio.dirty = true;
        }
    }
}

fn finish_drag(app: &mut ExBuddyApp) {
    let Some(drag) = app.studio.drag.take() else {
        return;
    };
    if !drag.moved {
        return;
    }
    if matches!(
        drag.target,
        StudioSelectedTarget::ExBuddySlot(_) | StudioSelectedTarget::ExBuddyUtility
    ) {
        app.mutate_config(|c| {
            c.sync_utility_slot_to_widget();
        });
    }
}

/// 渲染「窗口与设置模拟器」主页面。
pub fn render(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let eve_running = !app.live_assignments.is_empty();
    let exbuddy_logical = if app.studio.show_exbuddy_overlays {
        collect_exbuddy_logical_rects(app)
    } else {
        Vec::new()
    };
    let collisions = detect_studio_collisions(
        &app.studio.doc,
        app.studio.scene,
        &exbuddy_logical,
        app.studio.show_hud_zones,
    );

    let header_right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .when(app.studio.dirty, |el| el.child(status_tag("有未写入修改", colors::warn())))
        .child(status_tag(
            if collisions.is_empty() {
                "0 碰撞".to_owned()
            } else {
                format!("{} 处重叠", collisions.len())
            },
            if collisions.is_empty() { colors::ok() } else { colors::bad() },
        ))
        .child(status_tag(
            if eve_running { "EVE 运行中(只读)" } else { "可安全写入" },
            if eve_running { colors::warn() } else { colors::ok() },
        ));

    // 源角色 / 源账号切换栏
    let chars = collect_all_char_dats(app);
    let users = collect_all_user_dats(app);
    let cur_char = app.studio.doc.source_char_path.clone();
    let cur_user = app.studio.doc.source_user_path.clone();
    let cur_yaml = app.studio.doc.public_yaml_path.clone();

    let mut char_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for (cp, name) in chars.iter().take(8) {
        let active = cur_char.as_ref() == Some(cp);
        let cp_c = cp.clone();
        let u_c = cur_user.clone();
        let y_c = cur_yaml.clone();
        char_btns = char_btns.child(
            choice_button(
                SharedString::from(format!("st-char-{}", name)),
                name.clone(),
                active,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.load_studio_sources(Some(cp_c.clone()), u_c.clone(), y_c.clone());
                cx.notify();
            })),
        );
    }

    let mut user_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for (up, label) in users.iter().take(4) {
        let active = cur_user.as_ref() == Some(up);
        let c_c = cur_char.clone();
        let u_c = up.clone();
        let y_c = cur_yaml.clone();
        user_btns = user_btns.child(
            choice_button(
                SharedString::from(format!("st-user-{label}")),
                label.clone(),
                active,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.load_studio_sources(c_c.clone(), Some(u_c.clone()), y_c.clone());
                cx.notify();
            })),
        );
    }

    let cur_profile_id = app.studio.active_eve_profile_id.clone();
    let cur_profile_name = app.studio.active_eve_profile_name.clone();
    let mut profile_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for meta in &app.studio.eve_profiles {
        let is_on = cur_profile_id.as_deref() == Some(meta.id.as_str());
        let pid = meta.id.clone();
        profile_btns = profile_btns.child(
            choice_button(
                SharedString::from(format!("st-evp-{}", meta.id)),
                meta.name.clone(),
                is_on,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.load_eve_profile_by_id(&pid);
                cx.notify();
            })),
        );
    }

    let source_bar = section(
        format!("EVE 配置方案「{cur_profile_name}」"),
        Some(
            format!(
                "逻辑桌面 {}×{} · {}×{} @ {:.2}x",
                app.studio.doc.desktop_w,
                app.studio.doc.desktop_h,
                app.studio.doc.public.window_width,
                app.studio.doc.public.window_height,
                app.studio.doc.public.active_ui_scale()
            )
            .into(),
        ),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(div().text_size(px(11.)).text_color(colors::muted()).child("方案:"))
                    .when(app.studio.eve_profiles.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(colors::dim())
                                .child("当前为草稿（点右侧「保存方案」或「+ 新建」可命名多套）"),
                        )
                    })
                    .child(profile_btns),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(mini_primary("st-save-profile", "保存方案").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.save_active_eve_profile();
                            cx.notify();
                        },
                    )))
                    .child(mini("st-new-profile", "+ 新建").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.create_new_eve_profile(false);
                            cx.notify();
                        },
                    )))
                    .child(mini("st-clone-profile", "克隆").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.create_new_eve_profile(true);
                            cx.notify();
                        },
                    )))
                    .when(cur_profile_id.is_some(), |el| {
                        el.child(mini("st-del-profile", "删除").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.delete_active_eve_profile();
                                cx.notify();
                            },
                        )))
                    })
                    .child(mini("st-template", "套用推荐模板").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.studio.doc.apply_recommended_template();
                            this.studio.dirty = true;
                            this.status_notice =
                                Some(("已套用无重叠推荐模板（记得保存方案或下发）".to_owned(), false));
                            cx.notify();
                        },
                    )))
                    .child(
                        choice_button(
                            "st-toggle-import",
                            if app.studio.show_import_drawer {
                                "收起导入 ▴"
                            } else {
                                "从本机导入 ▾"
                            },
                            app.studio.show_import_drawer,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.studio.show_import_drawer = !this.studio.show_import_drawer;
                            cx.notify();
                        })),
                    ),
            ),
    )
    .when(app.studio.show_import_drawer, |el| {
        el.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .pt(px(4.))
                .mt(px(2.))
                .border_t_1()
                .border_color(colors::line())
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
                                .child("只读取吸取现成配置到当前草稿，绝不会修改你的游戏文件（下发目标在第 4 页选）。"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(3.))
                                .child(mini("st-imp-esi", "ESI 识别角色名").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.emit_command(UiCommand::ResolveEsiNames);
                                        cx.notify();
                                    },
                                )))
                                .child(mini("st-reload", "重新读取当前源").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let c = this.studio.doc.source_char_path.clone();
                                        let u = this.studio.doc.source_user_path.clone();
                                        let y = this.studio.doc.public_yaml_path.clone();
                                        this.load_studio_sources(c, u, y);
                                        this.studio.active_eve_profile_id = None;
                                        this.studio.active_eve_profile_name = "本机实时配置".to_owned();
                                        cx.notify();
                                    },
                                ))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(div().text_size(px(11.)).text_color(colors::muted()).child("吸取角色:"))
                        .child(char_btns)
                        .child(div().text_size(px(11.)).text_color(colors::muted()).child("吸取账号:"))
                        .child(user_btns),
                ),
        )
    });

    // 子页签条（总览与多窗分屏已整合回配置工作台，可随独立 EVE 方案一键保存与下发）
    let tabs = [
        (StudioTab::Canvas, "1 · 桌面画布"),
        (StudioTab::Overview, "2 · 总览与多窗分屏"),
        (StudioTab::DisplayAudio, "3 · 分辨率 / 画质 / 操控 / 音量"),
        (StudioTab::SuppressShortcuts, "4 · 游戏快捷键与弹窗屏蔽"),
        (StudioTab::BatchApply, "5 · 下发到游戏与回滚"),
    ];
    let mut tab_bar = div().flex().flex_row().flex_wrap().gap(px(4.));
    for (tab, label) in tabs {
        tab_bar = tab_bar.child(
            choice_button(
                SharedString::from(format!("st-tab-{}", label)),
                label,
                app.studio.tab == tab,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.tab = tab;
                cx.notify();
            })),
        );
    }

    let body: gpui::AnyElement = match app.studio.tab {
        StudioTab::Canvas => render_canvas_tab(app, &collisions, &exbuddy_logical, cx).into_any_element(),
        StudioTab::Overview => render_overview_tab(app, cx).into_any_element(),
        StudioTab::DisplayAudio => render_display_audio_tab(app, cx).into_any_element(),
        StudioTab::SuppressShortcuts => render_suppress_shortcuts_tab(app, cx).into_any_element(),
        StudioTab::BatchApply => render_batch_apply_tab(app, eve_running, cx).into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "EVE 配置工作台",
            "独立管理 EVE 角色 / 账号 / 全局三层设置；画布可随时叠加当前 EXBuddy 槽位作对齐参考（与槽位预设松耦合，互不绑架）。",
            Some(header_right),
        ))
        .child(source_bar)
        .child(tab_bar)
        .child(body)
}

fn render_canvas_tab(
    app: &ExBuddyApp,
    collisions: &[exbuddy_settings::StudioCollision],
    exbuddy_logical: &[exbuddy_settings::studio::LogicalRectEntry],
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let doc = &app.studio.doc;
    let scene = app.studio.scene;
    let scale = CANVAS_W / doc.desktop_w.max(1) as f32;
    let canvas_h = (doc.desktop_h.max(1) as f32 * scale).clamp(320.0, 540.0);

    // 场景 & 图层工具条
    let mut scene_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for mode in [
        SimSceneMode::Space,
        SimSceneMode::Station,
        SimSceneMode::Fleet,
        SimSceneMode::All,
    ] {
        scene_btns = scene_btns.child(
            choice_button(
                SharedString::from(format!("st-sc-{}", mode.label())),
                mode.label(),
                scene == mode,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.scene = mode;
                cx.notify();
            })),
        );
    }

    let on_demand_shown = doc
        .windows
        .iter()
        .filter(|w| w.tier == SimWindowTier::OnDemand && w.preview_on_canvas)
        .count();
    let core_hidden = doc
        .windows
        .iter()
        .filter(|w| w.tier == SimWindowTier::Core && !w.preview_on_canvas)
        .count();

    let active_ov_win_count = doc.user.ov_tabs_by_window.len().max(1);
    let layer_btns = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(3.))
        .child(choice_button("st-ly-hud", "HUD 禁区", app.studio.show_hud_zones).on_click(
            cx.listener(|this, _, _, cx| {
                this.studio.show_hud_zones = !this.studio.show_hud_zones;
                cx.notify();
            }),
        ))
        .child(choice_button("st-ly-eb", "EXBuddy 参考浮窗", app.studio.show_exbuddy_overlays).on_click(
            cx.listener(|this, _, _, cx| {
                this.studio.show_exbuddy_overlays = !this.studio.show_exbuddy_overlays;
                cx.notify();
            }),
        ))
        .child(choice_button("st-ly-snap", "0px 磁吸", app.studio.snap_enabled).on_click(
            cx.listener(|this, _, _, cx| {
                this.studio.snap_enabled = !this.studio.snap_enabled;
                cx.notify();
            }),
        ))
        .child(choice_button("st-ly-col", "碰撞高亮", app.studio.show_collisions).on_click(
            cx.listener(|this, _, _, cx| {
                this.studio.show_collisions = !this.studio.show_collisions;
                cx.notify();
            }),
        ))
        .child(choice_button("st-ly-msg", "通知/消息锚点", app.studio.show_message_anchors).on_click(
            cx.listener(|this, _, _, cx| {
                this.studio.show_message_anchors = !this.studio.show_message_anchors;
                cx.notify();
            }),
        ))
        .when(active_ov_win_count > 1, |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(4.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(colors::accent2())
                            .child(format!("多总览({active_ov_win_count})铺排:")),
                    )
                    .child(mini("st-ov-tile-2", "2列").on_click(cx.listener(|this, _, _, cx| {
                        this.studio.doc.tile_overview_windows_on_canvas(2);
                        this.studio.dirty = true;
                        cx.notify();
                    })))
                    .child(mini("st-ov-tile-3", "3列").on_click(cx.listener(|this, _, _, cx| {
                        this.studio.doc.tile_overview_windows_on_canvas(3);
                        this.studio.dirty = true;
                        cx.notify();
                    })))
                    .child(mini("st-ov-tile-4", "4列").on_click(cx.listener(|this, _, _, cx| {
                        this.studio.doc.tile_overview_windows_on_canvas(4);
                        this.studio.dirty = true;
                        cx.notify();
                    }))),
            )
        })
        .when(on_demand_shown > 0, |el| {
            el.child(
                mini("st-hide-ondemand", format!("隐藏临时窗 ({on_demand_shown})")).on_click(
                    cx.listener(|this, _, _, cx| {
                        for w in &mut this.studio.doc.windows {
                            if w.tier == SimWindowTier::OnDemand {
                                w.preview_on_canvas = false;
                            }
                        }
                        cx.notify();
                    }),
                ),
            )
        })
        .when(core_hidden > 0, |el| {
            el.child(
                mini("st-show-all-core", format!("恢复常驻 ({core_hidden})")).on_click(
                    cx.listener(|this, _, _, cx| {
                        for w in &mut this.studio.doc.windows {
                            if w.tier == SimWindowTier::Core {
                                w.preview_on_canvas = true;
                            }
                        }
                        cx.notify();
                    }),
                ),
            )
        });

    // 碰撞名称集合
    let colliding_names: HashSet<String> = collisions
        .iter()
        .flat_map(|c| [c.a_label.clone(), c.b_label.clone()])
        .collect();

    // 画布底板
    let mut canvas = div()
        .id("eve-studio-canvas")
        .relative()
        .w(px(CANVAS_W))
        .h(px(canvas_h))
        .rounded(px(3.))
        .border_1()
        .border_color(colors::line2())
        .bg(colors::bg())
        .overflow_hidden()
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            if this.studio.drag.is_some() {
                apply_drag_update(this, ev);
                cx.notify();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
            if this.studio.drag.is_some() {
                finish_drag(this);
                cx.notify();
            }
        }))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
            if this.studio.drag.is_some() {
                finish_drag(this);
                cx.notify();
            }
        }));

    // 1. HUD 安全区
    if app.studio.show_hud_zones {
        let mut hud_bg = colors::warn();
        hud_bg.a = 0.08;
        let mut hud_border = colors::warn();
        hud_border.a = 0.35;

        // Neocom
        canvas = canvas.child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px((doc.neocom_width as f32 * scale).max(6.0)))
                .h(px(canvas_h))
                .bg(hud_bg)
                .border_r_1()
                .border_color(hud_border)
                .flex()
                .items_center()
                .justify_center()
                .child(div().text_size(px(8.)).text_color(colors::warn()).child("N")),
        );

        if !matches!(scene, SimSceneMode::Station) {
            // 信息 / 活动栏
            canvas = canvas.child(
                div()
                    .absolute()
                    .left(px(doc.neocom_width as f32 * scale))
                    .top(px(0.))
                    .w(px(220.0 * scale))
                    .h(px(470.0 * scale))
                    .bg(hud_bg)
                    .border_1()
                    .border_color(hud_border)
                    .p(px(3.))
                    .child(div().text_size(px(9.)).text_color(colors::warn()).child("信息/活动栏参考")),
            );
            // 船体 HUD（含左侧电容环 + 右侧高/中/低 8 槽装备栏，真实宽度约 34.5%，同步应用 shipuialignleftoffset）
            let hw = (doc.desktop_w as f32 * 0.345) * scale;
            let hh = 192.0 * scale;
            let hx = ((doc.desktop_w as f32 * 0.367 + doc.ship_ui_left_offset as f32)
                .clamp(doc.neocom_width as f32, (doc.desktop_w as f32 * 0.655).max(0.0)))
                * scale;
            let ring_w = hw * 0.38;
            let racks_w = hw - ring_w;
            canvas = canvas.child(
                div()
                    .absolute()
                    .left(px(hx))
                    .top(px((canvas_h - hh).max(0.0)))
                    .w(px(hw))
                    .h(px(hh))
                    .bg(hud_bg)
                    .border_1()
                    .border_color(hud_border)
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .w(px(ring_w))
                            .h_full()
                            .border_r_1()
                            .border_color(hud_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_size(px(8.5)).text_color(colors::warn()).child("电容环")),
                    )
                    .child(
                        div()
                            .w(px(racks_w))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_size(px(8.5)).text_color(colors::warn()).child("高 / 中 / 低 8 槽装备栏")),
                    ),
            );
        }
    }

    // 2. 分组绘制可见 EVE 窗口（同非空 stack_id 的 Core 窗合并为标签夹；OnDemand 窗独立以 [临时] 标识）
    //    Z-order：未选中常驻窗 -> 未选中临时窗 -> 当前选中窗永远置顶渲染。
    let mut stack_groups: BTreeMap<String, Vec<&SimWindow>> = BTreeMap::new();
    let mut standalone: Vec<&SimWindow> = Vec::new();
    for w in &doc.windows {
        if !w.is_shown_on_canvas(scene) {
            continue;
        }
        if w.tier == SimWindowTier::Core
            && let Some(ref sid) = w.stack_id
            && !sid.is_empty()
        {
            stack_groups.entry(sid.clone()).or_default().push(w);
        } else {
            standalone.push(w);
        }
    }

    let mut draw_list: Vec<(&SimWindow, String, bool, bool)> = standalone
        .into_iter()
        .map(|w| {
            let is_od = w.tier == SimWindowTier::OnDemand;
            let title = if is_od {
                format!("[临时] {}", w.label_zh)
            } else {
                w.label_zh.clone()
            };
            let is_sel = matches!(
                &app.studio.selected,
                Some(StudioSelectedTarget::EveWindow(id)) if id == &w.window_id
            );
            (w, title, is_od, is_sel)
        })
        .chain(stack_groups.into_values().filter_map(|members| {
            let lead = *members.first()?;
            let title = if members.len() > 1 {
                members
                    .iter()
                    .map(|m| m.label_zh.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            } else {
                lead.label_zh.clone()
            };
            let is_sel = matches!(
                &app.studio.selected,
                Some(StudioSelectedTarget::EveWindow(id))
                    if members.iter().any(|m| m.window_id == *id)
            );
            Some((lead, title, false, is_sel))
        }))
        .collect();
    draw_list.sort_by_key(|item| (item.3, item.2));

    let temp_border_color = gpui_kit::hsla(0.76, 0.52, 0.66, 1.0);
    let temp_fill_base = gpui_kit::hsla(0.76, 0.35, 0.24, 1.0);

    for (w, title, is_on_demand, is_selected) in draw_list {
        let is_colliding =
            !is_on_demand && app.studio.show_collisions && colliding_names.contains(&w.label_zh);
        let border = if is_colliding {
            colors::bad()
        } else if is_selected {
            colors::accent()
        } else if is_on_demand {
            temp_border_color
        } else {
            colors::info()
        };
        let mut fill = if is_colliding {
            colors::bad()
        } else if is_selected {
            colors::accent()
        } else if is_on_demand {
            temp_fill_base
        } else {
            colors::panel()
        };
        fill.a = if is_selected {
            0.46
        } else if is_on_demand {
            0.62
        } else if w.light_bg {
            0.30
        } else {
            0.52
        };

        let x = w.eve_x as f32 * scale;
        let y = w.eve_y as f32 * scale;
        let ww = (w.eve_w as f32 * scale).max(28.0);
        let hh = (w.eve_h as f32 * scale).max(22.0);
        let wid_move = w.window_id.clone();
        let wid_resize = w.window_id.clone();
        let start_rect = (w.eve_x, w.eve_y, w.eve_w, w.eve_h);

        canvas = canvas.child(
            div()
                .id(SharedString::from(format!("st-win-{}", w.window_id)))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(ww))
                .h(px(hh))
                .bg(fill)
                .border_1()
                .border_color(border)
                .rounded(px(2.))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let target = StudioSelectedTarget::EveWindow(wid_move.clone());
                    this.studio.selected = Some(target.clone());
                    this.studio.drag = Some(StudioDragState {
                        target,
                        mode: StudioDragMode::Move,
                        start_mouse_x: f32::from(ev.position.x),
                        start_mouse_y: f32::from(ev.position.y),
                        start_rect,
                        moved: false,
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .w_full()
                        .px(px(3.))
                        .py(px(1.))
                        .bg(colors::panel2())
                        .border_b_1()
                        .border_color(border)
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::fg())
                        .child(if w.locked { format!("🔒 {title}") } else { title }),
                )
                .child(
                    div()
                        .px(px(3.))
                        .pt(px(2.))
                        .text_size(px(8.5))
                        .text_color(colors::muted())
                        .child(format!("{},{} · {}×{}", w.eve_x, w.eve_y, w.eve_w, w.eve_h)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("st-win-rz-{}", w.window_id)))
                        .absolute()
                        .right(px(0.))
                        .bottom(px(0.))
                        .w(px(10.))
                        .h(px(10.))
                        .bg(colors::accent())
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let target = StudioSelectedTarget::EveWindow(wid_resize.clone());
                            this.studio.selected = Some(target.clone());
                            this.studio.drag = Some(StudioDragState {
                                target,
                                mode: StudioDragMode::ResizeBR,
                                start_mouse_x: f32::from(ev.position.x),
                                start_mouse_y: f32::from(ev.position.y),
                                start_rect,
                                moved: false,
                            });
                            cx.notify();
                        })),
                ),
        );
    }

    // 3. 叠加 EXBuddy 浮窗（3 角色缩略图 + 1 功能窗）
    if app.studio.show_exbuddy_overlays
        && let Some(preset) = app.config.active_preset()
    {
        for (i, slot) in preset.slots.iter().enumerate() {
            let er = phys_to_eve(app, slot.thumbnail_rect);
            let lbl = slot
                .characters
                .first()
                .map(|c| format!("S{} · {c}", i + 1))
                .unwrap_or_else(|| format!("S{}", i + 1));
            let is_sel = matches!(
                &app.studio.selected,
                Some(StudioSelectedTarget::ExBuddySlot(id)) if id == &slot.id
            );
            let is_col = app.studio.show_collisions && colliding_names.contains(&lbl);
            let accent = if is_col {
                colors::bad()
            } else if is_sel {
                colors::accent()
            } else {
                parse_hex_color(&slot.highlight_color)
            };
            let mut fill = accent;
            fill.a = 0.28;
            let sid_m = slot.id.clone();
            let sid_r = slot.id.clone();

            canvas = canvas.child(
                div()
                    .id(SharedString::from(format!("st-eb-{}", slot.id)))
                    .absolute()
                    .left(px(er.0 as f32 * scale))
                    .top(px(er.1 as f32 * scale))
                    .w(px((er.2 as f32 * scale).max(24.0)))
                    .h(px((er.3 as f32 * scale).max(18.0)))
                    .bg(fill)
                    .border_2()
                    .border_color(accent)
                    .rounded(px(2.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let target = StudioSelectedTarget::ExBuddySlot(sid_m.clone());
                        this.studio.selected = Some(target.clone());
                        this.studio.drag = Some(StudioDragState {
                            target,
                            mode: StudioDragMode::Move,
                            start_mouse_x: f32::from(ev.position.x),
                            start_mouse_y: f32::from(ev.position.y),
                            start_rect: er,
                            moved: false,
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(8.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors::fg())
                            .child(lbl),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("st-eb-rz-{}", slot.id)))
                            .absolute()
                            .right(px(0.))
                            .bottom(px(0.))
                            .w(px(9.))
                            .h(px(9.))
                            .bg(accent)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let target = StudioSelectedTarget::ExBuddySlot(sid_r.clone());
                                this.studio.selected = Some(target.clone());
                                this.studio.drag = Some(StudioDragState {
                                    target,
                                    mode: StudioDragMode::ResizeBR,
                                    start_mouse_x: f32::from(ev.position.x),
                                    start_mouse_y: f32::from(ev.position.y),
                                    start_rect: er,
                                    moved: false,
                                });
                                cx.notify();
                            })),
                    ),
            );
        }

        if preset.utility_slot.enabled {
            let er = phys_to_eve(app, preset.utility_slot.rect);
            let lbl = format!("功能窗({})", preset.utility_slot.widget.label());
            let is_sel = matches!(app.studio.selected, Some(StudioSelectedTarget::ExBuddyUtility));
            let is_col = app.studio.show_collisions && colliding_names.contains(&lbl);
            let accent = if is_col {
                colors::bad()
            } else if is_sel {
                colors::accent()
            } else {
                parse_hex_color(&preset.utility_slot.highlight_color)
            };
            let mut fill = accent;
            fill.a = 0.28;
            canvas = canvas.child(
                div()
                    .id("st-eb-utility")
                    .absolute()
                    .left(px(er.0 as f32 * scale))
                    .top(px(er.1 as f32 * scale))
                    .w(px((er.2 as f32 * scale).max(24.0)))
                    .h(px((er.3 as f32 * scale).max(18.0)))
                    .bg(fill)
                    .border_2()
                    .border_color(accent)
                    .rounded(px(2.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.studio.selected = Some(StudioSelectedTarget::ExBuddyUtility);
                        this.studio.drag = Some(StudioDragState {
                            target: StudioSelectedTarget::ExBuddyUtility,
                            mode: StudioDragMode::Move,
                            start_mouse_x: f32::from(ev.position.x),
                            start_mouse_y: f32::from(ev.position.y),
                            start_rect: er,
                            moved: false,
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(8.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors::fg())
                            .child("功能窗 · DPS"),
                    )
                    .child(
                        div()
                            .id("st-eb-utility-rz")
                            .absolute()
                            .right(px(0.))
                            .bottom(px(0.))
                            .w(px(9.))
                            .h(px(9.))
                            .bg(accent)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.studio.selected = Some(StudioSelectedTarget::ExBuddyUtility);
                                this.studio.drag = Some(StudioDragState {
                                    target: StudioSelectedTarget::ExBuddyUtility,
                                    mode: StudioDragMode::ResizeBR,
                                    start_mouse_x: f32::from(ev.position.x),
                                    start_mouse_y: f32::from(ev.position.y),
                                    start_rect: er,
                                    moved: false,
                                });
                                cx.notify();
                            })),
                    ),
            );
        }
    }

    // 4. 锁定目标锚点（ui.targetOrigin）+ 4 个锁定目标展开预览（进站态不显示）
    if !matches!(scene, SimSceneMode::Station) {
        let (rx, ry) = app.studio.doc.user.target_origin;
        let tx = (rx * doc.desktop_w as f64).round() as i64;
        let ty = (ry * doc.desktop_h as f64).round() as i64;
        let expand_left = rx > 0.5;
        let anchor_sel = matches!(app.studio.selected, Some(StudioSelectedTarget::TargetAnchor));
        let anchor_color = if anchor_sel { colors::accent() } else { colors::bad() };
        let mut preview_fill = anchor_color;
        preview_fill.a = 0.14;
        let mut preview_border = anchor_color;
        preview_border.a = 0.45;

        // 4 个目标展开预览圆/框（按 EVE 规则：放右半屏向左展开，放左半屏向右展开）
        const TGT_SIZE: i64 = 92;
        const TGT_GAP: i64 = 6;
        for i in 0..4i64 {
            let offset = i * (TGT_SIZE + TGT_GAP);
            let gx = if expand_left {
                tx - offset - TGT_SIZE
            } else {
                tx + offset
            };
            let gy = ty;
            if gx + TGT_SIZE < 0 || gx > doc.desktop_w {
                continue;
            }
            canvas = canvas.child(
                div()
                    .absolute()
                    .left(px(gx as f32 * scale))
                    .top(px(gy as f32 * scale))
                    .w(px(TGT_SIZE as f32 * scale))
                    .h(px(TGT_SIZE as f32 * scale))
                    .rounded(px(6.))
                    .bg(preview_fill)
                    .border_1()
                    .border_color(preview_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(8.))
                            .text_color(preview_border)
                            .child(format!("目标{}", i + 1)),
                    ),
            );
        }

        // 可拖动的 ⊕ 锁定锚点手柄
        let anchor_rect = (tx, ty, 36, 36);
        canvas = canvas.child(
            div()
                .id("st-target-anchor")
                .absolute()
                .left(px((tx - 18).max(0) as f32 * scale))
                .top(px((ty - 18).max(0) as f32 * scale))
                .w(px((36.0 * scale).max(18.0)))
                .h(px((36.0 * scale).max(18.0)))
                .rounded(px(99.))
                .bg(anchor_color)
                .border_2()
                .border_color(colors::fg())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.studio.selected = Some(StudioSelectedTarget::TargetAnchor);
                    this.studio.drag = Some(StudioDragState {
                        target: StudioSelectedTarget::TargetAnchor,
                        mode: StudioDragMode::Move,
                        start_mouse_x: f32::from(ev.position.x),
                        start_mouse_y: f32::from(ev.position.y),
                        start_rect: anchor_rect,
                        moved: false,
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors::bg())
                        .child("⊕"),
                ),
        );
    }

    // 5. 通知栏气泡 + 战斗伤害 / 系统提示浮动消息锚点
    if app.studio.show_message_anchors {
        // 5a. 通知栏气泡（所有场景均显示）
        let (nox, noy) = doc.notification_badge_offset;
        let nx = (doc.desktop_w - nox - 36).clamp(0, (doc.desktop_w - 36).max(0));
        let ny = (doc.desktop_h - noy - 36).clamp(0, (doc.desktop_h - 36).max(0));
        let n_sel = matches!(app.studio.selected, Some(StudioSelectedTarget::NotificationBadge));
        let n_col = if n_sel {
            colors::accent()
        } else {
            gpui_kit::hsla(0.11, 0.85, 0.56, 1.0)
        };
        let n_rect = (nx, ny, 36, 36);
        canvas = canvas.child(
            div()
                .id("st-notif-badge")
                .absolute()
                .left(px(nx as f32 * scale))
                .top(px(ny as f32 * scale))
                .w(px((36.0 * scale).max(20.0)))
                .h(px((36.0 * scale).max(20.0)))
                .rounded(px(6.))
                .bg(n_col)
                .border_2()
                .border_color(colors::fg())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.studio.selected = Some(StudioSelectedTarget::NotificationBadge);
                    this.studio.drag = Some(StudioDragState {
                        target: StudioSelectedTarget::NotificationBadge,
                        mode: StudioDragMode::Move,
                        start_mouse_x: f32::from(ev.position.x),
                        start_mouse_y: f32::from(ev.position.y),
                        start_rect: n_rect,
                        moved: false,
                    });
                    cx.notify();
                }))
                .child(div().text_size(px(10.5)).text_color(colors::bg()).child("🔔")),
        );

        // 5b. 战斗伤害消息 & 系统提示消息（非进站态显示）
        if !matches!(scene, SimSceneMode::Station) {
            let msg_specs = [
                (
                    "st-msg-damage",
                    StudioSelectedTarget::DamageMessages,
                    &doc.damage_messages,
                    240i64,
                    38i64,
                    format!("⚔ 战斗伤害 · 字号{}", doc.damage_messages.font_size),
                    gpui_kit::hsla(0.05, 0.80, 0.56, 1.0),
                ),
                (
                    "st-msg-general",
                    StudioSelectedTarget::GeneralMessages,
                    &doc.general_messages,
                    240i64,
                    36i64,
                    format!("💬 系统提示 · 字号{}", doc.general_messages.font_size),
                    gpui_kit::hsla(0.56, 0.72, 0.58, 1.0),
                ),
            ];
            for (elem_id, tgt, cfg, mw, mh, lbl, base_col) in msg_specs {
                let mx = (doc.desktop_w / 2 + cfg.offset_x - mw / 2)
                    .clamp(0, (doc.desktop_w - mw).max(0));
                let my = cfg.pos_y.clamp(0, (doc.desktop_h - mh).max(0));
                let is_sel = app.studio.selected.as_ref() == Some(&tgt);
                let border = if is_sel { colors::accent() } else { base_col };
                let mut fill = border;
                fill.a = if is_sel { 0.42 } else { 0.24 };
                let start_rect = (mx, my, mw, mh);
                let tgt_c = tgt.clone();
                canvas = canvas.child(
                    div()
                        .id(elem_id)
                        .absolute()
                        .left(px(mx as f32 * scale))
                        .top(px(my as f32 * scale))
                        .w(px((mw as f32 * scale).max(76.0)))
                        .h(px((mh as f32 * scale).max(18.0)))
                        .rounded(px(3.))
                        .bg(fill)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.studio.selected = Some(tgt_c.clone());
                            this.studio.drag = Some(StudioDragState {
                                target: tgt_c.clone(),
                                mode: StudioDragMode::Move,
                                start_mouse_x: f32::from(ev.position.x),
                                start_mouse_y: f32::from(ev.position.y),
                                start_rect,
                                moved: false,
                            });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(8.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors::fg())
                                .child(lbl),
                        ),
                );
            }
        }
    }

    // 碰撞清单
    let mut collision_box = section(
        "实时碰撞与安全区检测",
        Some(
            format!("EXBuddy 叠层 {} 个", exbuddy_logical.len()).into(),
        ),
    );
    if collisions.is_empty() {
        collision_box = collision_box.child(
            div()
                .text_size(px(11.))
                .text_color(colors::ok())
                .child("当前场景无重叠碰撞！可自由切换「进站态 / 组队态」继续核验。"),
        );
    } else {
        for c in collisions.iter().take(6) {
            collision_box = collision_box.child(kv_row(
                format!("{} ↔ {}", c.a_label, c.b_label),
                format!("重叠 {} px²", c.overlap_area),
                Some(colors::bad()),
            ));
        }
    }

    // 右侧属性检视器
    let inspector = render_canvas_inspector(app, cx);

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(scene_btns)
                .child(layer_btns),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(canvas)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(colors::dim())
                                .child("操作：左键拖动移动 · 拖动右下角方块缩放 · 按住 Shift 临时取消磁吸 · 同标签夹窗口自动成组联动"),
                        )
                        .child(collision_box),
                )
                .child(inspector),
        )
}

fn render_canvas_inspector(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let mut panel = div().flex().flex_col().w(px(300.0)).gap(px(6.));

    // 选中对象详情
    let mut sel_card = section("选中窗口 / 浮窗精调", None);
    match &app.studio.selected {
        Some(StudioSelectedTarget::EveWindow(win_id)) => {
            if let Some(w) = app.studio.doc.windows.iter().find(|x| x.window_id == *win_id) {
                let wid = w.window_id.clone();
                let is_core = w.tier == SimWindowTier::Core;
                let stack_txt = w.stack_id.as_deref().filter(|s| !s.is_empty()).unwrap_or("独立窗口");
                let tier_txt = if is_core { "常驻核心窗" } else { "按需临时窗" };
                let tier_color = if is_core {
                    colors::info()
                } else {
                    gpui_kit::hsla(0.76, 0.52, 0.66, 1.0)
                };
                let wid_toggle_preview = wid.clone();
                sel_card = sel_card
                    .child(kv_row("窗口", format!("{} ({})", w.label_zh, w.window_id), Some(colors::accent2())))
                    .child(kv_row(
                        "分层 / 场景",
                        format!("{tier_txt} · {} · {}", w.category, w.visibility.label()),
                        Some(tier_color),
                    ))
                    .when(!w.desc_zh.is_empty(), |el| {
                        el.child(div().text_size(px(10.)).text_color(colors::dim()).child(w.desc_zh.clone()))
                    })
                    .child(kv_row("逻辑坐标", format!("({}, {})  {}×{}", w.eve_x, w.eve_y, w.eve_w, w.eve_h), None))
                    .when(is_core, |el| el.child(kv_row("当前标签夹", stack_txt.to_owned(), Some(colors::info()))))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.))
                            .child(nudge_btn("st-x-m", "X-10", wid.clone(), -10, 0, 0, 0, cx))
                            .child(nudge_btn("st-x-p", "X+10", wid.clone(), 10, 0, 0, 0, cx))
                            .child(nudge_btn("st-y-m", "Y-10", wid.clone(), 0, -10, 0, 0, cx))
                            .child(nudge_btn("st-y-p", "Y+10", wid.clone(), 0, 10, 0, 0, cx))
                            .child(nudge_btn("st-w-m", "W-10", wid.clone(), 0, 0, -10, 0, cx))
                            .child(nudge_btn("st-w-p", "W+10", wid.clone(), 0, 0, 10, 0, cx))
                            .child(nudge_btn("st-h-m", "H-10", wid.clone(), 0, 0, 0, -10, cx))
                            .child(nudge_btn("st-h-p", "H+10", wid.clone(), 0, 0, 0, 10, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.))
                            .pt(px(2.))
                            .when(is_core, |el| {
                                el.child(win_flag_btn("st-fl-open", "打开", w.open, wid.clone(), "open", cx))
                                    .child(win_flag_btn("st-fl-min", "最小化", w.minimized, wid.clone(), "min", cx))
                                    .child(win_flag_btn("st-fl-lock", "锁定", w.locked, wid.clone(), "lock", cx))
                            })
                            .child(win_flag_btn("st-fl-bg", "浅背景", w.light_bg, wid.clone(), "bg", cx))
                            .child(win_flag_btn("st-fl-cmp", "紧凑", w.compact, wid.clone(), "cmp", cx))
                            .child(
                                choice_button(
                                    "st-fl-preview",
                                    if is_core {
                                        if w.preview_on_canvas { "画布显示" } else { "画布暂隐" }
                                    } else if w.preview_on_canvas {
                                        "从画布隐藏"
                                    } else {
                                        "放上画布"
                                    },
                                    w.preview_on_canvas,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(win) = this
                                        .studio
                                        .doc
                                        .windows
                                        .iter_mut()
                                        .find(|x| x.window_id == wid_toggle_preview)
                                    {
                                        win.preview_on_canvas = !win.preview_on_canvas;
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(is_core, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(3.))
                                .pt(px(2.))
                                .child(stack_btn("st-stk-none", "拆出独立", wid.clone(), None, cx))
                                .child(stack_btn("st-stk-scan", "并入扫描夹 777", wid.clone(), Some("777"), cx))
                                .child(stack_btn("st-stk-chat", "并入聊天夹", wid.clone(), Some("ChatWindowStack"), cx)),
                        )
                    })
                    .when(!is_core, |el| {
                        el.child(
                            div()
                                .text_size(px(10.))
                                .text_color(colors::dim())
                                .pt(px(2.))
                                .child("按需临时窗：批量写入仅同步位置与大小，不会在登录时自动弹出"),
                        )
                    });
            }
        }
        Some(StudioSelectedTarget::ExBuddySlot(slot_id)) => {
            if let Some(s) = app
                .config
                .active_preset()
                .and_then(|p| p.slots.iter().find(|x| x.id == *slot_id))
            {
                let r = s.thumbnail_rect;
                sel_card = sel_card
                    .child(kv_row("EXBuddy 槽位", s.name.clone(), Some(colors::accent2())))
                    .child(kv_row("物理像素", format!("({}, {}) {}×{}", r.x, r.y, r.width, r.height), None))
                    .child(div().text_size(px(10.5)).text_color(colors::dim()).child("拖拽后自动同步保存至 config.json"));
            }
        }
        Some(StudioSelectedTarget::ExBuddyUtility) => {
            if let Some(u) = app.config.active_preset().map(|p| &p.utility_slot) {
                let r = u.rect;
                sel_card = sel_card
                    .child(kv_row("EXBuddy 功能窗", u.widget.label().to_owned(), Some(colors::accent2())))
                    .child(kv_row("物理像素", format!("({}, {}) {}×{}", r.x, r.y, r.width, r.height), None));
            }
        }
        Some(StudioSelectedTarget::TargetAnchor) => {
            let (rx, ry) = app.studio.doc.user.target_origin;
            let dw = app.studio.doc.desktop_w as f64;
            let dh = app.studio.doc.desktop_h as f64;
            let tx = (rx * dw).round() as i64;
            let ty = (ry * dh).round() as i64;
            let dir_txt = if rx > 0.5 { "向左展开" } else { "向右展开" };
            sel_card = sel_card
                .child(kv_row("对象", "⊕ 锁定目标锚点 (targetOrigin)".to_owned(), Some(colors::bad())))
                .child(kv_row("屏幕比例", format!("({rx:.3}, {ry:.3}) · {dir_txt}"), None))
                .child(kv_row("逻辑坐标", format!("({tx}, {ty})"), Some(colors::info())))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(3.))
                        .child(tgt_nudge("st-ta-xm", "X-10", -10, 0, cx))
                        .child(tgt_nudge("st-ta-xp", "X+10", 10, 0, cx))
                        .child(tgt_nudge("st-ta-ym", "Y-10", 0, -10, cx))
                        .child(tgt_nudge("st-ta-yp", "Y+10", 0, 10, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(3.))
                        .pt(px(2.))
                        .child(tgt_preset("st-ta-p1", "主号总览左", 0.694, 0.645, cx))
                        .child(tgt_preset("st-ta-p2", "右上总览左", 0.694, 0.18, cx))
                        .child(tgt_preset("st-ta-p3", "中上居中", 0.50, 0.16, cx)),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(colors::dim())
                        .child("位于账号级 core_user_*.dat，批量写入时自动对齐全部账号"),
                );
        }
        Some(StudioSelectedTarget::NotificationBadge) => {
            let (ox, oy) = app.studio.doc.notification_badge_offset;
            sel_card = sel_card
                .child(kv_row("对象", "🔔 通知栏气泡位置".to_owned(), Some(colors::warn())))
                .child(kv_row("右距 / 底距", format!("({ox}, {oy}) px"), Some(colors::info())))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(3.))
                        .child(notif_nudge("st-nb-xm", "左10", 10, 0, cx))
                        .child(notif_nudge("st-nb-xp", "右10", -10, 0, cx))
                        .child(notif_nudge("st-nb-ym", "上10", 0, 10, cx))
                        .child(notif_nudge("st-nb-yp", "下10", 0, -10, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(3.))
                        .pt(px(2.))
                        .child(notif_preset("st-nb-p1", "右下默认", 16, 16, cx))
                        .child(notif_preset("st-nb-p2", "主号船体左", 1327, 18, cx))
                        .child(notif_preset("st-nb-p3", "底部居中", 1006, 18, cx)),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(colors::dim())
                        .child("对应角色级 notifications.notification_badge_offset，拖拽即可定位"),
                );
        }
        Some(StudioSelectedTarget::DamageMessages) => {
            sel_card = render_floating_msg_inspector(
                sel_card,
                true,
                &app.studio.doc.damage_messages,
                cx,
            );
        }
        Some(StudioSelectedTarget::GeneralMessages) => {
            sel_card = render_floating_msg_inspector(
                sel_card,
                false,
                &app.studio.doc.general_messages,
                cx,
            );
        }
        None => {
            sel_card = sel_card.child(div().text_size(px(11.)).text_color(colors::dim()).child("点击左侧画布上的任意窗口开始编辑"));
        }
    }

    // 全局布局参数
    let global_card = section("全局界面参数", None)
        .child(setting_row(
            "Neocom 宽度",
            format!("{} px", app.studio.doc.neocom_width),
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(mini("st-neo-m", "-5").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.neocom_width = (this.studio.doc.neocom_width - 5).clamp(32, 96);
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini("st-neo-p", "+5").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.neocom_width = (this.studio.doc.neocom_width + 5).clamp(32, 96);
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ))
        .child(setting_row(
            "探针扫描器分离",
            "关闭嵌入星系图后可与定向扫描合并为标签夹",
            choice_button("st-probe-det", if !app.studio.doc.map_probe_embedded { "已分离" } else { "嵌入中" }, !app.studio.doc.map_probe_embedded)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.map_probe_embedded = !this.studio.doc.map_probe_embedded;
                    this.studio.dirty = true;
                    cx.notify();
                })),
        ))
        .child(setting_row(
            "定向扫描器分离",
            "独立弹出定向扫描器（mapDirectionPanelEmbedded）",
            choice_button("st-dir-det", if !app.studio.doc.map_direction_embedded { "已分离" } else { "嵌入中" }, !app.studio.doc.map_direction_embedded)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.map_direction_embedded = !this.studio.doc.map_direction_embedded;
                    this.studio.dirty = true;
                    cx.notify();
                })),
        ))
        .child(setting_row(
            "船体 HUD 水平偏移",
            format!("{:+} px", app.studio.doc.ship_ui_left_offset),
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(mini("st-hud-m", "-20").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.ship_ui_left_offset =
                        (this.studio.doc.ship_ui_left_offset - 20).clamp(-600, 600);
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini("st-hud-0", "归中").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.ship_ui_left_offset = 0;
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini("st-hud-p", "+20").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.ship_ui_left_offset =
                        (this.studio.doc.ship_ui_left_offset + 20).clamp(-600, 600);
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ))
        .child(setting_row(
            "批量锁定常驻窗",
            "防止多开时误拖（windows.lockedWindows）",
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(mini("st-lock-all", "全部锁定").on_click(cx.listener(|this, _, _, cx| {
                    for w in &mut this.studio.doc.windows {
                        if w.tier == SimWindowTier::Core {
                            w.locked = true;
                        }
                    }
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini("st-unlock-all", "全部解锁").on_click(cx.listener(|this, _, _, cx| {
                    for w in &mut this.studio.doc.windows {
                        if w.tier == SimWindowTier::Core {
                            w.locked = false;
                        }
                    }
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ));

    // 受管窗口快选清单（分为「常驻核心窗 / 按需临时窗」双页签）
    let core_wins: Vec<&SimWindow> = app
        .studio
        .doc
        .windows
        .iter()
        .filter(|w| w.tier == SimWindowTier::Core)
        .collect();
    let on_demand_wins: Vec<&SimWindow> = app
        .studio
        .doc
        .windows
        .iter()
        .filter(|w| w.tier == SimWindowTier::OnDemand)
        .collect();
    let core_count = core_wins.len();
    let on_demand_count = on_demand_wins.len();
    let on_demand_shown = on_demand_wins.iter().filter(|w| w.preview_on_canvas).count();

    let list_tab = app.studio.window_list_tab;
    let on_demand_tab_label = if on_demand_shown > 0 {
        format!("按需临时窗 ({on_demand_count} · {on_demand_shown}上画布)")
    } else {
        format!("按需临时窗 ({on_demand_count})")
    };

    let mut win_list = section("受管窗口分层清单", None).child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(3.))
            .pb(px(2.))
            .child(
                choice_button(
                    "st-wtab-core",
                    format!("常驻核心窗 ({core_count})"),
                    list_tab == StudioWindowListTab::Core,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.studio.window_list_tab = StudioWindowListTab::Core;
                    cx.notify();
                })),
            )
            .child(
                choice_button(
                    "st-wtab-ondemand",
                    on_demand_tab_label,
                    list_tab == StudioWindowListTab::OnDemand,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.studio.window_list_tab = StudioWindowListTab::OnDemand;
                    cx.notify();
                })),
            ),
    );

    match list_tab {
        StudioWindowListTab::Core => {
            let ta_sel = matches!(app.studio.selected, Some(StudioSelectedTarget::TargetAnchor));
            win_list = win_list
                .child(
                    div()
                        .id("st-list-target-anchor")
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py(px(2.))
                        .px(px(4.))
                        .rounded(px(2.))
                        .when(ta_sel, |el| el.bg(colors::panel2()))
                        .hover(|s| s.bg(colors::panel2()))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.studio.selected = Some(StudioSelectedTarget::TargetAnchor);
                            cx.notify();
                        }))
                        .child(div().text_size(px(10.5)).text_color(colors::bad()).child("⊕ 锁定目标锚点"))
                        .child(div().text_size(px(10.)).text_color(colors::info()).child("锚")),
                )
                .child(anchor_quick_row(
                    "st-list-notif-badge",
                    "🔔 通知栏气泡位置",
                    "锚",
                    colors::warn(),
                    StudioSelectedTarget::NotificationBadge,
                    app.studio.selected.as_ref(),
                    cx,
                ))
                .child(anchor_quick_row(
                    "st-list-msg-dmg",
                    "⚔ 战斗伤害消息",
                    "锚",
                    gpui_kit::hsla(0.05, 0.80, 0.56, 1.0),
                    StudioSelectedTarget::DamageMessages,
                    app.studio.selected.as_ref(),
                    cx,
                ))
                .child(anchor_quick_row(
                    "st-list-msg-gen",
                    "💬 系统提示消息",
                    "锚",
                    gpui_kit::hsla(0.56, 0.72, 0.58, 1.0),
                    StudioSelectedTarget::GeneralMessages,
                    app.studio.selected.as_ref(),
                    cx,
                ));
            for w in core_wins {
                let wid_sel = w.window_id.clone();
                let wid_eye = w.window_id.clone();
                let is_sel = matches!(
                    &app.studio.selected,
                    Some(StudioSelectedTarget::EveWindow(id)) if id == &w.window_id
                );
                let shown = w.preview_on_canvas;
                let eye_txt = if shown { "显" } else { "隐" };
                let eye_color = if shown { colors::ok() } else { colors::dim() };
                win_list = win_list.child(
                    div()
                        .id(SharedString::from(format!("st-list-{}", w.window_id)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .py(px(2.))
                        .px(px(4.))
                        .rounded(px(2.))
                        .when(is_sel, |el| el.bg(colors::panel2()))
                        .hover(|s| s.bg(colors::panel2()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(win) = this
                                .studio
                                .doc
                                .windows
                                .iter_mut()
                                .find(|x| x.window_id == wid_sel)
                            {
                                win.preview_on_canvas = true;
                            }
                            this.studio.selected =
                                Some(StudioSelectedTarget::EveWindow(wid_sel.clone()));
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(if shown { colors::fg() } else { colors::dim() })
                                        .child(w.label_zh.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(colors::dim())
                                        .child(w.visibility.label()),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("st-eye-{}", w.window_id)))
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(2.))
                                .border_1()
                                .border_color(if shown { colors::line2() } else { colors::line() })
                                .text_size(px(9.5))
                                .text_color(eye_color)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(win) = this
                                        .studio
                                        .doc
                                        .windows
                                        .iter_mut()
                                        .find(|x| x.window_id == wid_eye)
                                    {
                                        win.preview_on_canvas = !win.preview_on_canvas;
                                    }
                                    cx.notify();
                                }))
                                .child(eye_txt),
                        ),
                );
            }
        }
        StudioWindowListTab::OnDemand => {
            win_list = win_list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .pb(px(2.))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(colors::dim())
                            .child("默认不上画布，点选即可单独排版"),
                    )
                    .when(on_demand_shown > 0, |el| {
                        el.child(mini("st-od-hide-all", "全部隐藏").on_click(cx.listener(
                            |this, _, _, cx| {
                                for w in &mut this.studio.doc.windows {
                                    if w.tier == SimWindowTier::OnDemand {
                                        w.preview_on_canvas = false;
                                    }
                                }
                                cx.notify();
                            },
                        )))
                    }),
            );
            if on_demand_wins.is_empty() {
                win_list = win_list.child(
                    div()
                        .text_size(px(10.))
                        .text_color(colors::dim())
                        .py(px(4.))
                        .child("当前角色 .dat 中尚未记录临时功能窗，在游戏里打开过市场/装配等窗口后重新读取即可出现在此。"),
                );
            } else {
                for w in on_demand_wins {
                    let wid_sel = w.window_id.clone();
                    let wid_tog = w.window_id.clone();
                    let is_sel = matches!(
                        &app.studio.selected,
                        Some(StudioSelectedTarget::EveWindow(id)) if id == &w.window_id
                    );
                    let shown = w.preview_on_canvas;
                    let pill_bg = if shown {
                        gpui_kit::hsla(0.76, 0.42, 0.30, 0.9)
                    } else {
                        colors::panel()
                    };
                    let pill_fg = if shown {
                        gpui_kit::hsla(0.76, 0.72, 0.85, 1.0)
                    } else {
                        colors::muted()
                    };
                    win_list = win_list.child(
                        div()
                            .id(SharedString::from(format!("st-list-{}", w.window_id)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .py(px(2.))
                            .px(px(4.))
                            .rounded(px(2.))
                            .when(is_sel, |el| el.bg(colors::panel2()))
                            .hover(|s| s.bg(colors::panel2()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(win) = this
                                    .studio
                                    .doc
                                    .windows
                                    .iter_mut()
                                    .find(|x| x.window_id == wid_sel)
                                {
                                    win.preview_on_canvas = true;
                                }
                                this.studio.selected =
                                    Some(StudioSelectedTarget::EveWindow(wid_sel.clone()));
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(if shown { colors::fg() } else { colors::muted() })
                                            .child(w.label_zh.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(colors::dim())
                                            .child(w.category.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("st-od-tog-{}", w.window_id)))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(2.))
                                    .bg(pill_bg)
                                    .border_1()
                                    .border_color(if shown {
                                        gpui_kit::hsla(0.76, 0.52, 0.66, 1.0)
                                    } else {
                                        colors::line()
                                    })
                                    .text_size(px(9.5))
                                    .text_color(pill_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(win) = this
                                            .studio
                                            .doc
                                            .windows
                                            .iter_mut()
                                            .find(|x| x.window_id == wid_tog)
                                        {
                                            win.preview_on_canvas = !win.preview_on_canvas;
                                        }
                                        cx.notify();
                                    }))
                                    .child(if shown { "预览中" } else { "上画布" }),
                            ),
                    );
                }
            }
        }
    }

    panel = panel.child(sel_card).child(global_card).child(win_list);
    panel
}

fn anchor_quick_row(
    id: &'static str,
    label: &'static str,
    badge: &'static str,
    color: gpui_kit::Hsla,
    target: StudioSelectedTarget,
    selected: Option<&StudioSelectedTarget>,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let is_sel = selected == Some(&target);
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .py(px(2.))
        .px(px(4.))
        .rounded(px(2.))
        .when(is_sel, |el| el.bg(colors::panel2()))
        .hover(|s| s.bg(colors::panel2()))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.studio.show_message_anchors = true;
            this.studio.selected = Some(target.clone());
            cx.notify();
        }))
        .child(div().text_size(px(10.5)).text_color(color).child(label))
        .child(div().text_size(px(10.)).text_color(colors::info()).child(badge))
}

fn notif_nudge(
    id: &'static str,
    label: &'static str,
    dx: i64,
    dy: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        let (ox, oy) = this.studio.doc.notification_badge_offset;
        this.studio.doc.notification_badge_offset = (
            (ox + dx).clamp(0, this.studio.doc.desktop_w),
            (oy + dy).clamp(0, this.studio.doc.desktop_h),
        );
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn notif_preset(
    id: &'static str,
    label: &'static str,
    ox: i64,
    oy: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        this.studio.doc.notification_badge_offset = (ox, oy);
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn render_floating_msg_inspector(
    card: gpui_kit::Div,
    is_damage: bool,
    cfg: &exbuddy_settings::FloatingMessageConfig,
    cx: &mut Context<ExBuddyApp>,
) -> gpui_kit::Div {
    let title = if is_damage {
        "⚔ 战斗伤害浮动消息 (damageMessages_config)"
    } else {
        "💬 系统提示浮动消息 (generalMessages_config)"
    };
    let color = if is_damage {
        gpui_kit::hsla(0.05, 0.80, 0.56, 1.0)
    } else {
        gpui_kit::hsla(0.56, 0.72, 0.58, 1.0)
    };
    let prefix = if is_damage { "dmg" } else { "gen" };
    let (def_ox, def_y) = if is_damage { (-7, 519) } else { (-254, 888) };

    let mut size_row = div().flex().flex_row().flex_wrap().gap(px(3.));
    for sz in [9i64, 11, 13, 15, 18] {
        size_row = size_row.child(
            choice_button(
                SharedString::from(format!("st-{prefix}-sz-{sz}")),
                format!("{sz}"),
                cfg.font_size == sz,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let target = if is_damage {
                    &mut this.studio.doc.damage_messages
                } else {
                    &mut this.studio.doc.general_messages
                };
                target.font_size = sz;
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }

    let mut align_row = div().flex().flex_row().gap(px(3.));
    for (val, lbl) in [("left", "左对齐"), ("center", "居中"), ("right", "右对齐")] {
        align_row = align_row.child(
            choice_button(
                SharedString::from(format!("st-{prefix}-al-{val}")),
                lbl,
                cfg.align == val,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let target = if is_damage {
                    &mut this.studio.doc.damage_messages
                } else {
                    &mut this.studio.doc.general_messages
                };
                target.align = val.to_owned();
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }

    card.child(kv_row("对象", title.to_owned(), Some(color)))
        .child(kv_row("中心偏移 / Y", format!("({:+}, {}) px", cfg.offset_x, cfg.pos_y), Some(colors::info())))
        .child(setting_row("字号", format!("{}", cfg.font_size), size_row))
        .child(setting_row("对齐", cfg.align.clone(), align_row))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(3.))
                .child(msg_nudge(format!("st-{prefix}-xm"), "X-10", is_damage, -10, 0, cx))
                .child(msg_nudge(format!("st-{prefix}-xp"), "X+10", is_damage, 10, 0, cx))
                .child(msg_nudge(format!("st-{prefix}-ym"), "Y-10", is_damage, 0, -10, cx))
                .child(msg_nudge(format!("st-{prefix}-yp"), "Y+10", is_damage, 0, 10, cx))
                .child(mini(SharedString::from(format!("st-{prefix}-rst")), "主号默认").on_click(
                    cx.listener(move |this, _, _, cx| {
                        let target = if is_damage {
                            &mut this.studio.doc.damage_messages
                        } else {
                            &mut this.studio.doc.general_messages
                        };
                        target.font_size = 11;
                        target.align = "center".to_owned();
                        target.offset_x = def_ox;
                        target.pos_y = def_y;
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                )),
        )
}

fn msg_nudge(
    id: String,
    label: &'static str,
    is_damage: bool,
    dx: i64,
    dy: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(SharedString::from(id), label).on_click(cx.listener(move |this, _, _, cx| {
        let max_h = this.studio.doc.desktop_h;
        let target = if is_damage {
            &mut this.studio.doc.damage_messages
        } else {
            &mut this.studio.doc.general_messages
        };
        target.offset_x = (target.offset_x + dx).clamp(-1200, 1200);
        target.pos_y = (target.pos_y + dy).clamp(0, max_h);
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn tgt_nudge(
    id: &'static str,
    label: &'static str,
    dx: i64,
    dy: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        let dw = this.studio.doc.desktop_w.max(1) as f64;
        let dh = this.studio.doc.desktop_h.max(1) as f64;
        let (rx, ry) = this.studio.doc.user.target_origin;
        this.studio.doc.user.target_origin = (
            (rx + dx as f64 / dw).clamp(0.02, 0.98),
            (ry + dy as f64 / dh).clamp(0.02, 0.98),
        );
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn tgt_preset(
    id: &'static str,
    label: &'static str,
    rx: f64,
    ry: f64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        this.studio.doc.user.target_origin = (rx, ry);
        this.studio.dirty = true;
        cx.notify();
    }))
}

#[allow(clippy::too_many_arguments)]
fn nudge_btn(
    id: &'static str,
    label: &'static str,
    win_id: String,
    dx: i64,
    dy: i64,
    dw: i64,
    dh: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        let stk = this
            .studio
            .doc
            .windows
            .iter()
            .find(|w| w.window_id == win_id)
            .filter(|w| w.tier == SimWindowTier::Core)
            .and_then(|w| w.stack_id.clone())
            .filter(|s| !s.is_empty());
        let max_w = this.studio.doc.desktop_w;
        let max_h = this.studio.doc.desktop_h;
        for w in &mut this.studio.doc.windows {
            if w.window_id == win_id || (stk.is_some() && w.stack_id == stk) {
                w.eve_x = (w.eve_x + dx).clamp(0, max_w);
                w.eve_y = (w.eve_y + dy).clamp(0, max_h);
                w.eve_w = (w.eve_w + dw).clamp(80, max_w);
                w.eve_h = (w.eve_h + dh).clamp(60, max_h);
            }
        }
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn win_flag_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    win_id: String,
    kind: &'static str,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    choice_button(id, label, active).on_click(cx.listener(move |this, _, _, cx| {
        if let Some(w) = this.studio.doc.windows.iter_mut().find(|x| x.window_id == win_id) {
            match kind {
                "open" => w.open = !w.open,
                "min" => w.minimized = !w.minimized,
                "lock" => w.locked = !w.locked,
                "bg" => w.light_bg = !w.light_bg,
                "cmp" => w.compact = !w.compact,
                _ => {}
            }
            this.studio.dirty = true;
        }
        cx.notify();
    }))
}

fn stack_btn(
    id: &'static str,
    label: &'static str,
    win_id: String,
    target_stack: Option<&'static str>,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    mini(id, label).on_click(cx.listener(move |this, _, _, cx| {
        let copy_rect = target_stack.and_then(|sid| {
            this.studio
                .doc
                .windows
                .iter()
                .find(|w| w.stack_id.as_deref() == Some(sid) || w.window_id == sid)
                .map(|w| (w.eve_x, w.eve_y, w.eve_w, w.eve_h))
        });
        if let Some(w) = this.studio.doc.windows.iter_mut().find(|x| x.window_id == win_id) {
            w.stack_id = target_stack.map(str::to_owned);
            if let Some((x, y, ww, hh)) = copy_rect {
                w.eve_x = x;
                w.eve_y = y;
                w.eve_w = ww;
                w.eve_h = hh;
            }
            if win_id == "probeScannerWindow" && target_stack.is_some() {
                this.studio.doc.map_probe_embedded = false;
            }
            this.studio.dirty = true;
        }
        cx.notify();
    }))
}

/// 配置工作台子页签：「2 · 总览与多窗分屏」（支持大团战 10+ 独立总览窗编排、自定义预设过滤与 ESI 词典同步）。
fn render_overview_tab(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let cache = &app.studio.groups_cache;
    let user = &app.studio.doc.user;
    let selected_preset_for_new = user
        .ov_presets
        .get(app.studio.selected_ov_preset_idx)
        .map(|p| p.name.clone())
        .or_else(|| {
            user.ov_presets
                .iter()
                .find(|p| !p.name.starts_with("DefaultPreset_"))
                .map(|p| p.name.clone())
        })
        .unwrap_or_else(|| "PVP通用".to_owned());

    // 收集全部预设中出现但未收录在本地词典里的未知实体组 ID
    let unknown_ids: Vec<i64> = {
        let mut s = HashSet::new();
        for p in &user.ov_presets {
            for &gid in &p.groups {
                if !cache.groups.contains_key(&gid) {
                    s.insert(gid);
                }
            }
        }
        let mut v: Vec<i64> = s.into_iter().collect();
        v.sort_unstable();
        v
    };

    let sync_label = if app.studio.esi_syncing {
        "正在同步 ESI...".to_owned()
    } else if unknown_ids.is_empty() {
        "同步 ESI 中文词典".to_owned()
    } else {
        format!("ESI 解析 {} 个未知 ID", unknown_ids.len())
    };
    let unk_for_cmd = unknown_ids.clone();

    let mut effective_buckets: Vec<Vec<i64>> = user.ov_tabs_by_window.clone();
    if effective_buckets.is_empty() && !user.ov_tabs.is_empty() {
        effective_buckets.push(user.ov_tabs.iter().map(|t| t.tab_id).collect());
    }
    let total_windows = effective_buckets.len().max(1);
    let total_tabs = user.ov_tabs.len();

    // 卡片 ①：多总览窗口拆分与大团战编排（对应 tabsByWindowInstanceID + overview_1..N）
    let mut tabs_card = section(
        "多总览窗口拆分与大团战编排（最多 20 标签 / 十几个独立小窗）",
        Some(
            format!("{total_windows} 个独立总览窗 · {total_tabs} / 20 个标签").into(),
        ),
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
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(
                        mini_primary("ov-fleet-10", "一键大团战 10 窗模板").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.studio.doc.apply_fleet_warfare_multi_overview_template();
                                this.studio.dirty = true;
                                this.studio.apply_overview = true;
                                this.studio.apply_window_layout = true;
                                this.status_notice = Some((
                                    "已生成 10 窗大团战专盯目标总览并在画布铺排，可另存为独立方案或前往第 5 页下发".to_owned(),
                                    false,
                                ));
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        mini("ov-split-all", "全标签拆成独立窗").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.studio.doc.split_all_tabs_to_individual_windows();
                                this.studio.dirty = true;
                                this.studio.apply_overview = true;
                                this.status_notice = Some((
                                    format!(
                                        "已将全部 {} 个标签拆分为独立总览窗并自动铺排",
                                        this.studio.doc.user.ov_tabs_by_window.len()
                                    ),
                                    false,
                                ));
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        mini("ov-merge-all", "合并回单总览窗").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.studio.doc.merge_all_overview_windows_to_main();
                                this.studio.dirty = true;
                                this.studio.apply_overview = true;
                                this.status_notice =
                                    Some(("已合并全部标签回主总览窗 (overview)".to_owned(), false));
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        mini("ov-tile-goto-canvas", "铺排到画布并查看").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.studio.doc.tile_overview_windows_on_canvas(0);
                                this.studio.dirty = true;
                                this.studio.tab = StudioTab::Canvas;
                                cx.notify();
                            },
                        )),
                    )
                    .child({
                        let preset_for_add = selected_preset_for_new.clone();
                        mini("ov-add-win", "+ 用选中预设新建独立窗").on_click(cx.listener(
                            move |this, _, _, cx| {
                                let short_name = preset_for_add
                                    .chars()
                                    .take(6)
                                    .collect::<String>();
                                match this.studio.doc.add_overview_tab(
                                    short_name,
                                    preset_for_add.clone(),
                                    "_BracketFilterShowAll".to_owned(),
                                    true,
                                ) {
                                    Ok(_) => {
                                        this.studio.dirty = true;
                                        this.studio.apply_overview = true;
                                        this.studio.doc.tile_overview_windows_on_canvas(0);
                                        this.status_notice = Some((
                                            format!("已基于「{preset_for_add}」新建独立总览窗并自动铺排"),
                                            false,
                                        ));
                                    }
                                    Err(err) => this.status_notice = Some((err, true)),
                                }
                                cx.notify();
                            },
                        ))
                    }),
            )
            .child(
                mini("ov-esi-sync", sync_label).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.studio.esi_syncing {
                        this.studio.esi_syncing = true;
                        this.emit_command(UiCommand::SyncEveGroupsEsi {
                            extra_unknown_ids: unk_for_cmd.clone(),
                        });
                        cx.notify();
                    }
                })),
            ),
    );

    if user.ov_tabs.is_empty() {
        tabs_card = tabs_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("当前草稿暂无总览标签；可点上方「一键大团战 10 窗模板」快速生成，或在顶栏「从本机导入」读取现有账号。"),
        );
    } else {
        for (win_idx, bucket) in effective_buckets.iter().enumerate() {
            let win_id = exbuddy_settings::overview_window_id(win_idx);
            let rect_text = app
                .studio
                .doc
                .windows
                .iter()
                .find(|w| w.window_id == win_id)
                .map(|w| format!("({}, {}) {}×{}", w.eve_x, w.eve_y, w.eve_w, w.eve_h))
                .unwrap_or_else(|| "待生成坐标".to_owned());
            let win_id_sel = win_id.clone();

            let mut tab_items = div().flex().flex_row().flex_wrap().gap(px(4.));
            for &tid in bucket {
                let Some(tab) = user.ov_tabs.iter().find(|t| t.tab_id == tid) else {
                    continue;
                };
                let target_name = tab.overview_preset.clone();
                let target_idx = user.ov_presets.iter().position(|p| p.name == target_name);
                let is_cur =
                    target_idx.is_some() && target_idx == Some(app.studio.selected_ov_preset_idx);
                let can_split_this = bucket.len() > 1 && effective_buckets.len() < 20;
                let can_merge_main = win_idx > 0;
                let can_remove = total_tabs > 1;

                tab_items = tab_items.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .px(px(6.))
                        .py(px(3.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if is_cur { colors::accent() } else { colors::line2() })
                        .bg(if is_cur { colors::selected() } else { colors::panel2() })
                        .child(
                            div()
                                .id(SharedString::from(format!("ov-gtab-{}", tab.tab_id)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pos) = this
                                        .studio
                                        .doc
                                        .user
                                        .ov_presets
                                        .iter()
                                        .position(|p| p.name == target_name)
                                    {
                                        this.studio.selected_ov_preset_idx = pos;
                                        if target_name.starts_with("DefaultPreset_") {
                                            this.studio.show_default_ov_presets = true;
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_cur {
                                            colors::accent2()
                                        } else {
                                            colors::fg()
                                        })
                                        .child(tab.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(colors::dim())
                                        .child(format!(
                                            "预设: {}",
                                            if tab.overview_preset.is_empty() {
                                                "无"
                                            } else {
                                                tab.overview_preset.as_str()
                                            }
                                        )),
                                ),
                        )
                        .when(can_split_this, |el| {
                            el.child(
                                mini(
                                    SharedString::from(format!("ov-sp-{tid}")),
                                    "拆成新窗",
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.studio.doc.move_overview_tab_to_window(tid, None);
                                    this.studio.dirty = true;
                                    this.studio.apply_overview = true;
                                    cx.notify();
                                })),
                            )
                        })
                        .when(can_merge_main, |el| {
                            el.child(
                                mini(
                                    SharedString::from(format!("ov-mg-{tid}")),
                                    "并回 #1",
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.studio.doc.move_overview_tab_to_window(tid, Some(0));
                                    this.studio.dirty = true;
                                    this.studio.apply_overview = true;
                                    cx.notify();
                                })),
                            )
                        })
                        .when(can_remove, |el| {
                            el.child(
                                mini(SharedString::from(format!("ov-rm-{tid}")), "×").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.studio.doc.remove_overview_tab(tid);
                                        this.studio.dirty = true;
                                        cx.notify();
                                    }),
                                ),
                            )
                        }),
                );
            }

            tabs_card = tabs_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(colors::line())
                    .bg(colors::bg())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(status_tag(
                                        format!("总览窗 #{} ({win_id})", win_idx + 1),
                                        if win_idx == 0 {
                                            colors::accent2()
                                        } else {
                                            colors::info()
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(colors::dim())
                                            .child(rect_text),
                                    ),
                            )
                            .child(
                                mini(
                                    SharedString::from(format!("ov-sel-w-{win_idx}")),
                                    "在画布选中",
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.studio.selected =
                                        Some(StudioSelectedTarget::EveWindow(win_id_sel.clone()));
                                    this.studio.tab = StudioTab::Canvas;
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(tab_items),
            );
        }
    }

    // 卡片 ②：自定义总览预设（默认隐藏 36 个游戏内置 DefaultPreset_* 噪音）
    let custom_indices: Vec<usize> = user
        .ov_presets
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.name.starts_with("DefaultPreset_"))
        .map(|(i, _)| i)
        .collect();
    let default_indices: Vec<usize> = user
        .ov_presets
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name.starts_with("DefaultPreset_"))
        .map(|(i, _)| i)
        .collect();

    let effective_idx = if !app.studio.show_default_ov_presets
        && user
            .ov_presets
            .get(app.studio.selected_ov_preset_idx)
            .is_some_and(|p| p.name.starts_with("DefaultPreset_"))
    {
        custom_indices
            .first()
            .copied()
            .unwrap_or(app.studio.selected_ov_preset_idx)
    } else {
        app.studio.selected_ov_preset_idx
    };

    let mut preset_pills = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &idx in &custom_indices {
        let p = &user.ov_presets[idx];
        preset_pills = preset_pills.child(
            choice_button(
                SharedString::from(format!("st-ovp-{idx}")),
                format!("{} ({})", p.name, p.groups.len()),
                effective_idx == idx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.selected_ov_preset_idx = idx;
                cx.notify();
            })),
        );
    }
    if app.studio.show_default_ov_presets {
        for &idx in &default_indices {
            let p = &user.ov_presets[idx];
            preset_pills = preset_pills.child(
                choice_button(
                    SharedString::from(format!("st-ovp-{idx}")),
                    format!("[默认] {} ({})", p.name, p.groups.len()),
                    effective_idx == idx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.studio.selected_ov_preset_idx = idx;
                    cx.notify();
                })),
            );
        }
    }

    let mut cat_tabs = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &(cat_id, cat_name) in CORE_CATEGORIES {
        let label = cache
            .categories
            .get(&cat_id)
            .map(|c| c.name.as_str())
            .unwrap_or(cat_name);
        cat_tabs = cat_tabs.child(
            choice_button(
                SharedString::from(format!("st-cat-{cat_id}")),
                label.to_owned(),
                app.studio.selected_ov_category_id == cat_id,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.selected_ov_category_id = cat_id;
                cx.notify();
            })),
        );
    }
    cat_tabs = cat_tabs.child(
        choice_button(
            "st-cat-0",
            format!("未知/其他ID ({})", unknown_ids.len()),
            app.studio.selected_ov_category_id == 0,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.studio.selected_ov_category_id = 0;
            cx.notify();
        })),
    );

    let mut preset_card = section(
        "自定义总览预设与实体组筛选（无损保留全部未知 GroupID）",
        Some(format!("{} 套自定义", custom_indices.len()).into()),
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
                    .child("默认仅显示你的自定义预设；游戏内置 DefaultPreset_* 已自动收起。"),
            )
            .when(!default_indices.is_empty(), |el| {
                el.child(
                    choice_button(
                        "ov-toggle-defaults",
                        format!(
                            "{}内置 DefaultPreset ({})",
                            if app.studio.show_default_ov_presets {
                                "隐藏"
                            } else {
                                "显示"
                            },
                            default_indices.len()
                        ),
                        app.studio.show_default_ov_presets,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.studio.show_default_ov_presets = !this.studio.show_default_ov_presets;
                        cx.notify();
                    })),
                )
            }),
    )
    .child(preset_pills)
    .child(cat_tabs);

    if let Some(pm) = user.ov_presets.get(effective_idx) {
        let cat_id = app.studio.selected_ov_category_id;
        let present: HashSet<i64> = pm.groups.iter().copied().collect();
        let display_ids: Vec<i64> = if cat_id == 0 {
            pm.groups
                .iter()
                .copied()
                .filter(|id| !cache.groups.contains_key(id))
                .collect()
        } else {
            cache
                .categories
                .get(&cat_id)
                .map(|c| c.group_ids.clone())
                .unwrap_or_default()
        };

        if cat_id > 0 {
            let total = display_ids.len();
            let checked = display_ids.iter().filter(|id| present.contains(id)).count();
            let missing = audit_preset_missing_in_category(&pm.groups, cache, cat_id);
            preset_card = preset_card.child(
                div()
                    .text_size(px(10.5))
                    .text_color(colors::muted())
                    .child(format!("本分类已勾选 {checked} / {total} 项")),
            );
            // 仅当该预设在该分类已覆盖 ≥50% 实体时才温和提示可能的新版漏网实体，避免误报航行/挖矿/打捞
            if total >= 4 && checked * 2 >= total && !missing.is_empty() {
                let sample_names = missing
                    .iter()
                    .take(5)
                    .map(|&id| cache.group_label(id))
                    .collect::<Vec<_>>()
                    .join("、");
                let suffix = if missing.len() > 5 { " 等" } else { "" };
                let missing_c = missing.clone();
                preset_card = preset_card.child(setting_row(
                    format!("本分类覆盖度较高，有 {} 项未勾选", missing.len()),
                    format!("未勾选：{sample_names}{suffix}（若为新版新增船型可一键补齐）。"),
                    mini_primary("st-fill-missing", "一键补齐").on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(p) = this.studio.doc.user.ov_presets.get_mut(effective_idx) {
                                for &id in &missing_c {
                                    if !p.groups.contains(&id) {
                                        p.groups.push(id);
                                    }
                                }
                                p.groups.sort_unstable();
                                this.studio.dirty = true;
                            }
                            cx.notify();
                        },
                    )),
                ));
            }
        }

        let mut chips = div().flex().flex_row().flex_wrap().gap(px(3.)).pt(px(2.));
        for gid in display_ids.into_iter().take(120) {
            let checked = present.contains(&gid);
            let label = format!("{} ({gid})", cache.group_label(gid));
            chips = chips.child(
                choice_button(
                    SharedString::from(format!("st-gid-{gid}")),
                    label,
                    checked,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(p) = this.studio.doc.user.ov_presets.get_mut(effective_idx) {
                        if let Some(pos) = p.groups.iter().position(|&x| x == gid) {
                            p.groups.remove(pos);
                        } else {
                            p.groups.push(gid);
                            p.groups.sort_unstable();
                        }
                        this.studio.dirty = true;
                    }
                    cx.notify();
                })),
            );
        }
        preset_card = preset_card.child(chips);

        let mut st_chips = div().flex().flex_row().flex_wrap().gap(px(3.)).pt(px(3.));
        let mut all_states: Vec<i64> = pm
            .filtered_states
            .iter()
            .chain(pm.always_shown_states.iter())
            .copied()
            .collect();
        all_states.sort_unstable();
        all_states.dedup();
        for sid in all_states {
            let always = pm.always_shown_states.contains(&sid);
            st_chips = st_chips.child(status_tag(
                format!("{}{}", if always { "★ " } else { "隐藏 " }, overview_state_label(sid)),
                if always { colors::ok() } else { colors::muted() },
            ));
        }
        preset_card = preset_card.child(st_chips);
    } else {
        preset_card = preset_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("当前账号尚未包含自定义总览预设"),
        );
    }

    // 卡片 ③：总览全局选项与显示列
    let mut cols_row = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &(col_id, col_zh) in OVERVIEW_COLUMNS {
        let on = user.ov_columns.iter().any(|c| c.eq_ignore_ascii_case(col_id));
        cols_row = cols_row.child(
            choice_button(SharedString::from(format!("st-col-{col_id}")), col_zh, on).on_click(
                cx.listener(move |this, _, _, cx| {
                    let cols = &mut this.studio.doc.user.ov_columns;
                    if let Some(pos) = cols.iter().position(|c| c.eq_ignore_ascii_case(col_id)) {
                        cols.remove(pos);
                    } else {
                        cols.push(col_id.to_owned());
                    }
                    this.studio.dirty = true;
                    cx.notify();
                }),
            ),
        );
    }

    let globals_card = section(
        "总览全局选项与显示列",
        Some(format!("当前显示: {} 列", user.ov_columns.len()).into()),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(3.))
            .child(ov_global_btn("st-ov-cross", "目标十字准星", user.ov_target_crosshair, "cross", cx))
            .child(ov_global_btn("st-ov-corp", "隐藏军团简称", user.ov_hide_corp_ticker, "corp", cx))
            .child(ov_global_btn("st-ov-small", "使用小字", user.ov_use_small_text, "small", cx))
            .child(ov_global_btn("st-ov-bc", "广播置顶", user.ov_broadcasts_to_top, "bc", cx))
            .child(ov_global_btn("st-ov-tac", "战术视角", user.ov_view_tactical, "tac", cx))
            .child(ov_global_btn("st-ov-rng", "射程内高亮", user.ov_show_in_target_range, "rng", cx))
            .child(ov_global_btn("st-ov-dmg", "显示最高伤害来源", user.ov_show_biggest_damage, "dmg", cx)),
    )
    .child(cols_row)
    .child(
        div()
            .text_size(px(10.5))
            .text_color(colors::dim())
            .child(format!(
                "已启用顺序：{}",
                user.ov_columns
                    .iter()
                    .map(|c| overview_column_label(c))
                    .collect::<Vec<_>>()
                    .join(" → ")
            )),
    );

    // 卡片 ④：本机只读总览 YAML 导入包 & 一键跳转下发
    let overview_dir = app.env_report.overview_dir.path.clone();
    let mut apply_card = section(
        "本机 EVE 总览导入/导出包（只读参考）",
        Some(
            if cache.updated_at.is_empty() {
                format!("词典内置 {} 项", cache.groups.len())
            } else {
                format!("词典 {} 项 · {}", cache.groups.len(), cache.updated_at)
            }
            .into(),
        ),
    )
    .child(setting_row(
        "总览与多窗分屏已整合进工作台下发",
        "改完标签/预设/分窗后，点右侧按钮前往第 5 页统一备份下发（或先保存成独立 EVE 方案）。",
        div()
            .flex()
            .flex_row()
            .gap(px(4.))
            .child(mini("ov-open-yaml-dir", "打开 Overview 目录").on_click(move |_, _, _| {
                exbuddy_win32::shell::open_folder_in_explorer(&overview_dir);
            }))
            .child(mini_primary("ov-goto-deploy", "前往第 5 页下发").on_click(cx.listener(
                |this, _, _, cx| {
                    this.studio.apply_overview = true;
                    this.studio.tab = StudioTab::BatchApply;
                    cx.notify();
                },
            ))),
    ));
    for ovf in &app.overview_files {
        apply_card = apply_card.child(kv_row(
            format!("YAML · {}", ovf.name),
            format!("{} KB", ovf.size_bytes / 1024),
            Some(colors::muted()),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(tabs_card)
        .child(preset_card)
        .child(globals_card)
        .child(apply_card)
}

fn ov_global_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    kind: &'static str,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    choice_button(id, label, active).on_click(cx.listener(move |this, _, _, cx| {
        let u = &mut this.studio.doc.user;
        match kind {
            "cross" => u.ov_target_crosshair = !u.ov_target_crosshair,
            "corp" => u.ov_hide_corp_ticker = !u.ov_hide_corp_ticker,
            "small" => u.ov_use_small_text = !u.ov_use_small_text,
            "bc" => u.ov_broadcasts_to_top = !u.ov_broadcasts_to_top,
            "tac" => u.ov_view_tactical = !u.ov_view_tactical,
            "rng" => u.ov_show_in_target_range = !u.ov_show_in_target_range,
            "dmg" => u.ov_show_biggest_damage = !u.ov_show_biggest_damage,
            _ => {}
        }
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn render_display_audio_tab(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let pubc = &app.studio.doc.public;
    let prefs = &app.studio.doc.prefs;
    let user = &app.studio.doc.user;

    let mut lang_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &(code, label) in KNOWN_EVE_LANGUAGES {
        let active = prefs.language_id.eq_ignore_ascii_case(code);
        let code_owned = code.to_owned();
        lang_btns = lang_btns.child(
            choice_button(
                SharedString::from(format!("st-lang-{code}")),
                format!("{code} {label}"),
                active,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.doc.prefs.language_id = code_owned.clone();
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }

    let launcher_status = match app.studio.launcher_language_hint.as_deref() {
        Some(launcher_lang) if !launcher_lang.eq_ignore_ascii_case(&prefs.language_id) => div()
            .text_size(px(10.5))
            .text_color(colors::warn())
            .child(format!(
                "检测到 EVE 启动器语言为 {launcher_lang}，与目标 {} 不一致；启动游戏前请在 EVE 启动器右上角设置中同步切换，否则启动器可能覆盖 prefs.ini。",
                prefs.language_id
            )),
        Some(launcher_lang) => div()
            .text_size(px(10.5))
            .text_color(colors::muted())
            .child(format!(
                "EVE 启动器当前语言：{launcher_lang}（已与工作台一致）"
            )),
        None => div()
            .text_size(px(10.5))
            .text_color(colors::dim())
            .child("未检测到 EVE 启动器语言设置（只读检测，EXBuddy 不会修改启动器文件）。"),
    };

    let prefs_card = section(
        "客户端语言与全局环境（prefs.ini）",
        Some(format!("当前 languageID={}", prefs.language_id).into()),
    )
    .child(setting_row(
        "客户端语言",
        format!(
            "小数点 '{}' / 千分位 '{}' · 仅修改语言项，原样保留全部连接与网络参数。",
            prefs.decimal_sep, prefs.digit_sep
        ),
        lang_btns,
    ))
    .child(launcher_status);

    let display_card = section(
        "显示模式、分辨率、UI 缩放与字体（core_public__.yaml）",
        Some(format!("画布比例 {}×{}", app.studio.doc.desktop_w, app.studio.doc.desktop_h).into()),
    )
    .child(setting_row(
        "窗口模式",
        "建议使用窗口模式或固定窗口，避免独占全屏影响多开切窗。",
        div()
            .flex()
            .flex_row()
            .gap(px(3.))
            .child(mode_btn("st-wm-0", "全屏", pubc.window_mode, 0, cx))
            .child(mode_btn("st-wm-1", "窗口化", pubc.window_mode, 1, cx))
            .child(mode_btn("st-wm-2", "固定窗口", pubc.window_mode, 2, cx)),
    ))
    .child(setting_row(
        "分辨率",
        format!("当前：{} × {}", pubc.window_width, pubc.window_height),
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(3.))
            .child(res_btn("st-res-1", "1920×1080", 1920, 1080, pubc.window_width, pubc.window_height, cx))
            .child(res_btn("st-res-2", "2560×1440", 2560, 1440, pubc.window_width, pubc.window_height, cx))
            .child(res_btn("st-res-3", "2560×1506", 2560, 1506, pubc.window_width, pubc.window_height, cx))
            .child(res_btn("st-res-4", "2560×1600", 2560, 1600, pubc.window_width, pubc.window_height, cx))
            .child(res_btn("st-res-5", "3840×2160", 3840, 2160, pubc.window_width, pubc.window_height, cx)),
    ))
    .child(setting_row(
        "UI 缩放倍率（实时重算画布尺寸）",
        format!("当前：{:.2}x", pubc.active_ui_scale()),
        div()
            .flex()
            .flex_row()
            .gap(px(3.))
            .child(scale_btn("st-sc-09", 0.90, pubc.active_ui_scale(), cx))
            .child(scale_btn("st-sc-10", 1.00, pubc.active_ui_scale(), cx))
            .child(scale_btn("st-sc-11", 1.10, pubc.active_ui_scale(), cx))
            .child(scale_btn("st-sc-125", 1.25, pubc.active_ui_scale(), cx))
            .child(scale_btn("st-sc-15", 1.50, pubc.active_ui_scale(), cx)),
    ))
    .child(setting_row(
        "客户端全局字体大小",
        "修改后在写入 YAML 并重启客户端生效。",
        div()
            .flex()
            .flex_row()
            .gap(px(3.))
            .child(font_btn("st-fn-0", "小", pubc.client_font_size, 0, cx))
            .child(font_btn("st-fn-1", "中", pubc.client_font_size, 1, cx))
            .child(font_btn("st-fn-2", "大", pubc.client_font_size, 2, cx))
            .child(font_btn("st-fn-3", "特大", pubc.client_font_size, 3, cx)),
    ));

    let gfx_card = section("图形画质档位与单维度精调（core_public__.yaml）", None)
        .child(setting_row(
            "一键画质档位",
            "可一键切换「极低省资源 / 均衡 / 全开高画质」，或逐项微调。",
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(mini("st-gfx-low", "极低省资源").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.public.apply_graphics_preset("low");
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini("st-gfx-bal", "均衡流畅").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.public.apply_graphics_preset("balanced");
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(mini_primary("st-gfx-ult", "全开高画质").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.public.apply_graphics_preset("ultra");
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ))
        .child(gfx_level_row("着色器品质", "shader", pubc.shader_quality, 2, cx))
        .child(gfx_level_row("贴图品质", "texture", pubc.texture_quality, 2, cx))
        .child(gfx_level_row("模型细节 LOD", "lod", pubc.lod_quality, 2, cx))
        .child(gfx_level_row("阴影品质", "shadow", pubc.shadow_quality, 2, cx))
        .child(gfx_level_row("后处理品质", "post", pubc.post_processing_quality, 2, cx))
        .child(gfx_level_row("环境光遮蔽 AO", "ao", pubc.ao_quality, 4, cx))
        .child(gfx_level_row("反射品质", "refl", pubc.reflection_quality, 4, cx))
        .child(gfx_level_row("体积光 / 云雾", "vol", pubc.volumetric_quality, 3, cx))
        .child(gfx_level_row("抗锯齿", "aa", pubc.anti_aliasing, 3, cx))
        .child(gfx_level_row("角色贴图品质", "chartex", pubc.char_texture_quality, 2, cx))
        .child(named_level_row(
            "超分技术",
            "upscalingTechnique",
            pubc.upscaling_technique,
            &[(0, "关"), (1, "FSR1"), (2, "FSR2"), (3, "DLSS"), (4, "自动")],
            "uptech",
            cx,
        ))
        .child(named_level_row(
            "超分档位",
            "upscalingSetting",
            pubc.upscaling_setting,
            &[(1, "超性能"), (2, "性能"), (3, "平衡"), (4, "画质/自动")],
            "upset",
            cx,
        ))
        .child(brightness_row(pubc.brightness, cx))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .pt(px(2.))
                .child(choice_button("st-gfx-dof", "景深 DOF", pubc.dof_enabled).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.dof_enabled = !this.studio.doc.public.dof_enabled;
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                ))
                .child(choice_button("st-gfx-fg", "帧生成 FrameGen", pubc.frame_generation).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.frame_generation =
                            !this.studio.doc.public.frame_generation;
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                ))
                .child(choice_button("st-gfx-cloth", "角色布料模拟", pubc.char_cloth_simulation != 0).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.char_cloth_simulation =
                            if this.studio.doc.public.char_cloth_simulation != 0 { 0 } else { 1 };
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                ))
                .child(choice_button("st-gfx-fastcc", "快速捏人", pubc.fast_character_creation != 0).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.fast_character_creation =
                            if this.studio.doc.public.fast_character_creation != 0 { 0 } else { 1 };
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                )),
        );

    let fx_card = section("战斗特效与镜头（core_user_*.dat）", None).child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.))
            .child(fx_btn("st-fx-mis", "导弹", user.fx_missiles, "mis", cx))
            .child(fx_btn("st-fx-tur", "炮塔", user.fx_turrets, "tur", cx))
            .child(fx_btn("st-fx-eff", "特效", user.fx_effects, "eff", cx))
            .child(fx_btn("st-fx-exp", "爆炸", user.fx_explosions, "exp", cx))
            .child(fx_btn("st-fx-trl", "尾迹", user.fx_trails, "trl", cx))
            .child(fx_btn("st-fx-bob", "镜头晃动", user.cam_bobbing, "bob", cx))
            .child(fx_btn("st-fx-shk", "镜头震动", user.cam_shake, "shk", cx))
            .child(fx_btn("st-fx-fog", "小行星雾效", user.asteroid_fog, "fog", cx))
            .child(fx_btn("st-fx-god", "小行星体积光", user.asteroid_godrays, "god", cx))
            .child(fx_btn("st-fx-atm", "小行星大气", user.asteroid_atmospherics, "atm", cx)),
    );

    let qol_card = section("舰船 HUD 与界面体验（一次性配好同步全账号）", None)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .child(qol_btn("st-qol-lock", "锁定装备槽", user.lock_modules, "lock", cx))
                .child(qol_btn("st-qol-empty", "隐藏空槽位", user.hide_empty_slots, "empty", cx))
                .child(qol_btn("st-qol-top", "船体HUD置顶", user.ship_ui_align_top, "top", cx))
                .child(qol_btn("st-qol-hair", "装备细分隔线", user.show_module_hairlines, "hair", cx))
                .child(qol_btn("st-qol-drn", "无人机3D模型", user.drone_models_enabled, "drn", cx))
                .child(qol_btn("st-qol-loc", "本地紧凑列表", user.chat_condensed_local, "loc", cx))
                .child(qol_btn("st-qol-tag", "小号声望色标", user.use_small_color_tags, "tag", cx))
                .child(qol_btn("st-qol-cnt", "货舱自动尺寸", user.container_auto_size, "cnt", cx))
                .child(choice_button("st-qol-blur", "窗口毛玻璃模糊", app.studio.doc.enable_window_blur).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.enable_window_blur = !this.studio.doc.enable_window_blur;
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                )),
        )
        .child(setting_row(
            "盾 / 甲 / 结构血量显示",
            "角色级 shipHudNew_healthDisplayMode。",
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(choice_button("st-hm-0", "百分比", app.studio.doc.health_display_mode == 0).on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.health_display_mode = 0;
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(choice_button("st-hm-1", "具体数值", app.studio.doc.health_display_mode == 1).on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.health_display_mode = 1;
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ))
        .child(setting_row(
            "进站默认视角",
            "账号级 defaultDockingView（多开切站外更省显卡）。",
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(choice_button("st-dv-h", "机库内 (hangar)", user.default_docking_view != "station").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.user.default_docking_view = "hangar".to_owned();
                    this.studio.dirty = true;
                    cx.notify();
                })))
                .child(choice_button("st-dv-s", "站外省显卡 (station)", user.default_docking_view == "station").on_click(cx.listener(|this, _, _, cx| {
                    this.studio.doc.user.default_docking_view = "station".to_owned();
                    this.studio.dirty = true;
                    cx.notify();
                }))),
        ));

    let cam_card = section("镜头操控与偏移", None)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .child(qol_btn("st-cam-dyn", "动态镜头", user.cam_dynamic_movement, "cdyn", cx))
                .child(qol_btn("st-cam-invy", "反转Y轴", user.cam_invert_y, "cinvy", cx))
                .child(qol_btn("st-cam-invz", "反转滚轮", user.cam_invert_zoom, "cinvz", cx))
                .child(qol_btn("st-cam-ui", "UI随镜头偏移", user.offset_ui_with_camera, "cui", cx))
                .child(qol_btn("st-cam-adv", "高级追踪镜头", user.cam_advanced, "cadv", cx)),
        )
        .child(cam_pct_row("镜头惯性", "cameraInertia", "inertia", user.cam_inertia, cx))
        .child(cam_pct_row("镜头灵敏度", "cameraSensitivity", "sens", user.cam_sensitivity, cx))
        .child(setting_row(
            "镜头水平偏移",
            format!("当前：{:.2}", user.cam_offset),
            div()
                .flex()
                .flex_row()
                .gap(px(3.))
                .child(cam_off_btn("st-coff-m5", -0.50, user.cam_offset, cx))
                .child(cam_off_btn("st-coff-m2", -0.25, user.cam_offset, cx))
                .child(cam_off_btn("st-coff-0", 0.0, user.cam_offset, cx))
                .child(cam_off_btn("st-coff-p2", 0.25, user.cam_offset, cx))
                .child(cam_off_btn("st-coff-p5", 0.50, user.cam_offset, cx)),
        ));

    let audio_card = section("全局音量（core_public__.yaml）", None)
        .child(vol_row("主音量", "master", pubc.master_volume, cx))
        .child(vol_row("世界音效", "world", pubc.world_volume, cx))
        .child(vol_row("界面音效", "ui", pubc.ui_gain, cx))
        .child(vol_row("背景音乐", "amp", pubc.eveamp_gain, cx))
        .child(vol_row("语音", "voice", pubc.evevoice_gain, cx))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .pt(px(2.))
                .child(choice_button("st-aud-combat", "战斗音乐", pubc.use_combat_music != 0).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.use_combat_music =
                            if this.studio.doc.public.use_combat_music != 0 { 0 } else { 1 };
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                ))
                .child(choice_button("st-aud-turret", "抑制炮塔音效", pubc.suppress_turret != 0).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.studio.doc.public.suppress_turret =
                            if this.studio.doc.public.suppress_turret != 0 { 0 } else { 1 };
                        this.studio.dirty = true;
                        cx.notify();
                    }),
                )),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(prefs_card)
        .child(display_card)
        .child(gfx_card)
        .child(fx_card)
        .child(qol_card)
        .child(cam_card)
        .child(audio_card)
}

fn qol_btn(id: &'static str, lbl: &'static str, on: bool, kind: &'static str, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, lbl, on).on_click(cx.listener(move |this, _, _, cx| {
        let u = &mut this.studio.doc.user;
        match kind {
            "lock" => u.lock_modules = !u.lock_modules,
            "empty" => u.hide_empty_slots = !u.hide_empty_slots,
            "top" => u.ship_ui_align_top = !u.ship_ui_align_top,
            "hair" => u.show_module_hairlines = !u.show_module_hairlines,
            "drn" => u.drone_models_enabled = !u.drone_models_enabled,
            "loc" => u.chat_condensed_local = !u.chat_condensed_local,
            "tag" => u.use_small_color_tags = !u.use_small_color_tags,
            "cnt" => u.container_auto_size = !u.container_auto_size,
            "cdyn" => u.cam_dynamic_movement = !u.cam_dynamic_movement,
            "cinvy" => u.cam_invert_y = !u.cam_invert_y,
            "cinvz" => u.cam_invert_zoom = !u.cam_invert_zoom,
            "cui" => u.offset_ui_with_camera = !u.offset_ui_with_camera,
            "cadv" => u.cam_advanced = !u.cam_advanced,
            _ => {}
        }
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn gfx_level_row(
    label: &'static str,
    kind: &'static str,
    cur: i64,
    max_lvl: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let mut btns = div().flex().flex_row().gap(px(3.));
    for lvl in 0..=max_lvl {
        btns = btns.child(
            choice_button(
                SharedString::from(format!("st-gl-{kind}-{lvl}")),
                format!("{lvl}"),
                cur == lvl,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let p = &mut this.studio.doc.public;
                match kind {
                    "shader" => p.shader_quality = lvl,
                    "texture" => p.texture_quality = lvl,
                    "lod" => p.lod_quality = lvl,
                    "shadow" => p.shadow_quality = lvl,
                    "post" => p.post_processing_quality = lvl,
                    "ao" => p.ao_quality = lvl,
                    "refl" => p.reflection_quality = lvl,
                    "vol" => p.volumetric_quality = lvl,
                    "aa" => p.anti_aliasing = lvl,
                    "chartex" => p.char_texture_quality = lvl,
                    _ => {}
                }
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }
    setting_row(label, format!("档位 {cur}/{max_lvl}"), btns)
}

fn named_level_row(
    label: &'static str,
    desc: &'static str,
    cur: i64,
    options: &'static [(i64, &'static str)],
    kind: &'static str,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let mut btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &(val, txt) in options {
        btns = btns.child(
            choice_button(
                SharedString::from(format!("st-nl-{kind}-{val}")),
                txt,
                cur == val,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let p = &mut this.studio.doc.public;
                match kind {
                    "uptech" => p.upscaling_technique = val,
                    "upset" => p.upscaling_setting = val,
                    _ => {}
                }
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }
    setting_row(label, desc, btns)
}

fn brightness_row(cur: f64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let mut btns = div().flex().flex_row().gap(px(3.));
    for val in [0.70_f64, 0.85, 1.00, 1.15, 1.30] {
        btns = btns.child(
            choice_button(
                SharedString::from(format!("st-brt-{}", (val * 100.0).round() as i32)),
                format!("{val:.2}"),
                (cur - val).abs() < 0.05,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.doc.public.brightness = val;
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }
    setting_row("亮度", format!("{cur:.2}"), btns)
}

fn cam_pct_row(
    label: &'static str,
    desc: &'static str,
    kind: &'static str,
    cur: f64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let mut btns = div().flex().flex_row().gap(px(3.));
    for pct in [0u32, 25, 50, 75, 100] {
        let target = pct as f64 / 100.0;
        btns = btns.child(
            choice_button(
                SharedString::from(format!("st-cp-{kind}-{pct}")),
                format!("{pct}%"),
                (cur - target).abs() < 0.08,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let u = &mut this.studio.doc.user;
                match kind {
                    "inertia" => u.cam_inertia = target,
                    "sens" => u.cam_sensitivity = target,
                    _ => {}
                }
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }
    setting_row(label, format!("{desc} · {:.0}%", cur * 100.0), btns)
}

fn cam_off_btn(id: &'static str, val: f64, cur: f64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, format!("{val:+.2}"), (cur - val).abs() < 0.05).on_click(cx.listener(
        move |this, _, _, cx| {
            this.studio.doc.user.cam_offset = val;
            this.studio.dirty = true;
            cx.notify();
        },
    ))
}

fn mode_btn(id: &'static str, lbl: &'static str, cur: i64, val: i64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, lbl, cur == val).on_click(cx.listener(move |this, _, _, cx| {
        this.studio.doc.public.window_mode = val;
        this.studio.doc.recompute_desktop();
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn res_btn(
    id: &'static str,
    lbl: &'static str,
    w: i64,
    h: i64,
    cw: i64,
    ch: i64,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    choice_button(id, lbl, cw == w && ch == h).on_click(cx.listener(move |this, _, _, cx| {
        this.studio.doc.public.window_width = w;
        this.studio.doc.public.window_height = h;
        this.studio.doc.recompute_desktop();
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn scale_btn(id: &'static str, val: f64, cur: f64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, format!("{val:.2}x"), (cur - val).abs() < 0.03).on_click(cx.listener(
        move |this, _, _, cx| {
            this.studio.doc.public.ui_scale_windowed = val;
            this.studio.doc.public.ui_scale_fullscreen = val;
            this.studio.doc.recompute_desktop();
            this.studio.dirty = true;
            cx.notify();
        },
    ))
}

fn font_btn(id: &'static str, lbl: &'static str, cur: i64, val: i64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, lbl, cur == val).on_click(cx.listener(move |this, _, _, cx| {
        this.studio.doc.public.client_font_size = val;
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn fx_btn(id: &'static str, lbl: &'static str, on: bool, kind: &'static str, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, lbl, on).on_click(cx.listener(move |this, _, _, cx| {
        let u = &mut this.studio.doc.user;
        match kind {
            "mis" => u.fx_missiles = !u.fx_missiles,
            "tur" => u.fx_turrets = !u.fx_turrets,
            "eff" => u.fx_effects = !u.fx_effects,
            "exp" => u.fx_explosions = !u.fx_explosions,
            "trl" => u.fx_trails = !u.fx_trails,
            "bob" => u.cam_bobbing = !u.cam_bobbing,
            "shk" => u.cam_shake = !u.cam_shake,
            "fog" => u.asteroid_fog = !u.asteroid_fog,
            "god" => u.asteroid_godrays = !u.asteroid_godrays,
            "atm" => u.asteroid_atmospherics = !u.asteroid_atmospherics,
            _ => {}
        }
        this.studio.dirty = true;
        cx.notify();
    }))
}

fn vol_row(label: &'static str, kind: &'static str, cur: f64, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let mut btns = div().flex().flex_row().gap(px(3.));
    for pct in [0u32, 25, 50, 70, 90, 100] {
        let target = pct as f64 / 100.0;
        btns = btns.child(
            choice_button(
                SharedString::from(format!("st-vol-{kind}-{pct}")),
                format!("{pct}%"),
                (cur - target).abs() < 0.06,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let p = &mut this.studio.doc.public;
                match kind {
                    "master" => p.master_volume = target,
                    "world" => p.world_volume = target,
                    "ui" => p.ui_gain = target,
                    "amp" => p.eveamp_gain = target,
                    "voice" => p.evevoice_gain = target,
                    _ => {}
                }
                this.studio.dirty = true;
                cx.notify();
            })),
        );
    }
    setting_row(label, format!("{:.0}%", cur * 100.0), btns)
}

fn render_suppress_shortcuts_tab(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let user = &app.studio.doc.user;
    let conflicts = detect_shortcut_conflicts(&user.custom_cmds);

    // 1. EVE 游戏内快捷键可视化编辑器
    let mut cat_row = div().flex().flex_row().flex_wrap().gap(px(3.));
    for &cat in SHORTCUT_CATEGORIES {
        cat_row = cat_row.child(
            choice_button(
                SharedString::from(format!("st-sc-cat-{cat}")),
                cat,
                app.studio.shortcut_category == cat,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.studio.shortcut_category = cat;
                cx.notify();
            })),
        );
    }
    cat_row = cat_row.child(
        choice_button(
            "st-sc-cat-custom",
            format!("全部已改键 ({})", user.custom_cmds.len()),
            app.studio.shortcut_category == "全部已改键",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.studio.shortcut_category = "全部已改键";
            cx.notify();
        })),
    );

    let mut eve_hk_card = section(
        "EVE 游戏内快捷键（cmd.customCmds · 可直接按键录入）",
        Some(
            if conflicts.is_empty() {
                format!("已定制 {} 条 · 无冲突", user.custom_cmds.len())
            } else {
                format!("{} 处键位冲突", conflicts.len())
            }
            .into(),
        ),
    )
    .child(cat_row);

    for (combo, names) in &conflicts {
        eve_hk_card = eve_hk_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::bad())
                .child(format!(
                    "冲突提醒 [{combo}]：{}",
                    names
                        .iter()
                        .map(|n| eve_cmd_label_zh(n))
                        .collect::<Vec<_>>()
                        .join(" / ")
                )),
        );
    }

    let entries: Vec<(String, String, String)> = if app.studio.shortcut_category == "全部已改键" {
        user.custom_cmds
            .keys()
            .map(|k| (k.clone(), eve_cmd_label_zh(k), "自定义".to_owned()))
            .collect()
    } else {
        EVE_SHORTCUT_CATALOG
            .iter()
            .filter(|d| d.category == app.studio.shortcut_category)
            .map(|d| (d.cmd.to_owned(), d.label_zh.to_owned(), format!("默认 {}", d.default_hint)))
            .collect()
    };

    if entries.is_empty() {
        eve_hk_card = eve_hk_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("当前分类暂无自定义键位；切换到其他分类点「按下录入」即可改键。"),
        );
    } else {
        for (cmd, label_zh, hint) in entries {
            let cur_vks = user.custom_cmds.get(&cmd);
            let is_cap = matches!(
                &app.capturing_key,
                Some(KeyCaptureTarget::EveCommand(c)) if c == &cmd
            );
            let cur_lbl = if is_cap {
                "请按键 (Esc取消)".to_owned()
            } else {
                cur_vks
                    .map(|v| vk_tuple_to_label(v))
                    .unwrap_or_else(|| "游戏默认".to_owned())
            };
            let cmd_cap = cmd.clone();
            let cmd_clr = cmd.clone();
            eve_hk_card = eve_hk_card.child(setting_row(
                label_zh,
                format!("{cmd} · {hint}"),
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.))
                    .child(status_tag(
                        cur_lbl,
                        if is_cap {
                            colors::accent()
                        } else if cur_vks.is_some() {
                            colors::ok()
                        } else {
                            colors::dim()
                        },
                    ))
                    .child(
                        mini(SharedString::from(format!("st-cap-{cmd}")), "按下录入").on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.begin_key_capture(
                                    KeyCaptureTarget::EveCommand(cmd_cap.clone()),
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }),
                        ),
                    )
                    .when(cur_vks.is_some(), |el| {
                        el.child(
                            mini(SharedString::from(format!("st-clr-{cmd}")), "恢复默认").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.studio.doc.user.custom_cmds.remove(&cmd_clr);
                                    this.studio.dirty = true;
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            ));
        }
    }

    // 2. EXBuddy 自身多开热键属于外壳层，此处仅提供松耦合快捷跳转
    let eb_hk_card = section("EXBuddy 多开切窗热键（独立外壳层）", None).child(setting_row(
        "EXBuddy 切窗 / 侧键热键在「槽位与浮窗」中独立管理",
        "松耦合设计：可随时在运行中热切换，无需修改或重新下发 EVE 游戏内配置文件。",
        mini("st-jump-slots-hk", "前往「槽位与浮窗」调热键").on_click(cx.listener(
            |this, _, _, cx| {
                this.set_page(crate::pages::Page::SlotsPresets);
                cx.notify();
            },
        )),
    ));

    // 3. “不再提示”确认弹窗
    let mut sup_card = section(
        "“不再提示”确认弹窗静默（suppress）",
        Some(format!("{} 项", user.suppress_flags.len()).into()),
    )
    .child(setting_row(
        "一键静默常用跳门 / 虫洞警告",
        "自动开启虫洞/低安/三神裔/伊甸星系跳转不再提示。",
        mini_primary("st-sup-preset", "一键静默").on_click(cx.listener(|this, _, _, cx| {
            for k in [
                "suppress.WormholeJumpingFromHiSec",
                "suppress.ConfirmJumpToUnsafeSS",
                "suppress.ConfirmJumpToTriglavianSS",
                "suppress.ConfirmJumpToEdencomSS",
            ] {
                this.studio.doc.user.suppress_flags.insert(k.to_owned(), true);
            }
            this.studio.dirty = true;
            cx.notify();
        })),
    ));

    let mut keys: Vec<String> = user.suppress_flags.keys().cloned().collect();
    for &(k, _) in KNOWN_SUPPRESS_KEYS {
        if !keys.iter().any(|x| x == k) {
            keys.push(k.to_owned());
        }
    }
    keys.sort();
    for k in keys {
        let on = user.suppress_flags.get(&k).copied().unwrap_or(false);
        let kc = k.clone();
        sup_card = sup_card.child(setting_row(
            suppress_label_zh(&k),
            k.clone(),
            choice_button(
                SharedString::from(format!("st-sup-{k}")),
                if on { "已静默" } else { "显示提示" },
                on,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let entry = this.studio.doc.user.suppress_flags.entry(kc.clone()).or_insert(false);
                *entry = !*entry;
                this.studio.dirty = true;
                cx.notify();
            })),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(eve_hk_card)
        .child(eb_hk_card)
        .child(sup_card)
}

fn render_batch_apply_tab(
    app: &ExBuddyApp,
    eve_running: bool,
    cx: &mut Context<ExBuddyApp>,
) -> impl IntoElement {
    let chars = collect_all_char_dats(app);
    let users = collect_all_user_dats(app);
    let settings_root = app.env_report.eve_settings_root.clone();

    let mut grouped_user_paths: HashSet<PathBuf> = HashSet::new();
    let mut grouped_char_paths: HashSet<PathBuf> = HashSet::new();

    // ① 选择下发对象（按全局 EVE 账号 → 旗下角色只列这一次！）
    let mut target_card = section(
        "① 选择下发对象（按账号 → 旗下角色）",
        Some(
            format!(
                "已选 {} 账号 / {} 角色",
                app.studio.apply_user_targets.len(),
                app.studio.apply_char_targets.len()
            )
            .into(),
        ),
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
                    .child("点左侧账号可连同旗下角色一键勾选；点右侧角色可单独微调。"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(3.))
                    .child(mini("st-sel-all", "全选全部").on_click(cx.listener(|this, _, _, cx| {
                        this.studio.apply_char_targets =
                            collect_all_char_dats(this).into_iter().map(|(p, _)| p).collect();
                        this.studio.apply_user_targets =
                            collect_all_user_dats(this).into_iter().map(|(p, _)| p).collect();
                        cx.notify();
                    })))
                    .child(mini("st-sel-clear", "清空").on_click(cx.listener(|this, _, _, cx| {
                        this.studio.apply_char_targets.clear();
                        this.studio.apply_user_targets.clear();
                        cx.notify();
                    })))
                    .child(mini("st-sel-pilot", "只选试点(V/Va)").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.studio.apply_char_targets = collect_all_char_dats(this)
                                .into_iter()
                                .filter(|(_, n)| {
                                    n.eq_ignore_ascii_case("Vardal")
                                        || n.eq_ignore_ascii_case("Valorala")
                                })
                                .map(|(p, _)| p)
                                .collect();
                            cx.notify();
                        },
                    )))
                    .child(mini("st-ba-esi", "ESI 识别角色名").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.emit_command(UiCommand::ResolveEsiNames);
                            cx.notify();
                        },
                    )))
                    .child(mini("st-ba-refresh", "重新扫描").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.emit_command(UiCommand::RefreshSettingsCatalog);
                            cx.notify();
                        },
                    ))),
            ),
    );

    for acc in &app.config.general.eve_accounts {
        let uid = acc.user_id.clone();
        let matched_user_paths: Vec<PathBuf> = users
            .iter()
            .filter(|(p, _)| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(&format!("core_user_{uid}.dat")))
            })
            .map(|(p, _)| p.clone())
            .collect();
        let matched_chars: Vec<(PathBuf, String)> = chars
            .iter()
            .filter(|(_, cname)| acc.characters.iter().any(|ac| ac.eq_ignore_ascii_case(cname)))
            .cloned()
            .collect();
        for p in &matched_user_paths {
            grouped_user_paths.insert(p.clone());
        }
        for (p, _) in &matched_chars {
            grouped_char_paths.insert(p.clone());
        }
        let matched_char_paths: Vec<PathBuf> = matched_chars.iter().map(|(p, _)| p.clone()).collect();
        let all_on = (!matched_user_paths.is_empty() || !matched_char_paths.is_empty())
            && matched_user_paths
                .iter()
                .all(|p| app.studio.apply_user_targets.contains(p))
            && matched_char_paths
                .iter()
                .all(|p| app.studio.apply_char_targets.contains(p));

        let mut char_row = div().flex().flex_row().flex_wrap().gap(px(3.));
        for (cp, cname) in matched_chars {
            let on = app.studio.apply_char_targets.contains(&cp);
            let cpc = cp.clone();
            char_row = char_row.child(
                choice_button(
                    SharedString::from(format!("st-ba-c-{uid}-{cname}")),
                    cname,
                    on,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = &mut this.studio.apply_char_targets;
                    if let Some(pos) = list.iter().position(|x| x == &cpc) {
                        list.remove(pos);
                    } else {
                        list.push(cpc.clone());
                    }
                    cx.notify();
                })),
            );
        }

        target_card = target_card.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .py(px(3.))
                .px(px(6.))
                .rounded(px(2.))
                .border_1()
                .border_color(colors::line())
                .bg(colors::panel2())
                .child(
                    choice_button(
                        SharedString::from(format!("st-ba-acc-{uid}")),
                        format!("{} 账号 {uid}", if all_on { "✓" } else { "○" }),
                        all_on,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if all_on {
                            this.studio
                                .apply_user_targets
                                .retain(|p| !matched_user_paths.contains(p));
                            this.studio
                                .apply_char_targets
                                .retain(|p| !matched_char_paths.contains(p));
                        } else {
                            for p in &matched_user_paths {
                                if !this.studio.apply_user_targets.contains(p) {
                                    this.studio.apply_user_targets.push(p.clone());
                                }
                            }
                            for p in &matched_char_paths {
                                if !this.studio.apply_char_targets.contains(p) {
                                    this.studio.apply_char_targets.push(p.clone());
                                }
                            }
                        }
                        cx.notify();
                    })),
                )
                .child(div().text_size(px(10.5)).text_color(colors::dim()).child("→"))
                .child(char_row),
        );
    }

    let ungrouped_users: Vec<(PathBuf, String)> = users
        .into_iter()
        .filter(|(p, _)| !grouped_user_paths.contains(p))
        .collect();
    let ungrouped_chars: Vec<(PathBuf, String)> = chars
        .into_iter()
        .filter(|(p, _)| !grouped_char_paths.contains(p))
        .collect();
    if !ungrouped_users.is_empty() || !ungrouped_chars.is_empty() {
        let mut rest = div().flex().flex_row().flex_wrap().gap(px(3.));
        for (up, lbl) in ungrouped_users {
            let on = app.studio.apply_user_targets.contains(&up);
            let upc = up.clone();
            rest = rest.child(
                choice_button(
                    SharedString::from(format!("st-ba-uu-{lbl}")),
                    lbl,
                    on,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = &mut this.studio.apply_user_targets;
                    if let Some(pos) = list.iter().position(|x| x == &upc) {
                        list.remove(pos);
                    } else {
                        list.push(upc.clone());
                    }
                    cx.notify();
                })),
            );
        }
        for (cp, lbl) in ungrouped_chars {
            let on = app.studio.apply_char_targets.contains(&cp);
            let cpc = cp.clone();
            rest = rest.child(
                choice_button(
                    SharedString::from(format!("st-ba-uc-{lbl}")),
                    lbl,
                    on,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = &mut this.studio.apply_char_targets;
                    if let Some(pos) = list.iter().position(|x| x == &cpc) {
                        list.remove(pos);
                    } else {
                        list.push(cpc.clone());
                    }
                    cx.notify();
                })),
            );
        }
        target_card = target_card.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .pt(px(2.))
                .child(div().text_size(px(10.5)).text_color(colors::dim()).child("其他未归组文件:"))
                .child(rest),
        );
    }

    // ② 选择要下发的内容（精简为 5 个清晰大项 + 随带可选 + 副号省资源）
    let mod_card = section(
        "② 选择要下发的内容",
        Some("窗口布局与多总览分窗可随独立方案一键成套下发".into()),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.))
            .child(apply_mod_btn("st-am-win", "窗口布局与界面", app.studio.apply_window_layout, "win", cx))
            .child(apply_mod_btn("st-am-ov", "总览与多窗分屏", app.studio.apply_overview, "ov", cx))
            .child(apply_mod_btn("st-am-hk", "游戏快捷键", app.studio.apply_shortcuts, "hk", cx))
            .child(apply_mod_btn("st-am-cfx", "操控、特效与弹窗静默", app.studio.apply_controls_fx_suppress, "cfx", cx))
            .child(apply_mod_btn("st-am-yaml", "全局分辨率 / 画质 / 音量", app.studio.apply_public_yaml, "yaml", cx))
            .child(apply_mod_btn("st-am-prefs", "客户端语言 (prefs.ini)", app.studio.apply_prefs_ini, "prefs", cx)),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .pt(px(2.))
            .child(div().text_size(px(10.5)).text_color(colors::dim()).child("随带可选:"))
            .child(apply_mod_btn("st-am-chat", "自动收纳公共频道", app.studio.apply_stack_public_chats, "chat", cx))
            .child(apply_mod_btn("st-am-neo", "克隆源角色 Neocom 按钮栏", app.studio.clone_neocom, "neo", cx))
            .child(apply_mod_btn("st-am-info", "克隆源角色信息栏折叠状态", app.studio.clone_info_panels, "info", cx)),
    )
    .child(setting_row(
        "副号省资源快捷工具",
        "直接对上方已勾选的账号 `.dat` 关闭战斗特效与高负载渲染项。",
        mini("st-ba-potato", "对已选账号套用省资源特效").on_click(cx.listener(
            |this, _, _, cx| {
                if this.studio.apply_user_targets.is_empty() {
                    this.status_notice = Some(("请先在步骤 ① 勾选至少一个账号".to_owned(), true));
                } else {
                    this.emit_command(UiCommand::ApplyPotatoGraphics {
                        targets: this.studio.apply_user_targets.clone(),
                    });
                }
                cx.notify();
            },
        )),
    ));

    // ③ 一键安全下发 & 历史快照回滚
    let exec_card = section("③ 安全下发到游戏", None).child(setting_row(
        if eve_running {
            "检测到 EVE 客户端运行中，已锁定写入（请先完全关闭游戏）"
        } else {
            "写入前自动创建统一回滚快照，并对每个 .dat 执行 blue-marshal 回编校验"
        },
        format!(
            "将更新 {} 角色 / {} 账号{}{}",
            app.studio.apply_char_targets.len(),
            app.studio.apply_user_targets.len(),
            if app.studio.apply_public_yaml {
                " + core_public__.yaml"
            } else {
                ""
            },
            if app.studio.apply_prefs_ini {
                " + prefs.ini"
            } else {
                ""
            }
        ),
        div()
            .flex()
            .flex_row()
            .gap(px(4.))
            .child(mini("st-open-eve-dir", "打开配置目录").on_click(move |_, _, _| {
                exbuddy_win32::shell::open_folder_in_explorer(&settings_root);
            }))
            .child(mini_primary("st-apply-now", "安全备份并下发").on_click(cx.listener(
                |this, _, _, cx| {
                    let cfx = this.studio.apply_controls_fx_suppress;
                    let opts = StudioApplyOptions {
                        char_targets: this.studio.apply_char_targets.clone(),
                        user_targets: this.studio.apply_user_targets.clone(),
                        apply_public_yaml: this.studio.apply_public_yaml,
                        apply_prefs_ini: this.studio.apply_prefs_ini,
                        apply_window_layout: this.studio.apply_window_layout,
                        apply_stack_public_chats: this.studio.apply_stack_public_chats,
                        apply_overview: this.studio.apply_overview,
                        apply_combat_fx: cfx,
                        apply_suppress: cfx,
                        apply_shortcuts: this.studio.apply_shortcuts,
                        apply_hud_camera_qol: cfx,
                        clone_shortcuts_from_source: false,
                        clone_neocom_from_source: this.studio.clone_neocom,
                        clone_damage_msg_from_source: false,
                        clone_info_panels_from_source: this.studio.clone_info_panels,
                    };
                    this.emit_command(UiCommand::ApplyEveStudio {
                        doc: Box::new(this.studio.doc.clone()),
                        opts,
                    });
                    cx.notify();
                },
            ))),
    ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(target_card)
        .child(mod_card)
        .child(exec_card)
        .child(crate::pages::sections::render_backup_snapshots_card(app, cx))
}

fn apply_mod_btn(id: &'static str, lbl: &'static str, on: bool, kind: &'static str, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    choice_button(id, lbl, on).on_click(cx.listener(move |this, _, _, cx| {
        let s = &mut this.studio;
        match kind {
            "win" => s.apply_window_layout = !s.apply_window_layout,
            "ov" => s.apply_overview = !s.apply_overview,
            "chat" => s.apply_stack_public_chats = !s.apply_stack_public_chats,
            "cfx" => s.apply_controls_fx_suppress = !s.apply_controls_fx_suppress,
            "hk" => s.apply_shortcuts = !s.apply_shortcuts,
            "neo" => s.clone_neocom = !s.clone_neocom,
            "info" => s.clone_info_panels = !s.clone_info_panels,
            "yaml" => s.apply_public_yaml = !s.apply_public_yaml,
            "prefs" => s.apply_prefs_ini = !s.apply_prefs_ini,
            _ => {}
        }
        cx.notify();
    }))
}
