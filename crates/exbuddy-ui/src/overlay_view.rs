//! EXBuddy 通用透明无焦点浮窗与回复中转条（GPUI Kit，EXFA 暗金风格）。
//!
//! - 不绑定任何大模型 SDK / API Key，纯展示外部 Agent（通过 MCP / WebSocket）推回的消息卡片；
//! - 底部回复中转输入条：输入中文后附带命中的 SDE 术语发给外部翻译 Agent；
//! - 外部 Agent 返回译文后展示「回译核对」卡片，并提供「复制译文」与「切回游戏粘贴」（100% 合规）。

use std::sync::mpsc::Sender;

use exbuddy_bridge::{OverlayFeedItem, ReplyRequestPayload, ReplyStagedPayload};
use exbuddy_logs::sde::annotate_terms;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px, rgba,
};
use uuid::Uuid;

use crate::components::{choice_button, mini, mini_primary, status_tag, tab};
use crate::theme::{self, colors};

/// 浮窗发回主协调器的动作。
#[derive(Debug, Clone)]
pub enum OverlayAction {
    /// 用户提交了一段待翻译回复文本。
    SendReplyRequest(ReplyRequestPayload),
    /// 复制译文并请求切回最近活动的 EVE 客户端（手动 Ctrl+V 发送）。
    CopyAndReturnToGame(String),
}

/// 浮窗过滤分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlayFilter {
    /// 全部消息。
    #[default]
    All,
    /// 仅翻译流。
    Translation,
    /// 仅预警流。
    Intel,
    /// 仅外部 Agent 通知。
    Agent,
}

/// EXBuddy 通用透明浮窗视图。
pub struct OverlayView {
    /// 当前过滤标签。
    pub filter: OverlayFilter,
    /// 已接收的消息卡片（新消息在末尾）。
    pub items: Vec<OverlayFeedItem>,
    /// 最近暂存的回复译文卡片。
    pub staged_reply: Option<ReplyStagedPayload>,
    /// 回复输入框状态。
    reply_input: Entity<InputState>,
    /// 输入订阅。
    _sub: Subscription,
    /// 动作发送端。
    action_tx: Option<Sender<OverlayAction>>,
    /// 浮窗背景不透明度（0.35～1.0）。
    pub opacity: f32,
}

impl OverlayView {
    /// 创建浮窗视图。
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        action_tx: Option<Sender<OverlayAction>>,
        opacity: f32,
    ) -> Self {
        let reply_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入中文回复，按 Enter 发给外部翻译 Agent…")
        });
        let sub = cx.subscribe_in(&reply_input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_reply(window, cx);
            }
        });
        Self {
            filter: OverlayFilter::All,
            items: Vec::new(),
            staged_reply: None,
            reply_input,
            _sub: sub,
            action_tx,
            opacity: opacity.clamp(0.35, 1.0),
        }
    }

    /// 推入一条外部消息卡片。
    pub fn push_item(&mut self, item: OverlayFeedItem) {
        self.items.push(item);
        if self.items.len() > 200 {
            let drop_n = self.items.len() - 200;
            self.items.drain(0..drop_n);
        }
    }

    /// 更新暂存回复卡片。
    pub fn set_staged_reply(&mut self, reply: ReplyStagedPayload) {
        self.staged_reply = Some(reply);
    }

    /// 聚焦回复输入框。
    pub fn focus_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reply_input.update(cx, |state, cx| state.focus(window, cx));
    }

    fn submit_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply_input.read(cx).value().to_string();
        let clean = text.trim().to_owned();
        if clean.is_empty() {
            return;
        }
        let terms: Vec<String> = annotate_terms(&clean, &[])
            .into_iter()
            .map(|t| format!("{}={}", t.zh, t.en))
            .collect();
        let payload = ReplyRequestPayload {
            request_id: Uuid::new_v4().to_string(),
            channel: match self.filter {
                OverlayFilter::All => "local".to_owned(),
                OverlayFilter::Translation => "translation".to_owned(),
                OverlayFilter::Intel => "intel".to_owned(),
                OverlayFilter::Agent => "agent".to_owned(),
            },
            source_text: clean,
            target_lang_hint: None,
            sde_terms: terms,
        };
        if let Some(tx) = &self.action_tx {
            let _ = tx.send(OverlayAction::SendReplyRequest(payload));
        }
        self.reply_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    fn filtered_items(&self) -> Vec<&OverlayFeedItem> {
        self.items
            .iter()
            .filter(|it| match self.filter {
                OverlayFilter::All => true,
                OverlayFilter::Translation => {
                    it.translated_text.is_some() || it.channel.contains("翻译")
                }
                OverlayFilter::Intel => {
                    it.channel.contains("预警")
                        || it.channel.eq_ignore_ascii_case("intel")
                        || it.level == "warn"
                        || it.level == "error"
                }
                OverlayFilter::Agent => {
                    it.source_agent != "Chatlog"
                }
            })
            .collect()
    }
}

impl Render for OverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let alpha = (self.opacity * 255.0) as u32;
        let bg_hex = (0x0b08_0700) | (alpha & 0xFF);
        let bg = rgba(bg_hex);

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(28.))
            .px(px(8.))
            .bg(colors::panel())
            .border_b_1()
            .border_color(colors::line())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        tab("ov-all", "全部", self.filter == OverlayFilter::All)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter = OverlayFilter::All;
                                cx.notify();
                            })),
                    )
                    .child(
                        tab("ov-tr", "翻译", self.filter == OverlayFilter::Translation)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter = OverlayFilter::Translation;
                                cx.notify();
                            })),
                    )
                    .child(
                        tab("ov-intel", "预警", self.filter == OverlayFilter::Intel)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter = OverlayFilter::Intel;
                                cx.notify();
                            })),
                    )
                    .child(
                        tab("ov-agent", "Agent", self.filter == OverlayFilter::Agent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter = OverlayFilter::Agent;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                mini("ov-clear", "清空").on_click(cx.listener(|this, _, _, cx| {
                    this.items.clear();
                    cx.notify();
                })),
            );

        let items = self.filtered_items();
        let mut feed = div()
            .id("overlay-feed-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(6.))
            .gap(px(4.));

        if items.is_empty() {
            feed = feed.child(
                div()
                    .p(px(12.))
                    .text_size(px(11.5))
                    .text_color(colors::dim())
                    .child("等待外部翻译 / 预警 / 战术 Agent 通过 MCP 或 WebSocket 推送消息…"),
            );
        } else {
            for item in items.into_iter().rev().take(80).rev() {
                let color = match item.level.as_str() {
                    "error" => colors::bad(),
                    "warn" => colors::warn(),
                    "ok" => colors::ok(),
                    _ => colors::accent(),
                };
                let copy_text = item
                    .translated_text
                    .clone()
                    .unwrap_or_else(|| item.original_text.clone());

                feed = feed.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .p(px(6.))
                        .rounded(px(2.))
                        .border_l_2()
                        .border_color(color)
                        .bg(colors::panel2())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(status_tag(item.channel.clone(), color))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(colors::fg())
                                                .child(item.speaker.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(colors::dim())
                                                .child(format!("{} · {}", item.timestamp, item.source_agent)),
                                        ),
                                )
                                .child(
                                    mini(
                                        gpui::SharedString::from(format!("ov-cp-{}", item.id)),
                                        "复制",
                                    )
                                    .on_click(move |_, _, _| {
                                        let _ = exbuddy_win32::clipboard::set_clipboard_text(&copy_text);
                                    }),
                                ),
                        )
                        .when_some(item.translated_text.clone(), |el, tr| {
                            el.child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(colors::fg())
                                    .child(tr),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(if item.translated_text.is_some() {
                                    colors::muted()
                                } else {
                                    colors::fg()
                                })
                                .child(item.original_text.clone()),
                        ),
                );
            }
        }

        // 已暂存的回复翻译卡片
        let staged_card = self.staged_reply.clone().map(|reply| {
            let txt_copy = reply.translated_text.clone();
            let txt_return = reply.translated_text.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .mx(px(6.))
                .mb(px(4.))
                .p(px(6.))
                .rounded(px(2.))
                .border_1()
                .border_color(colors::accent())
                .bg(colors::selected())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(status_tag(format!("回复译文 · {}", reply.channel), colors::accent2()))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(4.))
                                .child(mini("ov-rp-copy", "复制").on_click(move |_, _, _| {
                                    let _ = exbuddy_win32::clipboard::set_clipboard_text(&txt_copy);
                                }))
                                .child(
                                    mini_primary("ov-rp-return", "复制并回游戏").on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(tx) = &this.action_tx {
                                                let _ = tx.send(OverlayAction::CopyAndReturnToGame(
                                                    txt_return.clone(),
                                                ));
                                            }
                                            cx.notify();
                                        }),
                                    ),
                                )
                                .child(choice_button("ov-rp-close", "×", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.staged_reply = None;
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(colors::fg())
                        .child(reply.translated_text),
                )
                .when_some(reply.back_check_text, |el, back| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::muted())
                            .child(format!("回译核对: {back}")),
                    )
                })
        });

        let reply_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .p(px(6.))
            .bg(colors::panel())
            .border_t_1()
            .border_color(colors::line())
            .child(div().flex_1().min_w_0().child(Input::new(&self.reply_input)))
            .child(
                mini_primary("ov-send-reply", "发给 Agent").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.submit_reply(window, cx);
                    },
                )),
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .font(theme::text_font())
            .text_xs()
            .bg(bg)
            .text_color(colors::fg())
            .border_1()
            .border_color(colors::line2())
            .child(header)
            .child(feed)
            .when_some(staged_card, |el, card| el.child(card))
            .child(reply_bar)
    }
}
