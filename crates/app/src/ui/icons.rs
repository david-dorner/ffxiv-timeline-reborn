//! Icon helpers: SVG line icons, job icons and mitigation icons.

use gpui::{
    div, img, pattern_slash, prelude::*, px, svg, Hsla, IntoElement, ObjectFit, Pixels, Styled,
    StyledImage, Svg,
};

use ffxiv_timeline_core::{data::mit_library::mit_library, domain::types::DamageType};
use gpui::{ElementId, SharedString};
use gpui_component::tooltip::Tooltip;

use super::theme;
use crate::assets;

/// Every embedded SVG. File: `crates/app/assets/icons/<snake_case>.svg`, served as `app/<snake_case>.svg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconName {
    Open,
    Save,
    Export,
    Trash,
    /// Down-pointing chevron (stroke).
    Chevron,
    FileText,
    Table,
    Image,
    Eye,
    EyeOff,
    /// The 13px checkbox tick (stroke 1.9).
    Checkmark,
    /// Settings cog (filled).
    Gear,
    /// Warning triangle (filled).
    Caution,
    /// GitHub mark (filled).
    Octocat,
    /// Bold right arrow (filled), the wizard "Add" arrow.
    ArrowRight,
    /// House outline (stroke), the Home button.
    Home,
    /// Hourglass (filled), an effect that waits for its trigger.
    Hourglass,
}

impl IconName {
    /// Asset path, e.g. `app/gear.svg`.
    pub fn path(self) -> &'static str {
        match self {
            IconName::Open => "app/open.svg",
            IconName::Save => "app/save.svg",
            IconName::Export => "app/export.svg",
            IconName::Trash => "app/trash.svg",
            IconName::Chevron => "app/chevron.svg",
            IconName::FileText => "app/file_text.svg",
            IconName::Table => "app/table.svg",
            IconName::Image => "app/image.svg",
            IconName::Eye => "app/eye.svg",
            IconName::EyeOff => "app/eye_off.svg",
            IconName::Checkmark => "app/checkmark.svg",
            IconName::Gear => "app/gear.svg",
            IconName::Caution => "app/caution.svg",
            IconName::Octocat => "app/octocat.svg",
            IconName::ArrowRight => "app/arrow_right.svg",
            IconName::Home => "app/home.svg",
            IconName::Hourglass => "app/hourglass.svg",
        }
    }
}

/// A square SVG icon tinted with `color`. The result is a `Svg` element, so any
/// `Styled` method (margins, `flex_none`, ...) still applies.
pub fn icon(name: IconName, size: Pixels, color: impl Into<Hsla>) -> Svg {
    icon_inherit(name, size).text_color(color)
}

/// Like [`icon`] but without a colour: the caller MUST add `.text_color(..)` (gpui SVGs
/// paint with their own text colour only; they do NOT inherit it from a parent, so an
/// `icon_inherit` that is never coloured is invisible).
pub fn icon_inherit(name: IconName, size: Pixels) -> Svg {
    svg().path(name.path()).size(size).flex_none()
}

/// How far below the geometric centre a job icon's solid part should be drawn, as a
/// fraction of the icon size. The art is not centred in its canvas (the solid glyph sits
/// 1-2px high in a 28px image, the soft glow below it does not count), so a plain centred
/// image looks too high inside a chip. Measured once per job from the image's opaque
/// pixels (alpha >= 128): the vertical middle of their bounding box.
fn job_content_shift(path: &str) -> f32 {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<String, f32>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    CACHE.with(|cache| {
        *cache
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| measure_content_shift(path))
    })
}

fn measure_content_shift(path: &str) -> f32 {
    let Some(bytes) = assets::bytes(path) else {
        return 0.0;
    };
    let Ok(decoded) = image::load_from_memory(&bytes) else {
        return 0.0;
    };
    let rgba = decoded.to_rgba8();
    let height = rgba.height() as f32;
    let (mut top, mut bottom) = (u32::MAX, 0);
    for (_, y, pixel) in rgba.enumerate_pixels() {
        if pixel[3] >= 128 {
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
    }
    if top == u32::MAX || height <= 0.0 {
        return 0.0;
    }
    (height / 2.0 - (top + bottom) as f32 / 2.0) / height
}

/// Job icon (24px in most places). `job_code` is the lowercase or uppercase
/// job code (`"war"`, `"WHM"`). Fallbacks:
/// - `"unset"`: striped placeholder with a dashed border,
/// - unknown code: grey square showing the code as text.
pub fn job_icon(job_code: &str, size: Pixels) -> impl IntoElement {
    if job_code == "unset" {
        return div()
            .size(size)
            .flex_none()
            .rounded(px(4.))
            .border_1()
            .border_dashed()
            .border_color(theme::rgb_hex(theme::BORDER_STRONG))
            .bg(pattern_slash(theme::rgb_hex(theme::UNSET_STRIPE), 4., 4.))
            .into_any_element();
    }
    let path = format!("jobs/{}.png", job_code.to_ascii_lowercase());
    if assets::exists(&path) {
        let shift = job_content_shift(&path);
        img(path)
            .size(size)
            .flex_none()
            .relative()
            .top(size * shift)
            .rounded(px(4.))
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        div()
            .size(size)
            .flex_none()
            .rounded(px(4.))
            .bg(theme::rgb_hex(theme::BG_DISABLED))
            .text_color(theme::rgb_hex(theme::TEXT_MUTED))
            .text_size(theme::fs_tiny())
            .flex()
            .items_center()
            .justify_center()
            .child(job_code.to_string())
            .into_any_element()
    }
}

/// The tooltip word of a damage type: the in-game wording ("Unique" for unaspected).
pub fn damage_type_title(ty: DamageType) -> &'static str {
    match ty {
        DamageType::Physical => "Physical",
        DamageType::Magical => "Magical",
        DamageType::Unaspected => "Unique",
    }
}

/// The damage type icon (the in-game damage type icon) with
/// its word as the tooltip. `id` must be unique among siblings.
pub fn damage_type_icon(
    id: impl Into<ElementId>,
    ty: DamageType,
    size: Pixels,
) -> gpui::Stateful<gpui::Div> {
    let file = match ty {
        DamageType::Physical => "app/damage_physical.png",
        DamageType::Magical => "app/damage_magical.png",
        DamageType::Unaspected => "app/damage_unique.png",
    };
    let title = SharedString::from(damage_type_title(ty));
    div()
        .id(id)
        .flex_none()
        .child(
            img(file)
                .size(size)
                .flex_none()
                .object_fit(ObjectFit::Contain),
        )
        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
}

/// Normalises a mitigation name or id to its icon key: lowercase, whitespace
/// runs to `_`, and any `job.` prefix of a library id (`"war.rampart"`) removed. A display
/// name that belongs to a library entry resolves through that entry's id, so names whose
/// icon file is named differently ("Tank LB1", "Nature's Minne") still find it.
fn mit_key(mit: &str) -> String {
    let name = mit_library()
        .iter()
        .find(|m| m.name == mit)
        .map_or(mit, |m| m.id.as_str());
    let name = name.rsplit('.').next().unwrap_or(name);
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
        .to_lowercase()
}

/// Mitigation icon (20px by default). `mit_id` may be the display
/// name (`"Shadowed Vigil"`) or the library id (`"pld.shadowed_vigil"`);
/// both resolve to `mits/shadowed_vigil.png`. A missing icon renders as a grey
/// dashed placeholder box.
pub fn mit_icon(mit_id: &str, size: Pixels) -> impl IntoElement {
    let path = format!("mits/{}.png", mit_key(mit_id));
    if assets::exists(&path) {
        img(path)
            .size(size)
            .flex_none()
            .rounded(px(3.))
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        div()
            .size(size)
            .flex_none()
            .rounded(px(3.))
            .bg(theme::rgb_hex(theme::BG_DISABLED))
            .border_1()
            .border_dashed()
            .border_color(theme::rgb_hex(theme::BORDER_STRONG))
            .into_any_element()
    }
}

/// A mitigation icon cropped to its middle and clipped to a circle (see `assets`), or the
/// plain icon when there is none. For the round modifier badges.
pub fn round_mit_icon(mit_id: &str, size: Pixels) -> impl IntoElement {
    let key = mit_key(mit_id);
    if assets::exists(&format!("mits/{key}.png")) {
        img(format!("badges/{key}.png"))
            .size(size)
            .flex_none()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        mit_icon(mit_id, size).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mit_keys() {
        assert_eq!(mit_key("Shadowed Vigil"), "shadowed_vigil");
        assert_eq!(mit_key("pld.shadowed_vigil"), "shadowed_vigil");
        assert_eq!(mit_key("rampart"), "rampart");
        assert_eq!(mit_key("Tank LB1"), "limit_break_1");
        assert_eq!(mit_key("Nature's Minne"), "natures_minne");
    }

    #[test]
    fn job_icons_shift_down_by_a_small_fraction() {
        for job in ["war", "pld", "whm", "sch", "blm", "unknown"] {
            let shift = job_content_shift(&format!("jobs/{job}.png"));
            assert!((0.0..0.12).contains(&shift), "{job}: {shift}");
        }
    }

    #[test]
    fn damage_type_icons_are_embedded() {
        for f in ["physical", "magical", "unique"] {
            assert!(assets::exists(&format!("app/damage_{f}.png")), "{f}");
        }
        assert_eq!(damage_type_title(DamageType::Unaspected), "Unique");
    }

    #[test]
    fn every_icon_name_is_embedded() {
        use IconName::*;
        for n in [
            Open, Save, Export, Trash, Chevron, FileText, Table, Image, Eye, EyeOff, Checkmark,
            Gear, Caution, Octocat, ArrowRight, Home, Hourglass,
        ] {
            assert!(assets::exists(n.path()), "{:?}", n);
        }
    }
}
