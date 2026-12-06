//! `gpui::AssetSource` embedding every icon the UI needs.
//!
//! Path scheme (what `img(..)` / `svg().path(..)` receive):
//! - `jobs/<code>.png` from `crates/app/assets/jobs` (lowercase job code, e.g. `jobs/war.png`)
//! - `mits/<key>.png` from `crates/app/assets/mits` (e.g. `mits/shadowed_vigil.png`)
//! - `app/<name>.svg` from `crates/app/assets/icons` (the app's own SVG line icons)
//! - anything else (`icons/<lucide-name>.svg`) falls through to the kit's Lucide set
//!   (`gpui_kit_assets::Assets`), which gpui-component widgets use for their glyphs
//!
//! The PNGs live in this crate (`assets/`) and are baked into the binary.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use gpui_kit_assets::Assets as KitAssets;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "assets/jobs"]
struct JobFiles;

#[derive(RustEmbed)]
#[folder = "assets/mits"]
struct MitFiles;

#[derive(RustEmbed)]
#[folder = "assets/icons"]
struct IconFiles;

/// Register with `Application::new().with_assets(Assets)`.
pub struct Assets;

fn lookup(path: &str) -> Option<Cow<'static, [u8]>> {
    let (dir, file) = path.split_once('/')?;
    match dir {
        "jobs" => JobFiles::get(file).map(|f| f.data),
        "mits" => MitFiles::get(file).map(|f| f.data),
        "app" => IconFiles::get(file).map(|f| f.data),
        _ => None,
    }
}

/// True when an embedded asset exists at `path` (used for icon fallbacks).
pub fn exists(path: &str) -> bool {
    lookup(path).is_some()
}

/// The embedded bytes at `path`, when there are any.
pub fn bytes(path: &str) -> Option<Cow<'static, [u8]>> {
    lookup(path)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match lookup(path) {
            Some(data) => Ok(Some(data)),
            None => KitAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_end_matches('/');
        if !matches!(prefix, "jobs" | "mits" | "app") {
            return KitAssets.list(path);
        }
        let names: Vec<String> = match prefix {
            "jobs" => JobFiles::iter().map(|n| n.into_owned()).collect(),
            "mits" => MitFiles::iter().map(|n| n.into_owned()).collect(),
            "app" => IconFiles::iter().map(|n| n.into_owned()).collect(),
            _ => Vec::new(),
        };
        Ok(names
            .into_iter()
            .map(|n| SharedString::from(format!("{prefix}/{n}")))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_known_assets() {
        assert!(exists("jobs/war.png"));
        assert!(exists("mits/rampart.png"));
        assert!(exists("app/gear.svg"));
        assert!(!exists("jobs/nope.png"));
        assert!(!exists("nodir"));
    }
}
