//! EXBuddy GPUI Kit 主控制台界面层（延续 EXFA 暗金战术驾驶舱风格）。

extern crate gpui_kit as gpui;

pub mod app_view;
pub mod assets;
pub mod components;
pub mod overlay_view;
pub mod pages;
pub mod theme;

pub use app_view::{ExBuddyApp, UiCommand};
pub use assets::ExBuddyAssets;
pub use overlay_view::{OverlayAction, OverlayView};
pub use pages::Page;
