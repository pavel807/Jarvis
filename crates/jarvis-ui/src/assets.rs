//! Bundled SVG assets used by the native GPUI Fast interface.
//!
//! Every icon is a custom, single-ink vector designed on a 24 px grid
//! (with the 64 px reactor emblem as the brand exception). GPUI tints the
//! rendered alpha mask with the requested `text_color`, so icons inherit the
//! active palette token.

use anyhow::anyhow;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! icon_asset {
    ($name:literal) => {
        (
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../assets/icons/", $name, ".svg")) as &'static [u8],
        )
    };
}

const ICONS: &[(&str, &[u8])] = &[
    icon_asset!("jarvis"),
    icon_asset!("speaker"),
    icon_asset!("muted"),
    icon_asset!("next"),
    icon_asset!("previous"),
    icon_asset!("play"),
    icon_asset!("pause"),
    icon_asset!("island"),
    icon_asset!("overview"),
    icon_asset!("chat"),
    icon_asset!("model"),
    icon_asset!("tasks"),
    icon_asset!("activity"),
    icon_asset!("integrations"),
    icon_asset!("settings"),
    icon_asset!("dive"),
    icon_asset!("timer"),
    icon_asset!("calendar"),
    icon_asset!("shield-check"),
    icon_asset!("shield-alert"),
    icon_asset!("microphone"),
    icon_asset!("send"),
    icon_asset!("stop"),
    icon_asset!("keyboard"),
    icon_asset!("history"),
    icon_asset!("back"),
    icon_asset!("more"),
    icon_asset!("moon"),
    icon_asset!("sun"),
    icon_asset!("close"),
    icon_asset!("expand"),
    icon_asset!("check"),
    icon_asset!("circle"),
];

#[derive(Clone, Copy, Debug, Default)]
pub struct JarvisAssets;

impl AssetSource for JarvisAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ICONS.iter().find(|(key, _)| *key == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        match gpui_kit::assets::Assets.load(path) {
            Ok(found) => Ok(found),
            Err(_) => Err(anyhow!("не найден ассет «{path}»")),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = Vec::new();
        for (key, _) in ICONS {
            if key.starts_with(path) {
                out.push((*key).into());
            }
        }
        if let Ok(items) = gpui_kit::assets::Assets.list(path) {
            for item in items {
                if !out.contains(&item) {
                    out.push(item);
                }
            }
        }
        Ok(out)
    }
}
