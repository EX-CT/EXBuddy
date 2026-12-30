//! 延续 EXFA `parts.rs` 风格的紧凑战术组件：极细边框、3px 圆角、暗金高亮。

use exbuddy_core::{AccountSlot, CheckSeverity, MonitorInfo, UtilitySlot};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, img, px,
};

use crate::assets::BRAND_LOGO_PATH;
use crate::theme::colors;

/// 可点击的紧凑元素 trait。
pub trait Clickable:
    InteractiveElement
    + StatefulInteractiveElement
    + ParentElement
    + Styled
    + FluentBuilder
    + IntoElement
    + 'static
{
}

impl<
    T: InteractiveElement
        + StatefulInteractiveElement
        + ParentElement
        + Styled
        + FluentBuilder
        + IntoElement
        + 'static,
> Clickable for T
{
}

/// EXFA 风格小型按钮（`h: 20px`, `rounded(3px)`, `border_1(line2)`）。
pub fn mini(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(20.))
        .px(px(6.))
        .rounded(px(3.))
        .border_1()
        .border_color(colors::line2())
        .bg(colors::panel2())
        .text_size(px(11.))
        .text_color(colors::fg())
        .whitespace_nowrap()
        .hover(|s| s.border_color(colors::accent()).text_color(colors::accent2()))
        .child(label.into())
}

/// EXFA 风格主操作小按钮（暗金描边填充）。
pub fn mini_primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(20.))
        .px(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(colors::accent())
        .bg(colors::accent())
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors::bg())
        .whitespace_nowrap()
        .hover(|s| s.bg(colors::accent2()).border_color(colors::accent2()))
        .child(label.into())
}

/// EXFA 风格选中态切换按钮（开/关、预设选择、模式切换）。
pub fn choice_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    mini(id, label).when(on, |view| {
        view.bg(colors::selected())
            .border_color(colors::accent())
            .text_color(colors::accent2())
    })
}

/// EXFA 风格底部横线标签页。
pub fn tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.))
        .px(px(9.))
        .border_b_2()
        .whitespace_nowrap()
        .text_size(px(11.5))
        .when(on, |v| {
            v.border_color(colors::accent())
                .text_color(colors::accent2())
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!on, |v| {
            v.border_color(gpui::transparent_black())
                .text_color(colors::muted())
        })
        .hover(|s| s.text_color(colors::fg()))
        .child(label.into())
}

/// 顶栏品牌锁定（EXBuddy 姊妹金结徽章 + `EXBUDDY` 字体标 + `EX-CT` 军团标）。
pub fn brand_lockup() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .flex_none()
        .child(
            div()
                .flex_none()
                .size(px(22.))
                .rounded(px(3.))
                .border_1()
                .border_color(colors::line2())
                .overflow_hidden()
                .bg(colors::bg())
                .child(img(BRAND_LOGO_PATH).size_full()),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(colors::accent())
                .child("EXBUDDY"),
        )
        .child(
            div()
                .px(px(4.))
                .py(px(1.))
                .rounded(px(2.))
                .border_1()
                .border_color(colors::line2())
                .bg(colors::panel2())
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors::accent2())
                .child("EX-CT"),
        )
}

/// 按检查严重等级返回 EXFA 色值。
pub fn severity_color(severity: CheckSeverity) -> Hsla {
    match severity {
        CheckSeverity::Ok => colors::ok(),
        CheckSeverity::Info => colors::info(),
        CheckSeverity::Warn => colors::warn(),
        CheckSeverity::Error => colors::bad(),
    }
}

/// 紧凑战术状态标签（2px 圆角 + 极细同色描边 + 微透明底）。
pub fn status_tag(text: impl Into<SharedString>, color: Hsla) -> Div {
    let mut border = color;
    border.a = 0.55;
    let mut bg = color;
    bg.a = 0.14;
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(5.))
        .py(px(1.))
        .rounded(px(2.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .whitespace_nowrap()
        .child(div().size(px(5.)).rounded(px(999.)).bg(color))
        .child(text.into())
}

/// EXFA 风格边框面板容器（金色标题行 + 可选右侧摘要）。
pub fn section(title: impl Into<SharedString>, right: Option<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(4.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(3.))
        .border_1()
        .border_color(colors::line())
        .bg(colors::panel())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pb(px(3.))
                .border_b_1()
                .border_color(colors::line())
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::accent())
                        .child(title.into()),
                )
                .when_some(right, |el, r| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors::accent2())
                            .child(r),
                    )
                }),
        )
}

/// 紧凑页面标题栏。
pub fn page_title(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: Option<impl IntoElement>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .pb(px(6.))
        .border_b_1()
        .border_color(colors::line())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::fg())
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors::muted())
                        .child(subtitle.into()),
                ),
        )
        .when_some(right, |el, r| el.child(r))
}

/// 紧凑键值信息行（`1px` 细分隔线）。
pub fn kv_row(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    value_color: Option<Hsla>,
) -> Div {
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
                .text_size(px(11.5))
                .text_color(colors::muted())
                .child(label.into()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(value_color.unwrap_or_else(colors::fg))
                .child(value.into()),
        )
}

/// 紧凑设置行（左侧标题与简短说明，右侧控件）。
pub fn setting_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(5.))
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
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors::fg())
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors::muted())
                        .child(description.into()),
                ),
        )
        .child(control)
}

/// 解析 `#RRGGBB` 颜色字符串，失败时回退 EXFA 金色。
pub fn parse_hex_color(hex: &str) -> Hsla {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6
        && let Ok(rgb) = u32::from_str_radix(clean, 16)
    {
        return gpui::rgb(rgb).into();
    }
    colors::accent()
}

/// 右侧遥测栏中的「槽位布局微缩图」：按显示器、账号槽位与功能窗槽位的真实像素坐标等比缩放。
pub fn slot_minimap(
    slots: &[AccountSlot],
    utility: Option<&UtilitySlot>,
    monitors: &[MonitorInfo],
) -> Div {
    const CANVAS_W: f32 = 244.0;
    const CANVAS_H: f32 = 140.0;
    const PAD: f32 = 6.0;

    let canvas = div()
        .relative()
        .w(px(CANVAS_W))
        .h(px(CANVAS_H))
        .rounded(px(2.))
        .border_1()
        .border_color(colors::line2())
        .bg(colors::bg())
        .overflow_hidden();

    let util_opt = utility.filter(|u| u.enabled);
    if slots.is_empty() && util_opt.is_none() && monitors.is_empty() {
        return canvas.flex().items_center().justify_center().child(
            div()
                .text_size(px(11.))
                .text_color(colors::dim())
                .child("暂无槽位"),
        );
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for m in monitors {
        min_x = min_x.min(m.x as f32);
        min_y = min_y.min(m.y as f32);
        max_x = max_x.max((m.x + m.width as i32) as f32);
        max_y = max_y.max((m.y + m.height as i32) as f32);
    }
    for s in slots {
        let r = s.thumbnail_rect;
        min_x = min_x.min(r.x as f32);
        min_y = min_y.min(r.y as f32);
        max_x = max_x.max((r.x + r.width as i32) as f32);
        max_y = max_y.max((r.y + r.height as i32) as f32);
    }
    if let Some(u) = util_opt {
        let r = u.rect;
        min_x = min_x.min(r.x as f32);
        min_y = min_y.min(r.y as f32);
        max_x = max_x.max((r.x + r.width as i32) as f32);
        max_y = max_y.max((r.y + r.height as i32) as f32);
    }

    let world_w = (max_x - min_x).max(1.0);
    let world_h = (max_y - min_y).max(1.0);
    let avail_w = CANVAS_W - 2.0 * PAD;
    let avail_h = CANVAS_H - 2.0 * PAD;
    let scale = (avail_w / world_w).min(avail_h / world_h);
    let offset_x = PAD + (avail_w - world_w * scale) * 0.5;
    let offset_y = PAD + (avail_h - world_h * scale) * 0.5;

    let mut rendered = canvas;

    // 1. 先绘制真实显示器边界作为参考底图
    for (i, m) in monitors.iter().enumerate() {
        let left = offset_x + (m.x as f32 - min_x) * scale;
        let top = offset_y + (m.y as f32 - min_y) * scale;
        let w = (m.width as f32 * scale).max(2.0);
        let h = (m.height as f32 * scale).max(2.0);
        rendered = rendered.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(colors::line())
                .bg(colors::panel())
                .overflow_hidden()
                .child(
                    div()
                        .pl(px(3.))
                        .pt(px(1.))
                        .text_size(px(8.5))
                        .text_color(colors::dim())
                        .child(format!("屏{}", i + 1)),
                ),
        );
    }

    // 2. 再按同一比例绘制各槽位真实矩形（不做人为最小比例膨胀，避免假重叠）
    for (idx, slot) in slots.iter().enumerate() {
        let r = slot.thumbnail_rect;
        let left = offset_x + (r.x as f32 - min_x) * scale;
        let top = offset_y + (r.y as f32 - min_y) * scale;
        let w = (r.width as f32 * scale).max(10.0);
        let h = (r.height as f32 * scale).max(8.0);
        let show_size = w >= 42.0 && h >= 26.0;
        let accent = parse_hex_color(&slot.highlight_color);
        let mut fill = accent;
        fill.a = 0.22;

        rendered = rendered.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(accent)
                .bg(fill)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(if w >= 24.0 { 9.5 } else { 7.5 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::fg())
                        .child(format!("S{}", idx + 1)),
                )
                .when(show_size, |el| {
                    el.child(
                        div()
                            .text_size(px(8.))
                            .text_color(colors::muted())
                            .child(format!("{}×{}", r.width, r.height)),
                    )
                }),
        );
    }

    // 3. 若功能窗槽位启用，同样按真实比例绘制第 4 格
    if let Some(u) = util_opt {
        let r = u.rect;
        let left = offset_x + (r.x as f32 - min_x) * scale;
        let top = offset_y + (r.y as f32 - min_y) * scale;
        let w = (r.width as f32 * scale).max(10.0);
        let h = (r.height as f32 * scale).max(8.0);
        let accent = parse_hex_color(&u.highlight_color);
        let mut fill = accent;
        fill.a = 0.22;
        let short = match u.widget {
            exbuddy_core::UtilityWidgetKind::DpsGraph => "DPS",
            exbuddy_core::UtilityWidgetKind::None => "功能",
        };
        rendered = rendered.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(accent)
                .bg(fill)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(if w >= 24.0 { 8.5 } else { 7.0 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors::fg())
                        .child(short),
                ),
        );
    }
    rendered
}
