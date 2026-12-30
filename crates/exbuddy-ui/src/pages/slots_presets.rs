//! 账号槽位（Account Slot）、像素级对齐布局、循环组热键与联合预设（Preset）编辑器。

use exbuddy_core::{ThumbnailDpsMode, UtilityWidgetKind};
use exbuddy_core::layout::{self, AlignMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div, px};

use crate::app_view::{ExBuddyApp, KeyCaptureTarget, UiCommand};
use crate::components::{
    choice_button, mini, mini_primary, page_title, parse_hex_color, section, setting_row,
    status_tag,
};
use crate::theme::colors;

/// 渲染「槽位与预设」页。
pub fn render(app: &ExBuddyApp, cx: &mut Context<ExBuddyApp>) -> impl IntoElement {
    let cfg = &app.config;
    let active_id = cfg.active_preset_id.clone();
    let can_delete_preset = cfg.presets.len() > 1;

    let mut preset_tabs = div().flex().flex_row().flex_wrap().gap(px(4.));
    for preset in &cfg.presets {
        let id = preset.id.clone();
        let is_active = preset.id == active_id;
        preset_tabs = preset_tabs.child(
            choice_button(
                gpui::SharedString::from(format!("preset-tab-{}", preset.id)),
                preset.name.clone(),
                is_active,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| {
                    c.set_active_preset(&id);
                    c.sync_utility_slot_to_widget();
                });
                cx.notify();
            })),
        );
    }

    let mut preset_actions = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(4.))
        .pt(px(2.))
        .child(
            mini("preset-create", "+ 新建预设").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    let name = format!("预设 {}", c.presets.len() + 1);
                    c.create_preset(name);
                });
                cx.notify();
            })),
        )
        .child(
            mini("preset-clone", "克隆当前").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    let cur_id = c.active_preset_id.clone();
                    let cur_name = c
                        .active_preset()
                        .map(|p| format!("{} 副本", p.name))
                        .unwrap_or_else(|| "预设副本".to_owned());
                    c.clone_preset(&cur_id, cur_name);
                });
                cx.notify();
            })),
        );
    if can_delete_preset {
        preset_actions = preset_actions.child(
            mini("preset-delete", "删除当前").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    let cur_id = c.active_preset_id.clone();
                    c.delete_preset(&cur_id);
                });
                cx.notify();
            })),
        );
    }

    let preset_card = section(
        "槽位预设（EXBuddy 外壳 · 独立于 EVE 游戏配置）",
        Some(format!("共 {} 套", cfg.presets.len()).into()),
    )
    .child(preset_tabs)
    .child(preset_actions);

    let monitors = app.env_report.monitors.clone();
    let active_preset = cfg.active_preset();
    let thumbs_on = active_preset.is_some_and(|p| p.thumbnails_enabled);
    let locked = active_preset.is_some_and(|p| p.lock_layout);
    let sync_resize = active_preset.is_some_and(|p| p.sync_resize);
    let min_inactive = active_preset.is_some_and(|p| p.minimize_inactive_on_switch);
    let topmost = active_preset.is_none_or(|p| p.always_on_top);
    let hide_active = active_preset.is_some_and(|p| p.hide_active_thumbnail);
    let show_title = active_preset.is_none_or(|p| p.show_title);

    // 布局与缩略图控制工具条
    let toolbar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .py(px(2.))
        .child(
            choice_button("tb-toggle-thumbs", if thumbs_on { "缩略图: 显示" } else { "缩略图: 隐藏" }, thumbs_on)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.thumbnails_enabled = !p.thumbnails_enabled;
                        }
                    });
                    cx.notify();
                })),
        )
        .child(
            mini("slot-align-h", "0px 横排").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    if let Some(p) = c.active_preset_mut() && !p.slots.is_empty() {
                        p.snap_gap_px = 0;
                        let origin = (p.slots[0].thumbnail_rect.x, p.slots[0].thumbnail_rect.y);
                        layout::align_slots_with_utility(
                            &mut p.slots,
                            Some(&mut p.utility_slot),
                            AlignMode::Horizontal,
                            origin,
                            0,
                        );
                    }
                    c.sync_utility_slot_to_widget();
                });
                cx.notify();
            })),
        )
        .child(
            mini("slot-align-v", "0px 竖排").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    if let Some(p) = c.active_preset_mut() && !p.slots.is_empty() {
                        p.snap_gap_px = 0;
                        let origin = (p.slots[0].thumbnail_rect.x, p.slots[0].thumbnail_rect.y);
                        layout::align_slots_with_utility(
                            &mut p.slots,
                            Some(&mut p.utility_slot),
                            AlignMode::Vertical,
                            origin,
                            0,
                        );
                    }
                    c.sync_utility_slot_to_widget();
                });
                cx.notify();
            })),
        )
        .child(
            mini("slot-align-grid", "2列网格").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    if let Some(p) = c.active_preset_mut() && !p.slots.is_empty() {
                        p.snap_gap_px = 0;
                        let origin = (p.slots[0].thumbnail_rect.x, p.slots[0].thumbnail_rect.y);
                        layout::align_slots_with_utility(
                            &mut p.slots,
                            Some(&mut p.utility_slot),
                            AlignMode::Grid { cols: 2 },
                            origin,
                            0,
                        );
                    }
                    c.sync_utility_slot_to_widget();
                });
                cx.notify();
            })),
        )
        .child(
            mini("slot-rescue", "拉回主屏").on_click(cx.listener(move |this, _, _, cx| {
                let mons = monitors.clone();
                this.mutate_config(|c| {
                    if let Some(p) = c.active_preset_mut() {
                        layout::rescue_all_with_utility(
                            &mut p.slots,
                            Some(&mut p.utility_slot),
                            &mons,
                        );
                    }
                    c.sync_utility_slot_to_widget();
                });
                cx.notify();
            })),
        )
        .child(
            mini_primary("slot-add", "+ 添加槽位").on_click(cx.listener(|this, _, _, cx| {
                this.mutate_config(|c| {
                    c.add_slot();
                });
                cx.notify();
            })),
        );

    // 收集全局 EVE 账号 ID（扫描到的 core_user_*.dat + 已保存的账号档案）与已知角色名（ESI + 在线）
    let mut all_user_ids: Vec<String> = Vec::new();
    let mut known_chars: Vec<String> = Vec::new();
    for srv in &app.settings_catalog {
        for prof in &srv.profiles {
            for u in &prof.user_dats {
                if !all_user_ids.contains(&u.id_str) {
                    all_user_ids.push(u.id_str.clone());
                }
            }
            for c in &prof.char_dats {
                if let Some(ref name) = c.display_name {
                    let clean = name.trim();
                    if !clean.is_empty()
                        && !known_chars.iter().any(|x| x.eq_ignore_ascii_case(clean))
                    {
                        known_chars.push(clean.to_owned());
                    }
                }
            }
        }
    }
    for acc in &cfg.general.eve_accounts {
        if !acc.user_id.trim().is_empty() && !all_user_ids.contains(&acc.user_id) {
            all_user_ids.push(acc.user_id.clone());
        }
        for c in &acc.characters {
            if !known_chars.iter().any(|x| x.eq_ignore_ascii_case(c)) {
                known_chars.push(c.clone());
            }
        }
    }
    for a in &app.live_assignments {
        if let Some(ref name) = a.client.character_name {
            let clean = name.trim();
            if !clean.is_empty() && !known_chars.iter().any(|x| x.eq_ignore_ascii_case(clean)) {
                known_chars.push(clean.to_owned());
            }
        }
    }
    all_user_ids.sort();
    known_chars.sort_by_key(|s| s.to_ascii_lowercase());
    let unassigned_chars: Vec<String> = known_chars
        .iter()
        .filter(|ch| {
            !cfg.general
                .eve_accounts
                .iter()
                .any(|acc| acc.matches_character(ch))
        })
        .cloned()
        .collect();

    let acc_summary = if unassigned_chars.is_empty() && !known_chars.is_empty() {
        format!(
            "{} 个账号 · 全部 {} 个角色已归组",
            all_user_ids.len(),
            known_chars.len()
        )
    } else {
        format!(
            "{} 个账号 · 待归组 {} / {}",
            all_user_ids.len(),
            unassigned_chars.len(),
            known_chars.len()
        )
    };

    let mut accounts_card = section(
        "我的 EVE 账号（全局共享 · 只需配置一次）",
        Some(acc_summary.into()),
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
                    .child("把每个账号下的 3 个角色归组一次，下方所有槽位预设只需绑账号 ID 即可自动跟随。"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(3.))
                    .child(mini("acc-esi", "ESI 识别角色名").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.emit_command(UiCommand::ResolveEsiNames);
                            this.status_notice =
                                Some(("正在后台通过公开 ESI 识别角色名…".to_owned(), false));
                            cx.notify();
                        },
                    )))
                    .child(mini_primary("acc-infer", "智能推断归属").on_click(cx.listener(
                        |this, _, _, cx| {
                            let inferred = exbuddy_settings::infer_account_character_links(
                                &this.settings_catalog,
                                180,
                            );
                            if inferred.is_empty() {
                                this.status_notice = Some((
                                    "未找到时间戳邻近的已识别角色，请先点「ESI 识别角色名」或手动点选角色归组".to_owned(),
                                    true,
                                ));
                            } else {
                                let mut added = 0usize;
                                this.mutate_config(|c| {
                                    for (uid, pairs) in &inferred {
                                        for (cname, _) in pairs {
                                            if c.bind_character_to_account(uid, cname) {
                                                added += 1;
                                            }
                                        }
                                    }
                                });
                                this.status_notice = Some((
                                    format!(
                                        "已按 .dat 修改时间智能归组 {added} 个角色到对应账号（可随时手动调整）"
                                    ),
                                    false,
                                ));
                            }
                            cx.notify();
                        },
                    ))),
            ),
    );

    if all_user_ids.is_empty() {
        accounts_card = accounts_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("未扫描到 core_user_*.dat，请确认 EVE 配置目录已就绪。"),
        );
    } else {
        for uid in &all_user_ids {
            let bound_chars: Vec<String> = cfg
                .general
                .eve_accounts
                .iter()
                .find(|a| a.user_id.trim() == uid.as_str())
                .map(|a| a.characters.clone())
                .unwrap_or_default();

            let mut bound_chips = div().flex().flex_row().flex_wrap().gap(px(3.));
            if bound_chars.is_empty() {
                bound_chips = bound_chips.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(colors::dim())
                        .child("未归组角色"),
                );
            } else {
                for ch in &bound_chars {
                    let uid_u = uid.clone();
                    let ch_u = ch.clone();
                    bound_chips = bound_chips.child(
                        choice_button(
                            gpui::SharedString::from(format!("acc-unb-{uid}-{ch}")),
                            format!("{ch} ×"),
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let u = uid_u.clone();
                            let cn = ch_u.clone();
                            this.mutate_config(|c| {
                                c.unbind_character_from_account(&u, &cn);
                            });
                            cx.notify();
                        })),
                    );
                }
            }

            let mut pool = div().flex().flex_row().flex_wrap().gap(px(3.));
            for ch in &unassigned_chars {
                let uid_b = uid.clone();
                let ch_b = ch.clone();
                pool = pool.child(
                    mini(
                        gpui::SharedString::from(format!("acc-add-{uid}-{ch}")),
                        format!("+ {ch}"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let u = uid_b.clone();
                        let cn = ch_b.clone();
                        let ok = {
                            let mut res = false;
                            this.mutate_config(|c| {
                                res = c.bind_character_to_account(&u, &cn);
                            });
                            res
                        };
                        if !ok {
                            this.status_notice = Some((
                                format!("账号 {u} 已绑定满 3 个角色，请先点击移除一个"),
                                true,
                            ));
                        }
                        cx.notify();
                    })),
                );
            }

            accounts_card = accounts_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(colors::line())
                    .bg(colors::panel2())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(status_tag(format!("账号 {uid}"), colors::accent2()))
                            .child(div().text_size(px(10.)).text_color(colors::dim()).child(format!("{}/3", bound_chars.len())))
                            .child(bound_chips),
                    )
                    .when(!unassigned_chars.is_empty() && bound_chars.len() < 3, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(3.))
                                .child(div().text_size(px(10.)).text_color(colors::dim()).child("点选归入:"))
                                .child(pool),
                        )
                    }),
            );
        }
    }

    let dps_mode = cfg.general.dps_overlay.effective_thumbnail_dps_mode();
    let mut dps_mode_btns = div().flex().flex_row().flex_wrap().gap(px(3.));
    for (mode, label) in [
        (ThumbnailDpsMode::Off, "关闭"),
        (ThumbnailDpsMode::Numeric, "数字角标"),
        (ThumbnailDpsMode::Sparkline, "迷你曲线 + 数字"),
    ] {
        dps_mode_btns = dps_mode_btns.child(
            choice_button(
                gpui::SharedString::from(format!("bh-dps-{mode:?}")),
                label,
                dps_mode == mode,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mutate_config(|c| c.general.dps_overlay.set_thumbnail_dps_mode(mode));
                cx.notify();
            })),
        );
    }

    let behavior_card = section("DWM 缩略图行为与交互", Some("右键拖动移动 · Shift 取消吸附".into()))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .child(choice_button("bh-top", "置顶", topmost).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.always_on_top = !p.always_on_top;
                        }
                    });
                    cx.notify();
                })))
                .child(choice_button("bh-lock", "锁定布局", locked).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.lock_layout = !p.lock_layout;
                        }
                    });
                    cx.notify();
                })))
                .child(choice_button("bh-sync-sz", "同步缩放", sync_resize).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.sync_resize = !p.sync_resize;
                        }
                    });
                    cx.notify();
                })))
                .child(choice_button("bh-min-bg", "切窗最小化后台", min_inactive).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.minimize_inactive_on_switch = !p.minimize_inactive_on_switch;
                        }
                    });
                    cx.notify();
                })))
                .child(choice_button("bh-hide-act", "隐藏当前缩略图", hide_active).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.hide_active_thumbnail = !p.hide_active_thumbnail;
                        }
                    });
                    cx.notify();
                })))
                .child(choice_button("bh-title", "显示标题", show_title).on_click(cx.listener(|this, _, _, cx| {
                    this.mutate_config(|c| {
                        if let Some(p) = c.active_preset_mut() {
                            p.show_title = !p.show_title;
                        }
                    });
                    cx.notify();
                }))),
        )
        .child(setting_row(
            "缩略图 DPS 叠加模式",
            "在每个角色缩略图底部直接显示实时 OUT / IN 数字或 45 秒迷你双色曲线。",
            dps_mode_btns,
        ));

    let mut slots_card = section(
        "账号槽位（Account Slots）",
        active_preset.map(|p| format!("{} 个槽位 · {}px 间距", p.slots.len(), p.snap_gap_px).into()),
    )
    .child(toolbar);

    // 收集在线角色（未绑定到任何槽位的）用于 1-click 绑定
    let online_unbound: Vec<String> = app
        .live_assignments
        .iter()
        .filter(|a| !a.matched_by_character)
        .filter_map(|a| a.client.character_name.clone())
        .collect();

    if let Some(preset) = active_preset {
        let linked = preset.linked_eve_profile.as_deref().unwrap_or("未绑定");
        slots_card = slots_card.child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child(format!(
                    "关联 EVE 配置：{linked} · 拖动缩略图右下角 14px 可缩放，坐标自动写入 config.json"
                )),
        );

        for slot in &preset.slots {
            let slot_id = slot.id.clone();
            let slot_id_skip = slot.id.clone();
            let slot_id_x = slot.id.clone();
            let slot_id_xp = slot.id.clone();
            let slot_id_y = slot.id.clone();
            let slot_id_yp = slot.id.clone();
            let slot_id_sz0 = slot.id.clone();
            let slot_id_sz1 = slot.id.clone();
            let slot_id_sz2 = slot.id.clone();
            let slot_id_bind = slot.id.clone();
            let swatch = parse_hex_color(&slot.highlight_color);
            let live = app.live_assignments.iter().find(|a| a.slot_id == slot.id);
            let bound_uid = slot.eve_user_id.clone();
            let bound_acc_chars: Vec<String> = bound_uid
                .as_deref()
                .and_then(|uid| cfg.general.eve_accounts.iter().find(|a| a.user_id.trim() == uid))
                .map(|a| a.characters.clone())
                .unwrap_or_default();
            let chars_text = if let Some(ref uid) = bound_uid {
                if bound_acc_chars.is_empty() {
                    format!("账号 {uid}（暂未归组角色）")
                } else {
                    format!("账号 {uid} 旗下: {}", bound_acc_chars.join(" / "))
                }
            } else if slot.characters.is_empty() {
                "未绑定账号/角色".to_owned()
            } else {
                slot.characters.join(" / ")
            };
            let rect = slot.thumbnail_rect;
            let live_badge = live.map(|a| {
                let label = a
                    .client
                    .character_name
                    .clone()
                    .unwrap_or_else(|| "选人界面".to_owned());
                status_tag(format!("在线: {label}"), colors::ok())
            });
            let can_bind_char = online_unbound
                .first()
                .cloned()
                .filter(|_| bound_uid.is_none() && slot.characters.len() < 3);

            let mut acc_bind_row = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(3.))
                .pl(px(9.))
                .child(div().text_size(px(10.)).text_color(colors::dim()).child("绑定账号:"));
            {
                let sid_clr = slot.id.clone();
                acc_bind_row = acc_bind_row.child(
                    choice_button(
                        gpui::SharedString::from(format!("slot-acc-none-{}", slot.id)),
                        "不绑账号",
                        bound_uid.is_none(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let sid = sid_clr.clone();
                        this.mutate_config(|c| {
                            if let Some(s) = c
                                .active_preset_mut()
                                .and_then(|p| p.slots.iter_mut().find(|s| s.id == sid))
                            {
                                s.eve_user_id = None;
                            }
                        });
                        cx.notify();
                    })),
                );
            }
            for uid in &all_user_ids {
                let is_this = bound_uid.as_deref() == Some(uid.as_str());
                let sid_set = slot.id.clone();
                let uid_set = uid.clone();
                acc_bind_row = acc_bind_row.child(
                    choice_button(
                        gpui::SharedString::from(format!("slot-acc-{}-{uid}", slot.id)),
                        format!("账号 {uid}"),
                        is_this,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let sid = sid_set.clone();
                        let u = uid_set.clone();
                        this.mutate_config(|c| {
                            if let Some(s) = c
                                .active_preset_mut()
                                .and_then(|p| p.slots.iter_mut().find(|s| s.id == sid))
                            {
                                s.eve_user_id = Some(u);
                            }
                        });
                        cx.notify();
                    })),
                );
            }

            slots_card = slots_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(5.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(colors::line())
                    .bg(colors::panel2())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().w(px(3.)).h(px(24.)).rounded(px(1.)).bg(swatch))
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
                                                    .gap(px(5.))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(colors::fg())
                                                            .child(slot.name.clone()),
                                                    )
                                                    .when_some(bound_uid.clone(), |el, uid| {
                                                        el.child(status_tag(format!("账号 {uid}"), colors::accent2()))
                                                    })
                                                    .when_some(live_badge, |el, b| el.child(b))
                                                    .when(slot.skip_cycle, |el| {
                                                        el.child(status_tag("跳过循环", colors::muted()))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(colors::muted())
                                                    .child(format!(
                                                        "角色: {chars_text} · ({}, {}) {}×{} px",
                                                        rect.x, rect.y, rect.width, rect.height
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_none()
                                    .gap(px(3.))
                                    .when_some(can_bind_char, |el, cname| {
                                        let id_b = slot_id_bind.clone();
                                        let label = format!("绑定 {cname}");
                                        el.child(
                                            mini(
                                                gpui::SharedString::from(format!("slot-bind-{}", slot.id)),
                                                label,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let name = cname.clone();
                                                let sid = id_b.clone();
                                                this.mutate_config(|c| {
                                                    if let Some(p) = c.active_preset_mut()
                                                        && let Some(s) = p.slots.iter_mut().find(|s| s.id == sid)
                                                    {
                                                        s.bind_character(name);
                                                    }
                                                });
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .child(
                                        choice_button(
                                            gpui::SharedString::from(format!("slot-skip-{}", slot.id)),
                                            "跳过",
                                            slot.skip_cycle,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let sid = slot_id_skip.clone();
                                            this.mutate_config(|c| {
                                                if let Some(p) = c.active_preset_mut()
                                                    && let Some(s) = p.slots.iter_mut().find(|s| s.id == sid)
                                                {
                                                    s.skip_cycle = !s.skip_cycle;
                                                }
                                            });
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        mini(
                                            gpui::SharedString::from(format!("slot-del-{}", slot.id)),
                                            "删除",
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.mutate_config(|c| {
                                                c.remove_slot(&slot_id);
                                            });
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    // 按 EVE 账号 ID 绑定行
                    .when(!all_user_ids.is_empty(), |el| el.child(acc_bind_row))
                    // 像素精确微调行
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.))
                            .pl(px(9.))
                            .child(mini(gpui::SharedString::from(format!("xm-{}", slot.id)), "X-10").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_x.clone();
                                    this.mutate_config(|c| {
                                        if let Some(s) = c.active_preset_mut().and_then(|p| p.slots.iter_mut().find(|s| s.id == sid)) {
                                            s.thumbnail_rect.x -= 10;
                                        }
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("xp-{}", slot.id)), "X+10").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_xp.clone();
                                    this.mutate_config(|c| {
                                        if let Some(s) = c.active_preset_mut().and_then(|p| p.slots.iter_mut().find(|s| s.id == sid)) {
                                            s.thumbnail_rect.x += 10;
                                        }
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("ym-{}", slot.id)), "Y-10").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_y.clone();
                                    this.mutate_config(|c| {
                                        if let Some(s) = c.active_preset_mut().and_then(|p| p.slots.iter_mut().find(|s| s.id == sid)) {
                                            s.thumbnail_rect.y -= 10;
                                        }
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("yp-{}", slot.id)), "Y+10").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_yp.clone();
                                    this.mutate_config(|c| {
                                        if let Some(s) = c.active_preset_mut().and_then(|p| p.slots.iter_mut().find(|s| s.id == sid)) {
                                            s.thumbnail_rect.y += 10;
                                        }
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("sz0-{}", slot.id)), "264×148").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_sz0.clone();
                                    this.mutate_config(|c| {
                                        if let Some(p) = c.active_preset_mut() {
                                            if p.sync_resize {
                                                layout::sync_resize_slots_with_utility(
                                                    &mut p.slots,
                                                    Some(&mut p.utility_slot),
                                                    264,
                                                    148,
                                                );
                                            } else if let Some(s) = p.slots.iter_mut().find(|s| s.id == sid) {
                                                s.thumbnail_rect.width = 264;
                                                s.thumbnail_rect.height = 148;
                                            }
                                        }
                                        c.sync_utility_slot_to_widget();
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("sz1-{}", slot.id)), "320×180").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_sz1.clone();
                                    this.mutate_config(|c| {
                                        if let Some(p) = c.active_preset_mut() {
                                            if p.sync_resize {
                                                layout::sync_resize_slots_with_utility(
                                                    &mut p.slots,
                                                    Some(&mut p.utility_slot),
                                                    320,
                                                    180,
                                                );
                                            } else if let Some(s) = p.slots.iter_mut().find(|s| s.id == sid) {
                                                s.thumbnail_rect.width = 320;
                                                s.thumbnail_rect.height = 180;
                                            }
                                        }
                                        c.sync_utility_slot_to_widget();
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(mini(gpui::SharedString::from(format!("sz2-{}", slot.id)), "384×216").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let sid = slot_id_sz2.clone();
                                    this.mutate_config(|c| {
                                        if let Some(p) = c.active_preset_mut() {
                                            if p.sync_resize {
                                                layout::sync_resize_slots_with_utility(
                                                    &mut p.slots,
                                                    Some(&mut p.utility_slot),
                                                    384,
                                                    216,
                                                );
                                            } else if let Some(s) = p.slots.iter_mut().find(|s| s.id == sid) {
                                                s.thumbnail_rect.width = 384;
                                                s.thumbnail_rect.height = 216;
                                            }
                                        }
                                        c.sync_utility_slot_to_widget();
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            );
        }
    }

    // 功能窗槽位（第 4 格 · 可扩展模块）
    let mut utility_card = section(
        "功能窗槽位（第 4 格 · 可扩展模块）",
        active_preset.map(|p| p.utility_slot.widget.label().into()),
    );
    if let Some(preset) = active_preset {
        let u = &preset.utility_slot;
        let ur = u.rect;
        let dps_on = cfg.general.dps_overlay.enabled;
        let u_accent = parse_hex_color(&u.highlight_color);
        utility_card = utility_card
            .child(setting_row(
                "挂载模块",
                "当前默认挂载实时 DPS 曲线，后续可扩展其他功能模块并复用同一槽位坐标与磁吸。",
                div()
                    .flex()
                    .flex_row()
                    .gap(px(3.))
                    .child(
                        choice_button(
                            "util-kind-dps",
                            "实时 DPS 曲线",
                            u.enabled && u.widget == UtilityWidgetKind::DpsGraph,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mutate_config(|c| {
                                if let Some(p) = c.active_preset_mut() {
                                    p.utility_slot.enabled = true;
                                    p.utility_slot.widget = UtilityWidgetKind::DpsGraph;
                                }
                                c.general.dps_overlay.enabled = true;
                                c.sync_utility_slot_to_widget();
                            });
                            cx.notify();
                        })),
                    )
                    .child(
                        choice_button(
                            "util-kind-none",
                            "空置",
                            !u.enabled || u.widget == UtilityWidgetKind::None,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mutate_config(|c| {
                                if let Some(p) = c.active_preset_mut() {
                                    p.utility_slot.enabled = false;
                                    p.utility_slot.widget = UtilityWidgetKind::None;
                                }
                                c.general.dps_overlay.enabled = false;
                            });
                            cx.notify();
                        })),
                    ),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .py(px(3.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w(px(8.))
                                    .h(px(8.))
                                    .rounded(px(2.))
                                    .bg(u_accent),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(colors::fg())
                                    .child(format!(
                                        "{} · ({}, {}) {}×{}",
                                        u.name, ur.x, ur.y, ur.width, ur.height
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.))
                            .child(
                                choice_button(
                                    "util-vis",
                                    if dps_on && u.enabled { "显示中" } else { "已隐藏" },
                                    dps_on && u.enabled,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mutate_config(|c| {
                                        let next = !c.general.dps_overlay.enabled;
                                        c.general.dps_overlay.enabled = next;
                                        if next {
                                            if let Some(p) = c.active_preset_mut() {
                                                p.utility_slot.enabled = true;
                                                p.utility_slot.widget = UtilityWidgetKind::DpsGraph;
                                            }
                                            c.sync_utility_slot_to_widget();
                                        }
                                    });
                                    cx.notify();
                                })),
                            )
                            .child(mini("util-xm", "X-10").on_click(cx.listener(|this, _, _, cx| {
                                this.mutate_config(|c| {
                                    if let Some(p) = c.active_preset_mut() {
                                        p.utility_slot.rect.x -= 10;
                                    }
                                    c.sync_utility_slot_to_widget();
                                });
                                cx.notify();
                            })))
                            .child(mini("util-xp", "X+10").on_click(cx.listener(|this, _, _, cx| {
                                this.mutate_config(|c| {
                                    if let Some(p) = c.active_preset_mut() {
                                        p.utility_slot.rect.x += 10;
                                    }
                                    c.sync_utility_slot_to_widget();
                                });
                                cx.notify();
                            })))
                            .child(mini("util-ym", "Y-10").on_click(cx.listener(|this, _, _, cx| {
                                this.mutate_config(|c| {
                                    if let Some(p) = c.active_preset_mut() {
                                        p.utility_slot.rect.y -= 10;
                                    }
                                    c.sync_utility_slot_to_widget();
                                });
                                cx.notify();
                            })))
                            .child(mini("util-yp", "Y+10").on_click(cx.listener(|this, _, _, cx| {
                                this.mutate_config(|c| {
                                    if let Some(p) = c.active_preset_mut() {
                                        p.utility_slot.rect.y += 10;
                                    }
                                    c.sync_utility_slot_to_widget();
                                });
                                cx.notify();
                            })))
                            .child(mini_primary("util-align-2x2", "对齐到 2×2 网格").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.mutate_config(|c| {
                                        if let Some(p) = c.active_preset_mut() && !p.slots.is_empty() {
                                            p.snap_gap_px = 0;
                                            p.utility_slot.enabled = true;
                                            let origin = (p.slots[0].thumbnail_rect.x, p.slots[0].thumbnail_rect.y);
                                            layout::align_slots_with_utility(
                                                &mut p.slots,
                                                Some(&mut p.utility_slot),
                                                AlignMode::Grid { cols: 2 },
                                                origin,
                                                0,
                                            );
                                        }
                                        c.sync_utility_slot_to_widget();
                                    });
                                    cx.notify();
                                },
                            ))),
                    ),
            );
    }

    // 热键与循环组编辑器（实时热生效，支持鼠标侧键与 @game 作用域）
    let mut hk_card = section("全局热键与循环组（点击录入 · 支持 Mouse3/4/5 与 @game）", None);
    if active_preset.is_some() {
        let rows: Vec<(String, String, KeyCaptureTarget)> = vec![
            ("hk-fwd".to_owned(), "主循环：下一个窗口".to_owned(), KeyCaptureTarget::ExBuddyCycleForward),
            ("hk-bwd".to_owned(), "主循环：上一个窗口".to_owned(), KeyCaptureTarget::ExBuddyCycleBackward),
            ("hk-hide".to_owned(), "显示 / 隐藏全部缩略图".to_owned(), KeyCaptureTarget::ExBuddyToggleHide),
            ("hk-min".to_owned(), "最小化全部客户端".to_owned(), KeyCaptureTarget::ExBuddyMinimizeAll),
            ("hk-reply".to_owned(), "唤起回复中转输入条".to_owned(), KeyCaptureTarget::ExBuddyReplyBar),
            ("hk-reset".to_owned(), "一键拉回主屏可见区".to_owned(), KeyCaptureTarget::ExBuddyResetPositions),
        ];
        for (id_s, label, target) in rows {
            let cur = app.get_exbuddy_hotkey(&target);
            let is_cap = app.capturing_key.as_ref() == Some(&target);
            let t_cap = target.clone();
            let t_m4 = target.clone();
            let t_m5 = target.clone();
            let t_sc = target.clone();
            let t_clr = target.clone();
            hk_card = hk_card.child(setting_row(
                label,
                if cur.as_deref().is_some_and(|s| s.ends_with("@game")) {
                    "作用域：仅 EVE 前台生效"
                } else {
                    "作用域：全局生效"
                },
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.))
                    .child(status_tag(
                        if is_cap {
                            "请按键...".to_owned()
                        } else {
                            cur.clone().unwrap_or_else(|| "未绑定".to_owned())
                        },
                        if is_cap { colors::accent() } else { colors::accent2() },
                    ))
                    .child(mini(gpui::SharedString::from(format!("{id_s}-cap")), "录入").on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.begin_key_capture(t_cap.clone(), window, cx);
                            cx.notify();
                        }),
                    ))
                    .child(mini(gpui::SharedString::from(format!("{id_s}-m4")), "M4").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.set_exbuddy_hotkey(&t_m4, Some("Mouse4@game".to_owned()));
                            cx.notify();
                        }),
                    ))
                    .child(mini(gpui::SharedString::from(format!("{id_s}-m5")), "M5").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.set_exbuddy_hotkey(&t_m5, Some("Mouse5@game".to_owned()));
                            cx.notify();
                        }),
                    ))
                    .when(cur.is_some(), |el| {
                        el.child(mini(gpui::SharedString::from(format!("{id_s}-sc")), "切作用域").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_exbuddy_hotkey_scope(&t_sc);
                                cx.notify();
                            }),
                        ))
                        .child(mini(gpui::SharedString::from(format!("{id_s}-clr")), "清除").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.set_exbuddy_hotkey(&t_clr, None);
                                cx.notify();
                            }),
                        ))
                    }),
            ));
        }

        if let Some(preset) = active_preset {
            for (idx, s) in preset.slots.iter().enumerate() {
                let target = KeyCaptureTarget::ExBuddySlotDirect(s.id.clone());
                let cur = s.direct_hotkey.clone();
                let is_cap = app.capturing_key.as_ref() == Some(&target);
                let t_cap = target.clone();
                let t_clr = target.clone();
                hk_card = hk_card.child(setting_row(
                    format!("直切槽位 {} ({})", idx + 1, s.name),
                    "一键切到该账号槽位。",
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(3.))
                        .child(status_tag(
                            if is_cap {
                                "请按键...".to_owned()
                            } else {
                                cur.clone().unwrap_or_else(|| "未绑定".to_owned())
                            },
                            if is_cap { colors::accent() } else { colors::info() },
                        ))
                        .child(mini(gpui::SharedString::from(format!("hk-s-{}-cap", s.id)), "录入").on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.begin_key_capture(t_cap.clone(), window, cx);
                                cx.notify();
                            }),
                        ))
                        .when(cur.is_some(), |el| {
                            el.child(mini(gpui::SharedString::from(format!("hk-s-{}-clr", s.id)), "清除").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.set_exbuddy_hotkey(&t_clr, None);
                                    cx.notify();
                                }),
                            ))
                        }),
                ));
            }
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(page_title(
            "槽位与浮窗",
            "随时热切换 EXBuddy 外壳缩略图、功能窗与切窗热键（完全独立，不修改 EVE 游戏内任何设置）。",
            Option::<gpui::Div>::None,
        ))
        .child(preset_card)
        .child(accounts_card)
        .child(behavior_card)
        .child(slots_card)
        .child(utility_card)
        .child(hk_card)
}
