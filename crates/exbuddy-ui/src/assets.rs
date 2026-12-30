//! EXBuddy 品牌资源加载器：提供 `brand/exbuddy-logo.png`，其余路径委托给 `gpui_kit::assets::Assets`。

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// 嵌入的 EXBuddy 姊妹徽章路径。
pub const BRAND_LOGO_PATH: &str = "brand/exbuddy-logo.png";

const BRAND_LOGO_BYTES: &[u8] = include_bytes!("../../../assets/exbuddy-logo.png");

/// 组合 EXBuddy 品牌资源与 GPUI Kit 默认图标库。
pub struct ExBuddyAssets;

impl AssetSource for ExBuddyAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == BRAND_LOGO_PATH {
            return Ok(Some(Cow::Borrowed(BRAND_LOGO_BYTES)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::Assets.list(path)?;
        if BRAND_LOGO_PATH.starts_with(path) {
            items.push(SharedString::from(BRAND_LOGO_PATH));
        }
        Ok(items)
    }
}
