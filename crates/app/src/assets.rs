//! `gpui::AssetSource` embedding every icon the UI needs.
//!
//! Path scheme (what `img(..)` / `svg().path(..)` receive):
//! - `jobs/<code>.png` from `crates/app/assets/jobs` (lowercase job code, e.g. `jobs/war.png`)
//! - `mits/<key>.png` from `crates/app/assets/mits` (e.g. `mits/shadowed_vigil.png`)
//! - `badges/<key>.png` the matching `mits/<key>.png` cropped to its middle and clipped to a
//!   circle (made on first use), for the round modifier badges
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

#[cfg(not(target_os = "windows"))]
#[derive(RustEmbed)]
#[folder = "assets/fonts"]
struct FontFiles;

/// Registers the bundled UI and monospace fonts with the text system. Windows keeps its
/// system fonts, so it skips this.
#[cfg(not(target_os = "windows"))]
pub fn register_fonts(cx: &gpui::App) {
    let fonts: Vec<Cow<'static, [u8]>> = FontFiles::iter()
        .filter(|name| name.ends_with(".ttf"))
        .filter_map(|name| FontFiles::get(&name).map(|f| f.data))
        .collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("could not register the bundled fonts: {err:#}");
    }
}

/// Register with `Application::new().with_assets(Assets)`.
pub struct Assets;

/// Side of a round badge image, in px.
const BADGE_PX: u32 = 128;
/// How far a round badge zooms into the icon art (the art's border is cropped away).
const BADGE_ZOOM: f32 = 1.25;

/// `mits/<file>` cropped to its middle and clipped to an antialiased circle, as PNG bytes.
fn round_badge(file: &str) -> Option<Vec<u8>> {
    let src = image::load_from_memory(&MitFiles::get(file)?.data)
        .ok()?
        .to_rgba8();
    let side = (src.width().min(src.height()) as f32 / BADGE_ZOOM) as u32;
    let (x, y) = ((src.width() - side) / 2, (src.height() - side) / 2);
    let crop = image::imageops::crop_imm(&src, x, y, side, side).to_image();
    let mut out = image::imageops::resize(
        &crop,
        BADGE_PX,
        BADGE_PX,
        image::imageops::FilterType::Triangle,
    );
    let r = BADGE_PX as f32 / 2.0;
    for (px, py, pixel) in out.enumerate_pixels_mut() {
        let dist = ((px as f32 + 0.5 - r).powi(2) + (py as f32 + 0.5 - r).powi(2)).sqrt();
        let cover = (r - dist).clamp(0.0, 1.0);
        pixel.0[3] = (f32::from(pixel.0[3]) * cover).round() as u8;
    }
    let mut png = Vec::new();
    out.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

fn lookup(path: &str) -> Option<Cow<'static, [u8]>> {
    let (dir, file) = path.split_once('/')?;
    match dir {
        "badges" => round_badge(file).map(Cow::Owned),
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

    #[test]
    fn round_badges_have_transparent_corners() {
        let png = bytes("badges/rampart.png").expect("badge");
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        assert_eq!(img.get_pixel(BADGE_PX / 2, BADGE_PX / 2).0[3], 255);
        assert!(!exists("badges/nope.png"));
    }
}
