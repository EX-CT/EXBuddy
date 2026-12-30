//! EXFA 暗金战术配色与 Windows 中文 ClearType 字体栈（延续 `D:\AIWorkspace\EXFA` 风格）。

use exbuddy_core::ThemePreference;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Font, FontFallbacks, Hsla, Window, font, px, rgb, rgba};

/// EXFA 原生色板（与 `EXFA-App/apps/desktop/src/ui/colors.rs` 保持一致）。
pub mod colors {
    use super::*;

    macro_rules! colors {
        ($($name:ident = $hex:expr;)*) => {
            $(
                /// EXFA 色板常量。
                pub fn $name() -> Hsla {
                    rgb($hex).into()
                }
            )*
        };
    }

    colors! {
        bg = 0x0b0807;
        panel = 0x14100d;
        panel2 = 0x1b1511;
        line = 0x2c231c;
        line2 = 0x3a2e24;
        fg = 0xe8e0d4;
        muted = 0x9a8e80;
        dim = 0x6b6156;
        accent = 0xd9a640;
        accent2 = 0xf2c96b;
        bad = 0xe5484d;
        warn = 0xf0883e;
        ok = 0x5fbf77;
        info = 0x7aa7d9;
        officer = 0xb48ee0;
    }

    /// 选中态金色微光底色。
    pub fn selected() -> Hsla {
        rgba(0xd9a64024).into()
    }

    /// 悬停态金色微光底色。
    pub fn hover() -> Hsla {
        rgba(0xd9a64012).into()
    }

    /// 槽位/图表序列色板。
    pub fn series(index: usize) -> Hsla {
        [accent(), info(), ok(), officer(), warn(), bad(), fg()][index % 7]
    }
}

/// EXFA 的中文回退字体栈：拉丁字符走系统字体，中文显式锁死雅黑/Noto/苹方，避免英文系统混入日文/繁体字形。
pub fn text_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(
            ["Microsoft YaHei UI", "Microsoft YaHei", "Noto Sans SC", "PingFang SC"]
                .map(str::to_owned)
                .to_vec(),
        )),
        ..font(".SystemUIFont")
    }
}

/// 应用 EXFA 暗金战术主题到 GPUI Kit 全局 `Theme`。
pub fn apply_exfa_theme(cx: &mut App) {
    let available = cx.text_system().all_font_names();
    let mono_font = ["Cascadia Mono", "Consolas", "Courier New"]
        .into_iter()
        .find(|name| available.iter().any(|a| a.eq_ignore_ascii_case(name)));

    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = px(3.);
        theme.radius_lg = px(4.);
        theme.shadow = false;
        theme.font_size = px(12.);
        if let Some(mono) = mono_font {
            theme.mono_font_family = mono.into();
        }
        theme.mono_font_size = px(11.5);

        let c = &mut theme.colors;
        c.background = colors::bg();
        c.foreground = colors::fg();
        c.border = colors::line2();
        c.input = colors::line2();
        c.muted = colors::panel2();
        c.muted_foreground = colors::muted();
        c.accent = colors::selected();
        c.accent_foreground = colors::accent2();
        c.primary = colors::accent();
        c.primary_hover = colors::accent2();
        c.primary_active = colors::accent2();
        c.primary_foreground = colors::bg();
        c.button_primary = colors::accent();
        c.button_primary_hover = colors::accent2();
        c.button_primary_active = colors::accent2();
        c.button_primary_foreground = colors::bg();
        c.secondary = colors::panel2();
        c.secondary_hover = colors::line();
        c.secondary_active = colors::line2();
        c.secondary_foreground = colors::fg();
        c.button = colors::panel2();
        c.button_hover = colors::line();
        c.button_active = colors::line2();
        c.button_foreground = colors::fg();
        c.popover = colors::panel();
        c.popover_foreground = colors::fg();
        c.ring = colors::accent();
        c.caret = colors::accent2();
        c.selection = rgba(0xd9a64050).into();
        c.list = colors::panel();
        c.list_hover = colors::hover();
        c.list_active = colors::selected();
        c.list_active_border = colors::accent();
        c.danger = colors::bad();
        c.warning = colors::warn();
        c.success = colors::ok();
        c.info = colors::info();
        c.blue = colors::info();
        c.progress_bar = colors::accent();
        c.scrollbar = rgba(0x00000000).into();
        c.scrollbar_thumb = colors::line2();
        c.scrollbar_thumb_hover = colors::dim();
        c.drag_border = colors::accent();
        c.title_bar = colors::panel();
        c.status_bar = colors::panel();
        c.status_bar_border = colors::line();
        c.window_border = colors::line2();
        c.sidebar = colors::panel();
        c.sidebar_foreground = colors::fg();
        c.sidebar_border = colors::line();
        c.sidebar_accent = colors::selected();
        c.sidebar_accent_foreground = colors::accent2();
        c.sidebar_primary = colors::accent();
        c.sidebar_primary_foreground = colors::bg();
    });
}

/// 根据配置应用主题偏好；EXFA 暗金为默认且主视觉，浅色/跟随系统保留可选。
pub fn apply_theme_preference(pref: ThemePreference, window: Option<&mut Window>, cx: &mut App) {
    match pref {
        ThemePreference::Dark => apply_exfa_theme(cx),
        ThemePreference::Light => {
            Theme::change(ThemeMode::Light, window, cx);
        }
        ThemePreference::System => {
            Theme::sync_system_appearance(window, cx);
            if Theme::global(cx).is_dark() {
                apply_exfa_theme(cx);
            }
        }
    }
}
