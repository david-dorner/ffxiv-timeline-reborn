//! Colour tokens and size constants.
//!
//! Every recurring colour has exactly one name here: a [`Token`] that carries its value
//! in the dark and in the light set. Widgets and screens must use these names instead of
//! literal hex values; [`rgb_hex`] / [`rgba_hex`] resolve a token for the appearance in
//! use (see [`set_light`]). The timeline canvas keeps its own token groups in
//! `ui::canvas::palette`, built from the same type.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use gpui::{hsla, px, App, Hsla, Pixels, Rgba};
use gpui_base::motion::{Easing, ReducedMotion, Transition};
use gpui_component::{scroll::ScrollbarMode, Theme, ThemeMode};

// ─── Colour helpers ──────────────────────────────────────────────────────────

static LIGHT: AtomicBool = AtomicBool::new(false);

/// Whether the light colour set is in use.
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// Switches every token to the light or the dark set, re-themes the kit and repaints
/// every window.
pub fn set_light(light: bool, cx: &mut App) {
    if LIGHT.swap(light, Ordering::Relaxed) == light {
        return;
    }
    install(cx);
    cx.refresh_windows();
}

/// `dark` or `light` by the appearance in use: for values that are not colours
/// (opacities, shadow sizes) or colours used once.
pub fn pick<T>(dark: T, light: T) -> T {
    if is_light() {
        light
    } else {
        dark
    }
}

/// A themed colour: its value in the dark set and in the light set (`0xRRGGBBAA`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    dark: u32,
    light: u32,
}

/// An opaque token from two `0xRRGGBB` values: dark set, light set.
pub const fn tok(dark: u32, light: u32) -> Token {
    Token {
        dark: (dark << 8) | 0xff,
        light: (light << 8) | 0xff,
    }
}

/// A token from two `0xRRGGBBAA` values: dark set, light set.
pub const fn tok_a(dark: u32, light: u32) -> Token {
    Token { dark, light }
}

/// Fully transparent in both sets.
pub const CLEAR: Token = tok_a(0, 0);

impl Token {
    /// The value in the dark set, `0xRRGGBBAA`.
    #[cfg(test)]
    pub const fn dark(self) -> u32 {
        self.dark
    }

    /// The value in the light set, `0xRRGGBBAA`.
    #[cfg(test)]
    pub const fn light(self) -> u32 {
        self.light
    }

    /// The colour for the appearance in use.
    pub fn get(self) -> Hsla {
        gpui::rgba(if is_light() { self.light } else { self.dark }).into()
    }
}

/// What [`rgb_hex`] accepts: a [`Token`], or a literal `0xRRGGBB` for a colour that is
/// the same in both sets.
pub trait RgbColor {
    fn to_hsla(self) -> Hsla;
}

impl RgbColor for u32 {
    fn to_hsla(self) -> Hsla {
        gpui::rgb(self).into()
    }
}

impl RgbColor for Token {
    fn to_hsla(self) -> Hsla {
        self.get()
    }
}

/// What [`rgba_hex`] accepts: a [`Token`], or a literal `0xRRGGBBAA`.
pub trait RgbaColor {
    fn to_hsla(self) -> Hsla;
}

impl RgbaColor for u32 {
    fn to_hsla(self) -> Hsla {
        gpui::rgba(self).into()
    }
}

impl RgbaColor for Token {
    fn to_hsla(self) -> Hsla {
        self.get()
    }
}

/// A token, or `0xRRGGBB`, to a colour; `#4a8` is `rgb_hex(0x44aa88)`.
pub fn rgb_hex(color: impl RgbColor) -> Hsla {
    color.to_hsla()
}

/// A token, or `0xRRGGBBAA`, to a colour.
pub fn rgba_hex(color: impl RgbaColor) -> Hsla {
    color.to_hsla()
}

/// White (`0xffffff`) or black (`0x000000`) at the given alpha (the
/// `rgba(255,255,255,a)` / `rgba(0,0,0,a)` overlays).
pub fn white_a(alpha: f32) -> Hsla {
    hsla(0., 0., 1., alpha)
}

/// See [`white_a`].
pub fn black_a(alpha: f32) -> Hsla {
    hsla(0., 0., 0., alpha)
}

/// Parses a hex colour string: `#rgb`, `#rrggbb` or `#rrggbbaa` (leading `#`
/// optional, case-insensitive, surrounding whitespace ignored).
pub fn parse_hex_color(input: &str) -> Option<Hsla> {
    let s = input.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    let digit = |c: &str| u32::from_str_radix(c, 16).ok();
    let (r, g, b, a) = match s.len() {
        3 => {
            let d = |i: usize| digit(&s[i..=i]).map(|v| v * 17);
            (d(0)?, d(1)?, d(2)?, 255)
        }
        6 | 8 => {
            let d = |i: usize| digit(&s[i..i + 2]);
            let a = if s.len() == 8 { d(6)? } else { 255 };
            (d(0)?, d(2)?, d(4)?, a)
        }
        _ => return None,
    };
    let rgba = Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    };
    Some(rgba.into())
}

/// The darkest plain surface coloured text is drawn on in the light set.
const LIGHT_TEXT_SURFACE: u32 = 0xe1e4e9;

/// A user-chosen text colour made readable for the appearance in use: on the light set
/// it is darkened (hue kept) until it has a 4.5:1 contrast on every light surface. The
/// dark set shows the colour as chosen.
pub fn readable_text(color: Hsla) -> Hsla {
    use ffxiv_timeline_core::logic::contrast::{readable_on, rgb_from_hex};
    if !is_light() {
        return color;
    }
    let fg: Rgba = color.into();
    let (r, g, b) = readable_on((fg.r, fg.g, fg.b), rgb_from_hex(LIGHT_TEXT_SURFACE), 4.5);
    Rgba { r, g, b, a: fg.a }.into()
}

/// Formats a colour as lowercase `#rrggbb` (alpha is dropped).
pub fn to_hex_color(color: Hsla) -> String {
    let rgba: Rgba = color.into();
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}

// ─── Typography ──────────────────────────────────────────────────────────────

/// The UI font family (the system UI font; Segoe UI on Windows). Set it once on the root view with
/// `.font_family(theme::FONT_FAMILY)`; every widget inherits it.
#[cfg(target_os = "windows")]
pub const FONT_FAMILY: &str = "Segoe UI";
#[cfg(target_os = "macos")]
pub const FONT_FAMILY: &str = ".SystemUIFont";
/// Elsewhere (Linux) the bundled Selawik, which has Segoe UI's metrics (`assets/fonts`,
/// registered by `assets::register_fonts`).
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const FONT_FAMILY: &str = "Selawik";

/// Monospace family (Consolas on Windows, the bundled Inconsolata elsewhere), used for key
/// caps in help.
#[cfg(target_os = "windows")]
pub const FONT_MONO: &str = "Consolas";
#[cfg(not(target_os = "windows"))]
pub const FONT_MONO: &str = "Inconsolata";

/// Family of the dense numeric fields (HP, stats, job-picker name): Arial on Windows,
/// the UI family elsewhere.
#[cfg(target_os = "windows")]
pub const FONT_FIELD: &str = "Arial";
#[cfg(not(target_os = "windows"))]
pub const FONT_FIELD: &str = FONT_FAMILY;

/// The normal line height of Segoe UI at 16px (21px) as a multiple of the font size.
/// GPUI's default line height is 1.618, so the root sets this (see `ui::app_root`).
pub const LINE_NORMAL: f32 = 21.0 / 16.0;

/// The normal line height of Segoe UI at `font_px`: ascent (2210/2048 em)
/// and descent (514/2048 em) are each rounded to whole pixels and added, e.g. 21px at
/// 16px, 17px at 12.8px, 20px at 14.4px.
pub fn line_normal(font_px: f32) -> Pixels {
    px((font_px * 2210.0 / 2048.0).round() + (font_px * 514.0 / 2048.0).round())
}

/// A line height: `multiple == 0.0` is the normal line height (see [`line_normal`]),
/// anything else is the unitless multiple. `font_rem` is the element's font size in rem.
pub fn line_height(multiple: f32, font_rem: f32) -> gpui::DefiniteLength {
    if multiple == 0.0 {
        line_normal(font_rem * REM).into()
    } else {
        gpui::relative(multiple)
    }
}

/// The root font size in px: 1rem.
pub const REM: f32 = 16.0;

/// `rem(0.8)` is `0.8rem` in logical pixels.
pub fn rem(value: f32) -> Pixels {
    px(REM * value)
}

/// 0.65rem: tiny captions, HP prefix.
pub fn fs_tiny() -> Pixels {
    rem(0.65)
}
/// 0.72rem: small controls (toggle, hints, timecodes in dense rows).
pub fn fs_xs() -> Pixels {
    rem(0.72)
}
/// 0.8rem: inspector text, menu items, toolbar buttons (toolbar uses 0.78rem).
pub fn fs_sm() -> Pixels {
    rem(0.8)
}
/// 1rem: the base size (wizard fields, primary buttons).
pub fn fs_base() -> Pixels {
    rem(1.0)
}

// ─── Backgrounds ─────────────────────────────────────────────────────────────

/// `#1a1a1a`: app background, menu bar, form field background.
pub const BG_APP: Token = tok(0x1a1a1a, 0xf2f3f5);
/// `#222`: modal panel, menus, popover panels.
pub const BG_PANEL: Token = tok(0x222222, 0xffffff);
/// `#1c1c1c`: popover body, list rows.
pub const BG_POPOVER: Token = tok(0x1c1c1c, 0xfbfbfc);
/// `#181818`: roster panel strip.
pub const BG_STRIP: Token = tok(0x181818, 0xe9ebee);
/// `#1e1e1e`: secondary surface button.
pub const BG_SURFACE: Token = tok(0x1e1e1e, 0xffffff);
/// `#141414`: dense inline field (timecode).
pub const BG_FIELD_DENSE: Token = tok(0x141414, 0xffffff);
/// `#2a2a2a`: button / toggle background; also an empty (unset) slot.
pub const BG_BUTTON: Token = tok(0x2a2a2a, 0xe6e8ec);
/// `#353535`: button / toggle hover.
pub const BG_BUTTON_HOVER: Token = tok(0x353535, 0xd9dce2);
/// `#232323`: button pressed.
pub const BG_BUTTON_ACTIVE: Token = tok(0x232323, 0xcfd3da);
/// `#242424`: tile hover.
pub const BG_TILE_HOVER: Token = tok(0x242424, 0xe9ebef);
/// Disabled button background where the kind dims its fill.
pub const BG_BUTTON_DISABLED: Token = tok(0x1f1f1f, 0xeceef1);
/// Form field background (text inputs, selects, the chevron button of a boss type).
pub const BG_FIELD: Token = tok(0x1a1a1a, 0xffffff);
/// Floating pickers that are drawn over the canvas and panels.
pub const BG_OVERLAY: Token = tok(0x1a1a1a, 0xffffff);
/// `#2f3f4a`: highlighted menu / list item.
pub const BG_MENU_HOVER: Token = tok(0x2f3f4a, 0xdbe8f6);
/// `#1f2a35`: selected row tint.
pub const BG_SELECTED: Token = tok(0x1f2a35, 0xe1edfa);
/// `#333`: disabled primary button background, missing-icon placeholder.
pub const BG_DISABLED: Token = tok(0x333333, 0xe3e5e9);

// ─── Borders ─────────────────────────────────────────────────────────────────

/// `#333`: panel / divider border.
pub const BORDER: Token = tok(0x333333, 0xd8dbe0);
/// `#3a3a3a`: menu panel border, dense field border, toolbar divider.
pub const BORDER_SUBTLE: Token = tok(0x3a3a3a, 0xd0d4da);
/// `#3d3d3d`: secondary button border.
pub const BORDER_SURFACE: Token = tok(0x3d3d3d, 0xc8ccd4);
/// `#444`: form field border.
pub const BORDER_FIELD: Token = tok(0x444444, 0xb4bac4);
/// `#454545`: toolbar button border.
pub const BORDER_BUTTON: Token = tok(0x454545, 0xc2c7cf);
/// `#5a5a5a`: toolbar button hover border.
pub const BORDER_BUTTON_HOVER: Token = tok(0x5a5a5a, 0x959caa);
/// Border of the boss type chevron button: rest and hover.
pub const BORDER_CHEVRON: Token = tok(0x4a4a4a, 0xbcc1ca);
/// See [`BORDER_CHEVRON`].
pub const BORDER_CHEVRON_HOVER: Token = tok(0x7a7a7a, 0x8a919c);
/// Border of a read-only field.
pub const FIELD_READONLY_BORDER: Token = tok(0x2c2c2c, 0xdfe2e7);
/// Border of a quiet control while it is hovered or has keyboard focus.
pub const BORDER_EMPHASIS: Token = tok(0x666666, 0x7a828d);
/// The small input drawn on a role-coloured tile: fill and border.
pub const DENSE_FIELD_BG: Token = tok_a(0x00000059, 0xffffff99);
/// See [`DENSE_FIELD_BG`].
pub const DENSE_FIELD_BORDER: Token = tok_a(0xffffff26, 0x00000038);
/// A text input inside a popover: fill and border.
pub const INSET_FIELD_BG: Token = tok_a(0x00000059, 0xffffffff);
/// See [`INSET_FIELD_BG`].
pub const INSET_FIELD_BORDER: Token = tok_a(0xffffff26, 0xb4bac4ff);
/// The floating badge and reorder pill of a roster tile: fill and border.
pub const ROLE_BADGE_BG: Token = tok_a(0x000000d9, 0xfffffff5);
/// See [`ROLE_BADGE_BG`].
pub const ROLE_BADGE_BORDER: Token = tok_a(0xffffff59, 0x00000047);
/// `#555`: placeholder dashed border, tile hover border.
pub const BORDER_STRONG: Token = tok(0x555555, 0x9aa1ad);

// ─── Text ────────────────────────────────────────────────────────────────────

/// `#e0e0e0`: default text.
pub const TEXT: Token = tok(0xe0e0e0, 0x1f2328);
/// `#d7d7d7`: toolbar button text.
pub const TEXT_BUTTON: Token = tok(0xd7d7d7, 0x2b3038);
/// `#cfcfcf`: secondary button text.
pub const TEXT_SECONDARY: Token = tok(0xcfcfcf, 0x30363d);
/// `#ccc`: labels, list text.
pub const TEXT_LABEL: Token = tok(0xcccccc, 0x353b43);
/// `#aaa`: field captions.
pub const TEXT_CAPTION: Token = tok(0xaaaaaa, 0x4d5560);
/// `#888`: hints and muted text.
pub const TEXT_MUTED: Token = tok(0x888888, 0x5d6672);
/// `#666`: faint text (empty slot, delete glyph).
pub const TEXT_FAINT: Token = tok(0x666666, 0x7a828d);
/// `#555`: disabled menu items.
pub const TEXT_DISABLED: Token = tok(0x555555, 0xa3a9b2);
/// `#6a6a6a`: disabled export rows.
pub const TEXT_DISABLED_ROW: Token = tok(0x6a6a6a, 0x9da3ad);
/// `#fff`: emphasised text / hover on close glyphs.
pub const TEXT_STRONG: Token = tok(0xffffff, 0x0c0e11);
/// `#eaf4ff`: toolbar button text on hover.
pub const TEXT_HOVER: Token = tok(0xeaf4ff, 0x0b2d4f);
/// `#cfe6ff`: text on a highlighted menu item.
pub const TEXT_MENU_HOVER: Token = tok(0xcfe6ff, 0x0c3a6b);
/// `#9cf`: link text.
pub const TEXT_LINK: Token = tok(0x99ccff, 0x0a5db0);
/// Text of a disabled filled button.
pub const TEXT_ON_DISABLED: Token = tok(0x777777, 0x8a919c);
/// Disabled link button text.
pub const TEXT_LINK_DISABLED: Token = tok(0x666677, 0x9aa0ad);
/// A disabled glyph button.
pub const GLYPH_DISABLED: Token = tok(0x444444, 0xc3c8d0);
/// Text on a role-coloured fill (roster tile, lane label).
pub const TEXT_ON_ROLE: Token = tok(0xf0f0f0, 0x14181d);
/// Brighter text on a role-coloured fill (target picker slots).
pub const TEXT_ON_ROLE_BRIGHT: Token = tok(0xf5f5f5, 0x14181d);
/// Text on the large accent button: rest and hover.
pub const TEXT_ON_ACCENT_STRONG: Token = tok(0x08110c, 0xffffff);
/// See [`TEXT_ON_ACCENT_STRONG`].
pub const TEXT_ON_ACCENT_HOVER: Token = tok(0x09120d, 0xffffff);
/// `#111`: text on the green primary button.
pub const TEXT_ON_ACCENT: Token = tok(0x111111, 0xffffff);
/// `#8aa`: the wizard's add-button label.
pub const TEXT_WIZARD_ADD: Token = tok(0x88aaaa, 0x4f7272);
/// The rule above the wizard's actions.
pub const BORDER_WIZARD_RULE: Token = tok(0x303030, 0xdcdfe4);

// ─── Accent, selection, status ───────────────────────────────────────────────

/// `#4a8`: the green accent (primary buttons, hover borders).
pub const ACCENT: Token = tok(0x44aa88, 0x18775a);
/// `#9fe0c4`: light accent text.
pub const ACCENT_TEXT: Token = tok(0x9fe0c4, 0x0f6a4b);
/// Accent text under the pointer.
pub const ACCENT_TEXT_HOVER: Token = tok(0xbff0d9, 0x0a5139);
/// `#232a27`: accent hover background.
pub const ACCENT_HOVER_BG: Token = tok(0x232a27, 0xe2f3eb);
/// `#2d4d3f`: accent-tinted button background.
pub const ACCENT_BG: Token = tok(0x2d4d3f, 0xd2ecdf);
/// The accent under the pointer on the large accent button.
pub const ACCENT_BRIGHT: Token = tok(0x49b893, 0x176f50);
/// The soft halo around the large accent button.
pub const ACCENT_RING: Token = tok_a(0x44aa8824, 0x18775a2e);
/// The add tile: text, fill under the pointer, glow.
pub const ADD_TILE_TEXT: Token = tok(0xccffee, 0x0f6a4b);
/// See [`ADD_TILE_TEXT`].
pub const ACCENT_BG_HOVER: Token = tok(0x366253, 0xbfe3d2);
/// See [`ADD_TILE_TEXT`].
pub const ACCENT_GLOW: Token = tok(0x4aaa88, 0x18775a);
/// `#5a8`: keyboard focus outline on toolbar / menu controls.
pub const ACCENT_FOCUS: Token = tok(0x55aa88, 0x18775a);
/// `#6cf`: the selection blue (focused inputs, selected rows and chips).
pub const SELECTION: Token = tok(0x66ccff, 0x1565c0);
/// Accent of a tank buster (tag, stripe): a violet-blue apart from the selection blue.
pub const TANK_BUSTER: Token = tok(0x9aa5ff, 0x4a45c8);
/// `#6db3f2`: secondary selection blue (selected simple-grid rows).
pub const SELECTION_ALT: Token = tok(0x6db3f2, 0x1e6fc4);
/// `#3a5a7a`: dashed blue guide border.
pub const SELECTION_BORDER: Token = tok(0x3a5a7a, 0x8fb4dc);
/// Stronger blue border of the outlined text toggles.
pub const SELECTION_BORDER_STRONG: Token = tok(0x4a6a8a, 0x7fa6d2);
/// The small toggle drawn on a role-coloured tile: fill, hover fill, border.
pub const SLOT_TOGGLE_BG: Token = tok_a(0x00000059, 0xffffff80);
/// See [`SLOT_TOGGLE_BG`].
pub const SLOT_TOGGLE_BG_HOVER: Token = tok_a(0x0000008c, 0xffffffd9);
/// See [`SLOT_TOGGLE_BG`].
pub const SLOT_TOGGLE_BORDER: Token = tok_a(0xffffff26, 0x00000038);
/// `#d33`: invalid border on HP fields.
pub const DANGER: Token = tok(0xdd3333, 0xc62828);
/// `#c66`: invalid border in modals.
pub const DANGER_BORDER: Token = tok(0xcc6666, 0xcf5555);
/// `#e44`: invalid border on dense timecode fields.
pub const DANGER_DENSE: Token = tok(0xee4444, 0xd32f2f);
/// `#f88`: invalid / error text.
pub const DANGER_TEXT: Token = tok(0xff8888, 0xb3261e);
/// `#ffb4b4`: invalid text on HP fields.
pub const DANGER_TEXT_SOFT: Token = tok(0xffb4b4, 0xffd9d9);
/// Invalid border and text of the borderless grid time field.
pub const DANGER_QUIET_BORDER: Token = tok(0xc0504d, 0xc94a4a);
/// See [`DANGER_QUIET_BORDER`].
pub const DANGER_QUIET_TEXT: Token = tok(0xee8888, 0xb3261e);
/// Invalid text of the boss lane's Start / End fields.
pub const DANGER_TEXT_BOSS: Token = tok(0xff8a8a, 0xb3261e);
/// `#f0a9a9`: destructive button hover text.
pub const DANGER_HOVER_TEXT: Token = tok(0xf0a9a9, 0xa32626);
/// `#3a1f1f`: danger tinted background.
pub const DANGER_BG: Token = tok(0x3a1f1f, 0xfbe5e5);
/// Wizard error border.
pub const DANGER_ERROR_BORDER: Token = tok(0x6a2f2f, 0xe2a9a9);
/// Wizard error text.
pub const DANGER_ERROR_TEXT: Token = tok(0xf3b9b9, 0x8f1d1d);
/// Filled destructive button (the clear-timeline confirm): fill, hover fill, text.
pub const DANGER_FILL: Token = tok(0x5a2424, 0xc62828);
/// See [`DANGER_FILL`].
pub const DANGER_FILL_HOVER: Token = tok(0x6a2828, 0xb02222);
/// See [`DANGER_FILL`].
pub const DANGER_FILL_TEXT: Token = tok(0xffcccc, 0xffffff);
/// See [`DANGER_FILL`].
pub const DANGER_FILL_BORDER: Token = tok(0x884444, 0xa81f1f);
/// Thumb of the kit's own scrollbars: rest and hover.
pub const KIT_SCROLLBAR_THUMB: Token = tok(0x555555, 0xb3b8c1);
/// See [`KIT_SCROLLBAR_THUMB`].
pub const KIT_SCROLLBAR_THUMB_HOVER: Token = tok(0x777777, 0x969ca7);
/// Tint of the quiet destructive toolbar button under the pointer (used at 12-50%).
pub const DANGER_TINT: Token = tok(0xc84646, 0xc62828);
/// `#fa3`: warning / caution (conflict glyph, needs-target).
pub const WARNING: Token = tok(0xffaa33, 0xb45f00);
/// `#ecc163` / `#dca743`: the gold Export button gradient (top, bottom).
pub const GOLD_TOP: Token = tok(0xecc163, 0xecc163);
/// See [`GOLD_TOP`].
pub const GOLD_BOTTOM: Token = tok(0xdca743, 0xdca743);
/// The gold Export button under the pointer and while pressed (top, bottom).
pub const GOLD_HOVER_TOP: Token = tok(0xf5cd72, 0xf5cd72);
/// See [`GOLD_HOVER_TOP`].
pub const GOLD_HOVER_BOTTOM: Token = tok(0xe7b34d, 0xe7b34d);
/// See [`GOLD_HOVER_TOP`].
pub const GOLD_ACTIVE_TOP: Token = tok(0xe0b54e, 0xe0b54e);
/// See [`GOLD_HOVER_TOP`].
pub const GOLD_ACTIVE_BOTTOM: Token = tok(0xcc9c39, 0xcc9c39);
/// Border of the gold button: rest and hover; the hover ring uses the rest colour.
pub const GOLD_BORDER: Token = tok(0xf4d488, 0xc0902b);
/// See [`GOLD_BORDER`].
pub const GOLD_BORDER_HOVER: Token = tok(0xffdc88, 0xa97a1c);
/// Glow under the hovered gold button.
pub const GOLD_GLOW: Token = tok(0xe0a93b, 0xe0a93b);
/// Text on the gold button.
pub const GOLD_TEXT: Token = tok(0x211603, 0x211603);
/// `#d4a544`: export menu glyph colour.
pub const GOLD_GLYPH: Token = tok(0xd4a544, 0x9a6b00);

// ─── Role colours ────────────────────────────────────────────────────────────

/// Tank lane / roster tint.
pub const ROLE_TANK: Token = tok(0x2d3a80, 0xcfd9fb);
/// Healer lane / roster tint.
pub const ROLE_HEALER: Token = tok(0x346624, 0xcde8c2);
/// DPS lane / roster tint.
pub const ROLE_DPS: Token = tok(0x732828, 0xf6cfcf);
/// The role colours as ink: mitigation bars and strong role borders.
pub const ROLE_INK_TANK: Token = tok(0x2d3a80, 0x3d57c9);
/// See [`ROLE_INK_TANK`].
pub const ROLE_INK_HEALER: Token = tok(0x346624, 0x2f7d32);
/// See [`ROLE_INK_TANK`].
pub const ROLE_INK_DPS: Token = tok(0x732828, 0xc0392b);
/// See [`ROLE_INK_TANK`].
pub const ROLE_INK_UNSET: Token = tok(0x2a2a2a, 0x8a919c);
/// Unset slot.
pub const ROLE_UNSET: Token = tok(0x2a2a2a, 0xe3e5e9);

// ─── Overlay, selection and sizes ────────────────────────────────────────────

/// Modal backdrop.
pub const BACKDROP: Token = tok_a(0x00000099, 0x1a1f2952);

/// See [`BACKDROP`].
pub fn backdrop() -> Hsla {
    rgba_hex(BACKDROP)
}

/// Text selection highlight inside text fields (the selection colour at 30%).
pub fn text_selection() -> Hsla {
    rgb_hex(SELECTION).opacity(pick(0.30, 0.22))
}

/// A subtle line or wash over a surface: white at `alpha` on the dark set, black at
/// `alpha * 0.9` on the light set.
pub fn overlay_a(alpha: f32) -> Hsla {
    if is_light() {
        black_a(alpha * 0.9)
    } else {
        white_a(alpha)
    }
}

/// A drop shadow colour: black at `alpha` on the dark set, about a third of that on
/// the light set.
pub fn shadow_a(alpha: f32) -> Hsla {
    black_a(pick(alpha, alpha * 0.36))
}

/// Toolbar toggle height.
pub const TOGGLE_HEIGHT: f32 = 24.0;
/// Height of regular controls (modals, forms, home and wizard).
pub const CONTROL_HEIGHT_REGULAR: f32 = 28.0;
/// Height of compact controls (toolbars, sidebars, inline rows, popovers).
pub const CONTROL_HEIGHT_COMPACT: f32 = 24.0;
/// Corner radius of buttons, panels and fields (3, 4, 5, 6 or 8).
pub const RADIUS_SM: f32 = 3.0;
/// 4px radius: form fields, menu items.
pub const RADIUS_MD: f32 = 4.0;
/// 5px radius: toolbar buttons.
pub const RADIUS_LG: f32 = 5.0;
/// 8px radius: modal panels.
pub const RADIUS_PANEL: f32 = 8.0;

/// Border of a selected toggle.
pub const TOGGLE_SELECTED_BORDER: Token = tok(0x888888, 0x5d6672);
/// `#bbb`: icon-only menu bar button.
pub const TEXT_ICON: Token = tok(0xbbbbbb, 0x535b66);
/// `#9a9a9a`: quiet destructive button text.
pub const TEXT_QUIET: Token = tok(0x9a9a9a, 0x5f6771);
/// `#ddd`: toggle / menu trigger text.
pub const TEXT_TOGGLE: Token = tok(0xdddddd, 0x2b3038);

// ─── Simple grid (including the row-size slider and the add row) ─────────────

/// Row hover fill.
pub const GRID_ROW_HOVER_BG: Token = tok(0x232323, 0xeef0f3);
/// The opaque colour the lane tint is mixed into on a hovered row.
pub const GRID_CELL_HOVER_BASE: Token = tok(0x2b2b2b, 0xe4e7eb);
/// Ability name text.
pub const GRID_NAME_TEXT: Token = tok(0xeeeeee, 0x15181c);
/// Phase header fill.
pub const GRID_PHASE_HEAD_BG: Token = tok(0x242424, 0xe9ecf0);
/// Phase header top rule and table header bottom rule.
pub const GRID_RULE: Token = tok(0x444444, 0xb9bec8);
/// Slot label text.
pub const GRID_SLOT_TEXT: Token = tok(0xcccccc, 0x14181d);
/// Empty-state text (empty row, empty picker).
pub const GRID_EMPTY_TEXT: Token = tok(0x777777, 0x5f6874);
/// The chip remove badge.
pub const GRID_CHIP_REMOVE_BG: Token = tok(0xc0392b, 0xc0392b);
/// Dashed outline of a gated chip.
pub const GRID_CHIP_GATED_OUTLINE: Token = tok(0x888888, 0x6f7782);
/// Picker border.
pub const GRID_PICKER_BORDER: Token = tok(0x555555, 0xaab0ba);
/// Picker item hover fill.
pub const GRID_PICKER_ITEM_HOVER: Token = tok(0x2f2f2f, 0xe9ecf0);
/// Picker availability reason text (`#c98`).
pub const GRID_PICKER_REASON: Token = tok(0xcc9988, 0x9a4a2e);
/// Keyboard-focus outline of a cell's add button.
pub const GRID_CELL_ADD_FOCUS: Token = tok(0x666666, 0x7a828d);
/// Row-size slider: thumb and filled track.
pub const SLIDER_ACCENT: Token = tok(0x888888, 0x6b7480);
/// Row-size slider unfilled track.
pub const SLIDER_TRACK: Token = tok(0x3b3b3b, 0xdfe2e7);
/// Row-size slider track outline.
pub const SLIDER_TRACK_BORDER: Token = tok(0x858585, 0x8d95a1);

/// Alternate row fill in the fixed columns: `rgba(255,255,255,.03)`.
pub fn grid_row_alt_bg() -> Hsla {
    overlay_a(0.03)
}
/// Selected row fill in the fixed columns: `rgba(109,179,242,.12)`.
pub fn grid_row_selected_bg() -> Hsla {
    rgb_hex(SELECTION_ALT).opacity(0.12)
}
/// Body cell bottom rule `rgba(255,255,255,.11)`.
pub fn grid_cell_rule() -> Hsla {
    overlay_a(0.11)
}
/// Lane left rule `rgba(255,255,255,.1)` (body cells and the filler).
pub fn grid_lane_rule() -> Hsla {
    overlay_a(0.1)
}
/// Damage column right rule `rgba(255,255,255,.2)`.
pub fn grid_data_rule() -> Hsla {
    overlay_a(0.2)
}
/// Slot header cell left rule `rgba(0,0,0,.28)`.
pub fn grid_head_lane_rule() -> Hsla {
    black_a(pick(0.28, 0.12))
}
/// Picker shadow colour `rgba(0,0,0,.5)`.
pub fn grid_picker_shadow() -> Hsla {
    shadow_a(0.5)
}
/// Placement slot hover fill: `#6db3f2` at 25%.
pub fn grid_placement_hover_bg() -> Hsla {
    rgb_hex(SELECTION_ALT).opacity(0.25)
}

// Right sidebar (mit inspector, boss inspector, conflicts, mit reference detail).
/// `#7dc4a0`: mitigation reference effect text.
pub const MIT_EFFECT: Token = tok(0x7dc4a0, 0x1c7550);
/// `#2a2a2a`: divider above the inspector sections.
pub const INSPECTOR_RULE: Token = tok(0x2a2a2a, 0xdfe2e7);
/// `#999`: inspector meta lines, conflict detail.
pub const TEXT_SUBTLE: Token = tok(0x999999, 0x5d6672);
/// `#777`: italic empty-state lines.
pub const TEXT_EMPTY: Token = tok(0x777777, 0x5f6874);
/// `#eee`: inspector / conflict titles.
pub const TEXT_BRIGHT: Token = tok(0xeeeeee, 0x15181c);
/// `#e0b34a`: boss inspector badge.
pub const TEXT_UNTARGETABLE: Token = tok(0xe0b34a, 0x8a6100);
/// `#262626`: boss inspector mitigation row hover.
pub const BG_ROW_HOVER: Token = tok(0x262626, 0xeceef2);
/// `#c33`: conflicts badge.
pub const BADGE_BG: Token = tok(0xcc3333, 0xcc3333);
/// `#2a4`: conflicts badge fill when there are no conflicts.
pub const BADGE_ZERO_BG: Token = tok(0x22aa44, 0x1a7f37);
/// `#061`: conflicts badge text when there are no conflicts.
pub const BADGE_ZERO_TEXT: Token = tok(0x006611, 0xffffff);
/// `#232323`: conflict row.
pub const BG_CONFLICT_ROW: Token = tok(0x232323, 0xffffff);
/// `#2c2c2c`: number-input spin button block.
pub const SPIN_BUTTON_BG: Token = tok(0x2c2c2c, 0xe6e8ec);
/// `#9f9f9f`: the up / down triangles of the spin button.
pub const SPIN_BUTTON_ARROW: Token = tok(0x9f9f9f, 0x5d6672);

// ─── Settings modals (job defaults, ability colours, mit lanes, help) ────────

/// The normal line height of Consolas as a multiple of the font size (15px at 0.8rem):
/// the help modal's key caps.
pub const LINE_MONO: f32 = 15.0 / 12.8;
/// `#2c2c2c`: mit-lane job hover.
pub const BG_JOB_NAV_HOVER: Token = tok(0x2c2c2c, 0xe9ecf0);
/// `#2f3a36`: mit-lane job selected.
pub const BG_JOB_NAV_SELECTED: Token = tok(0x2f3a36, 0xd9efe5);
/// `#7a7a7a`: mit-lane row eye icon while the row is hidden.
pub const TEXT_EYE_HIDDEN: Token = tok(0x7a7a7a, 0x7a828d);
/// A disabled checkbox: border while unchecked, fill while checked.
pub const CHECK_DISABLED_BORDER: Token = tok(0x626262, 0xc3c8d0);
/// See [`CHECK_DISABLED_BORDER`].
pub const CHECK_DISABLED_FILL: Token = tok(0x757575, 0xa3a9b2);
/// The validation bubble: fill, border and badge.
pub const BUBBLE_BG: Token = tok(0x3b3b3b, 0xffffff);
/// See [`BUBBLE_BG`].
pub const BUBBLE_BORDER: Token = tok(0x848484, 0xaab0ba);
/// See [`BUBBLE_BG`].
pub const BUBBLE_BADGE: Token = tok(0xed5d00, 0xd95300);
/// Text and marks on a saturated fill (badges, round remove buttons).
pub const TEXT_ON_SOLID: Token = tok(0xffffff, 0xffffff);
/// The select popup: highlighted item fill and text, popup border.
pub const SELECT_HIGHLIGHT: Token = tok(0x99c8ff, 0x1565c0);
/// See [`SELECT_HIGHLIGHT`].
pub const SELECT_HIGHLIGHT_TEXT: Token = tok(0x101010, 0xffffff);
/// See [`SELECT_HIGHLIGHT`].
pub const SELECT_POPUP_BORDER: Token = tok(0x767676, 0xaab0ba);
/// The two pixel rows of the text area resize grip.
pub const GRIP_SHADE: Token = tok(0x0a0a0a, 0xffffff);
/// See [`GRIP_SHADE`].
pub const GRIP_LINE: Token = tok(0xa3a3a3, 0x8a919c);
/// Stripes of the unset job placeholder.
pub const UNSET_STRIPE: Token = tok(0x1f1f1f, 0xd9dce2);
/// The default keyboard focus ring: the 1px line outside and the 2px band inside.
pub const FOCUS_RING_OUTER: Token = tok(0x101010, 0xffffff);
/// See [`FOCUS_RING_OUTER`].
pub const FOCUS_RING_INNER: Token = tok(0xeeeeee, 0x15181c);
/// `#99c8ff`: a checked radio.
pub const RADIO_CHECKED: Token = tok(0x99c8ff, 0x1565c0);
/// `#b3d6ff`: a checked radio under the pointer (estimate).
pub const RADIO_CHECKED_HOVER: Token = tok(0xb3d6ff, 0x0f4f9a);
/// `#a8a8a8`: an unchecked radio's border under the pointer (estimate).
pub const RADIO_BORDER_HOVER: Token = tok(0xa8a8a8, 0x5d6672);

// ─── Transitions ─────────────────────────────────────────────────────────────
// Everything not listed here changes instantly; do not animate it.
// Each constant is a duration in milliseconds; build the animation with the
// `transition_*` functions (they return the kit's
// `gpui_base::motion::Transition`, sampled with `gpui_base::motion::transition`).

/// Toolbar button: background, border colour, text colour and shadow, 120ms ease.
pub const TOOLBAR_BTN_MS: u64 = 120;
/// Export button chevron flip: 120ms ease.
pub const EXPORT_CHEVRON_MS: u64 = 120;
/// Wizard open button: border colour, background and text colour, 0.15s ease.
pub const SURFACE_BTN_MS: u64 = 150;
/// Wizard add button: scale, 0.12s ease.
pub const ADD_BTN_TRANSFORM_MS: u64 = 120;
/// Wizard add button: shadow and background, 0.18s ease.
pub const ADD_BTN_COLOR_MS: u64 = 180;
/// Roster slot remove hint: opacity, 0.1s ease.
pub const REMOVE_HINT_MS: u64 = 100;
/// Roster slot hover glyph and reorder handle: opacity, 80ms ease-in-out.
pub const HOVER_REVEAL_MS: u64 = 80;
/// Mit bar and simple-grid row flash: 1.2s ease-out, played once.
/// Keyframes: 0% and 100% shadow alpha 0, 30% peak (mit bar: a 4px ring of
/// `rgba(255,220,80,.75)`; grid row: an inset `rgba(255,220,80,.28)` tint).
pub const FLASH_MS: u64 = 1200;
/// Peak of the flash keyframes at 30% of the duration.
pub const FLASH_PEAK_AT: f32 = 0.30;
/// `rgba(255,220,80,1)` base colour of the flash.
pub const FLASH_COLOR: Token = tok(0xffdc50, 0xe0a100);

fn transition(ms: u64, easing: Easing) -> Transition {
    Transition::new(Duration::from_millis(ms))
        .easing(easing)
        .reduced_motion(ReducedMotion::Continue)
}

/// Toolbar button colours: 120ms `ease`.
pub fn transition_toolbar_btn() -> Transition {
    transition(TOOLBAR_BTN_MS, Easing::Ease)
}
/// Export chevron flip: 120ms `ease`.
pub fn transition_export_chevron() -> Transition {
    transition(EXPORT_CHEVRON_MS, Easing::Ease)
}
/// Wizard open button colours: 150ms `ease`.
pub fn transition_surface_btn() -> Transition {
    transition(SURFACE_BTN_MS, Easing::Ease)
}
/// Wizard add button scale: 120ms `ease`.
pub fn transition_add_btn_transform() -> Transition {
    transition(ADD_BTN_TRANSFORM_MS, Easing::Ease)
}
/// Wizard add button shadow/background: 180ms `ease`.
pub fn transition_add_btn_color() -> Transition {
    transition(ADD_BTN_COLOR_MS, Easing::Ease)
}
/// Remove hint opacity: 100ms `ease`.
pub fn transition_remove_hint() -> Transition {
    transition(REMOVE_HINT_MS, Easing::Ease)
}
/// Hover glyph / reorder handle opacity: 80ms `ease-in-out`.
pub fn transition_hover_reveal() -> Transition {
    transition(HOVER_REVEAL_MS, Easing::EaseInOut)
}

// ─── Kit theme ───────────────────────────────────────────────────────────────

/// Applies the app's look to the gpui-component theme. Call once at
/// startup after `gpui_component::init` (`ui::init` does both). Per-component
/// differences the theme cannot express are handled by the wrappers in
/// `ui::controls` / `ui::fields`.
pub fn install(cx: &mut App) {
    Theme::change(pick(ThemeMode::Dark, ThemeMode::Light), None, cx);
    Theme::update(cx, |t| {
        let c = &mut t.colors;
        // Surfaces.
        c.background = rgb_hex(BG_APP);
        c.foreground = rgb_hex(TEXT);
        c.border = rgb_hex(BORDER);
        c.input = rgb_hex(BORDER_FIELD);
        c.popover = rgb_hex(BG_PANEL);
        c.popover_foreground = rgb_hex(TEXT);
        c.muted = rgb_hex(BG_BUTTON);
        c.muted_foreground = rgb_hex(TEXT_MUTED);
        c.overlay = backdrop();
        c.caret = rgb_hex(TEXT);
        c.selection = text_selection();
        // Menu / list hover.
        c.accent = rgb_hex(BG_MENU_HOVER);
        c.accent_foreground = rgb_hex(TEXT_MENU_HOVER);
        c.list = rgb_hex(BG_PANEL);
        c.list_hover = rgb_hex(BG_MENU_HOVER);
        c.list_active = rgb_hex(BG_SELECTED);
        c.list_active_border = rgb_hex(SELECTION_BORDER);
        c.list_even = rgb_hex(BG_PANEL);
        c.list_head = rgb_hex(BG_PANEL);
        c.table = rgb_hex(BG_APP);
        c.table_even = rgb_hex(BG_APP);
        c.table_head = rgb_hex(BG_SURFACE);
        c.table_head_foreground = rgb_hex(TEXT_CAPTION);
        c.table_hover = rgb_hex(BG_TILE_HOVER);
        c.table_active = rgb_hex(BG_SELECTED);
        c.table_active_border = rgb_hex(SELECTION_BORDER);
        c.table_row_border = rgb_hex(BORDER);
        c.title_bar = rgb_hex(BG_APP);
        c.title_bar_border = rgb_hex(BORDER);
        // Focus ring (accent green on toolbar buttons).
        c.ring = rgb_hex(ACCENT_FOCUS);
        c.link = rgb_hex(TEXT_LINK);
        c.link_hover = rgb_hex(TEXT_LINK);
        c.link_active = rgb_hex(TEXT_LINK);
        // Default button = toolbar button.
        c.button = rgb_hex(BG_BUTTON);
        c.button_hover = rgb_hex(BG_BUTTON_HOVER);
        c.button_active = rgb_hex(BG_BUTTON_ACTIVE);
        c.button_foreground = rgb_hex(TEXT_BUTTON);
        c.secondary = rgb_hex(BG_BUTTON);
        c.secondary_hover = rgb_hex(BG_BUTTON_HOVER);
        c.secondary_active = rgb_hex(BG_BUTTON_ACTIVE);
        c.secondary_foreground = rgb_hex(TEXT_BUTTON);
        c.button_secondary = rgb_hex(BG_BUTTON);
        c.button_secondary_hover = rgb_hex(BG_BUTTON_HOVER);
        c.button_secondary_active = rgb_hex(BG_BUTTON_ACTIVE);
        c.button_secondary_foreground = rgb_hex(TEXT_BUTTON);
        // Primary = modal submit button (green, no hover change).
        c.primary = rgb_hex(ACCENT);
        c.primary_hover = rgb_hex(ACCENT);
        c.primary_active = rgb_hex(ACCENT);
        c.primary_foreground = rgb_hex(TEXT_ON_ACCENT);
        c.button_primary = rgb_hex(ACCENT);
        c.button_primary_hover = rgb_hex(ACCENT);
        c.button_primary_active = rgb_hex(ACCENT);
        c.button_primary_foreground = rgb_hex(TEXT_ON_ACCENT);
        // Danger = clear-timeline confirm button (#5a2424 / #6a2828, text #fcc).
        c.danger = rgb_hex(DANGER);
        c.danger_hover = rgb_hex(DANGER);
        c.danger_active = rgb_hex(DANGER);
        c.danger_foreground = rgb_hex(DANGER_FILL_TEXT);
        c.button_danger = rgb_hex(DANGER_FILL);
        c.button_danger_hover = rgb_hex(DANGER_FILL_HOVER);
        c.button_danger_active = rgb_hex(DANGER_FILL);
        c.button_danger_foreground = rgb_hex(DANGER_FILL_TEXT);
        c.warning = rgb_hex(WARNING);
        c.success = rgb_hex(ACCENT);
        c.info = rgb_hex(SELECTION);
        // Scrollbars (dark, always visible).
        c.scrollbar = rgb_hex(BG_APP);
        c.scrollbar_thumb = rgb_hex(KIT_SCROLLBAR_THUMB);
        c.scrollbar_thumb_hover = rgb_hex(KIT_SCROLLBAR_THUMB_HOVER);
        // Checkbox / switch accents follow `primary`.
        c.switch = rgb_hex(BORDER_STRONG);
        c.switch_thumb = rgb_hex(TEXT_STRONG);
        c.slider_bar = rgb_hex(SLIDER_ACCENT);
        c.slider_thumb = rgb_hex(SLIDER_ACCENT);
        // Typography and geometry.
        t.font_family = FONT_FAMILY.into();
        t.mono_font_family = FONT_MONO.into();
        t.font_size = px(REM);
        t.radius = px(RADIUS_SM);
        t.radius_lg = px(RADIUS_PANEL);
        t.shadow = false;
        t.focus_ring = true;
        t.scrollbar_mode = ScrollbarMode::Always;
    });
    install_scrollbars(cx);
}

/// The dark scrollbar: a 15px track `#2c2c2c`, the thumb `#9f9f9f` 9px wide with a
/// 3px inset and fully rounded ends. The hover / pressed thumb colours are
/// estimates. The arrow buttons and the corner are drawn by `ui::scrollbar`; the
/// layout reservation (the kit scrollbar overlays the content) is the caller's.
pub const SCROLLBAR_WIDTH: f32 = 15.0;
/// Track colour of the dark scrollbar.
pub const SCROLLBAR_TRACK: Token = tok(0x2c2c2c, 0xeceef1);
/// Thumb colour at rest.
pub const SCROLLBAR_THUMB: Token = tok(0x9f9f9f, 0xb3b8c1);
/// Thumb colour while hovered (estimate).
pub const SCROLLBAR_THUMB_HOVER: Token = tok(0xbdbdbd, 0x969ca7);
/// Thumb colour while dragged (estimate).
pub const SCROLLBAR_THUMB_ACTIVE: Token = tok(0xd6d6d6, 0x7c838f);

// ─── Left panels (Phases panel, Boss ability panel) ──────────────────────────

/// `1px solid #353535`: the panel header rule and the phase row border.
pub const BORDER_PANEL_RULE: Token = tok(0x353535, 0xd8dbe0);
/// Phase row background.
pub const BG_PHASE_ROW: Token = tok(0x232323, 0xffffff);
/// Collapsed boss type entry hover background.
pub const BG_ENTRY_HOVER: Token = tok(0x333333, 0xdde0e6);
/// Collapsed boss type entry hover border.
pub const BORDER_ENTRY_HOVER: Token = tok(0x6a6a6a, 0x959caa);
/// Boss instance phase header bottom rule.
pub const BORDER_PHASE_GROUP: Token = tok(0x2a3a4a, 0xc5d4e4);
/// Boss type name text (collapsed and editable).
pub const TEXT_TYPE_NAME: Token = tok(0xf0f0f0, 0x15181c);

fn install_scrollbars(cx: &mut App) {
    use gpui_base::{ScrollbarStyles, ScrollbarTheme};
    let track = rgb_hex(SCROLLBAR_TRACK);
    let styles = ScrollbarStyles::default()
        .track(|s| s.bg(track).width(px(SCROLLBAR_WIDTH)))
        .track_hover(|s| s.bg(track).width(px(SCROLLBAR_WIDTH)))
        .track_active(|s| s.bg(track).width(px(SCROLLBAR_WIDTH)))
        .thumb(|s| {
            s.bg(rgb_hex(SCROLLBAR_THUMB))
                .width(px(9.))
                .inset(px(3.))
                .radius(px(4.5))
                .min_length(px(24.))
        })
        .thumb_hover(|s| {
            s.bg(rgb_hex(SCROLLBAR_THUMB_HOVER))
                .width(px(9.))
                .inset(px(3.))
                .radius(px(4.5))
        })
        .thumb_active(|s| {
            s.bg(rgb_hex(SCROLLBAR_THUMB_ACTIVE))
                .width(px(9.))
                .inset(px(3.))
                .radius(px(4.5))
        });
    let base = gpui_base::Theme::global_mut(cx);
    let (mode, motion) = (base.scrollbar.mode(), base.scrollbar.motion());
    base.scrollbar = ScrollbarTheme::new()
        .with_mode(mode)
        .with_motion(motion)
        .with_styles(styles);
}

// ─── Share / Image export / Update notice / Export menu ──────────────────────

/// The dark radio button (the Share modal's Attribution group): fill and ring.
pub const RADIO_FILL: Token = tok(0x3b3b3b, 0xffffff);
pub const RADIO_BORDER: Token = tok(0x858585, 0x7a828d);
/// Glyph of a disabled export menu row.
pub const EXPORT_GLYPH_DISABLED: Token = tok(0x5a5340, 0xcdbf99);
/// Export menu badge: text, border and fill (`rgba(212, 165, 68, 0.08)`, as RRGGBBAA).
pub const EXPORT_BADGE_TEXT: Token = tok(0xb89042, 0x8a6100);
pub const EXPORT_BADGE_BORDER: Token = tok(0x5a4a26, 0xdcc48a);
pub const EXPORT_BADGE_BG: Token = tok_a(0xd4a54414, 0xd4a54424);
/// `#8c8`: image-export status (success).
pub const STATUS_OK: Token = tok(0x88cc88, 0x1f7a34);
/// `#e57373`: share count over the limit, image-export status (error).
pub const STATUS_ERROR: Token = tok(0xe57373, 0xc62828);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_every_channel_value() {
        for v in 0..=255u32 {
            for shift in [16, 8, 0] {
                let hex = format!("#{:06x}", v << shift);
                let parsed = parse_hex_color(&hex).expect("parses");
                assert_eq!(to_hex_color(parsed), hex);
            }
        }
    }

    #[test]
    fn parses_short_and_upper_case_forms() {
        assert_eq!(to_hex_color(parse_hex_color("#4A8").unwrap()), "#44aa88");
        assert_eq!(to_hex_color(parse_hex_color(" 4a8 ").unwrap()), "#44aa88");
        assert_eq!(to_hex_color(parse_hex_color("#FFAA33").unwrap()), "#ffaa33");
        assert!(parse_hex_color("#12345").is_none());
        assert!(parse_hex_color("#gggggg").is_none());
        assert!(parse_hex_color("#ééé").is_none());
        assert!(parse_hex_color("").is_none());
    }

    #[test]
    fn light_text_is_readable_on_light_surfaces() {
        use ffxiv_timeline_core::logic::contrast::{contrast_ratio, rgb_from_hex};
        let ratio = |fg: Token, bg: Token| {
            contrast_ratio(rgb_from_hex(fg.light() >> 8), rgb_from_hex(bg.light() >> 8))
        };
        for bg in [BG_APP, BG_STRIP, BG_PANEL, BG_POPOVER] {
            for fg in [TEXT, TEXT_MUTED, TEXT_LABEL, ACCENT, DANGER_TEXT] {
                assert!(ratio(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {}", ratio(fg, bg));
            }
        }
        for role in [ROLE_TANK, ROLE_HEALER, ROLE_DPS, ROLE_UNSET] {
            assert!(ratio(TEXT_ON_ROLE, role) >= 4.5, "{role:?}");
        }
    }
}
