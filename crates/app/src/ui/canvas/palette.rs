//! Colours and fixed sizes of the canvas for the two appearances (Dark and Light).
//!
//! Lanes read their colours from here so the appearance reaches every row.

use gpui::Hsla;

use crate::ui::theme::{black_a, rgb_hex, rgba_hex, white_a};

/// Width of a lane label (`LANE_LABEL_WIDTH_PX`).
pub const LABEL_WIDTH: f32 = 140.0;
/// Width of the job gutter in the separated chip layouts (`JOB_GUTTER_PX`).
pub const GUTTER_WIDTH: f32 = 28.0;
/// Height of a ruler row (includes the 1px bottom border).
pub const RULER_ROW_HEIGHT: f32 = 28.0;
/// Height of the solid separator below the boss row.
pub const BOSS_ROW_BORDER: f32 = 10.0;
/// Height of a player header row and of a chip section row.
pub const PLAYER_HEADER_ROW_HEIGHT: f32 = 28.0;

/// Paint order of the layers that stay put while the canvas scrolls.
/// Higher values paint on top (they are `deferred` draws, see `frame::StickyLayer`).
pub mod z {
    /// Lane labels and sub-lane labels.
    pub const LABEL: usize = 2;
    /// Job gutters and ruler rows; later siblings win ties.
    pub const GUTTER_RULER: usize = 3;
    /// The boss lane (content, then its label): pinned under the ruler once scrolled, above
    /// the player lanes, their labels and gutters. It never paints over the ruler.
    pub const BOSS_LANE: usize = 4;
    /// The boss placement picker.
    pub const BOSS_PICKER: usize = 60;
}

/// Every colour that differs between the appearances, resolved for one of them.
#[derive(Clone, Copy, Debug)]
pub struct CanvasPalette {
    pub light: bool,
    /// Background of the scroll region.
    pub scroll_bg: Hsla,
    /// Bottom border of a lane row.
    pub row_border: Hsla,
    /// Lane label fill, text, right border.
    pub label_bg: Hsla,
    pub label_text: Hsla,
    pub label_border: Hsla,
    /// Ruler label fill; the phase row fill is the same.
    pub ruler_label_bg: Hsla,
    /// Ruler track fill and its bottom border (also the phase row's dashed border).
    pub ruler_track_bg: Hsla,
    pub ruler_track_border: Hsla,
    /// Tick, labelled tick and tick label colours.
    pub tick: Hsla,
    pub tick_labeled: Hsla,
    pub tick_label: Hsla,
    /// Boss label fill and text, Start / End prefix colour.
    pub boss_label_bg: Hsla,
    pub boss_label_text: Hsla,
    pub boss_prefix: Hsla,
    /// Boss name and Start / End field border and fill on hover / focus.
    pub boss_field_border: Hsla,
    pub boss_field_bg: Hsla,
    /// Separator below the boss row.
    pub boss_row_border: Hsla,
    /// Boss pin track fill.
    pub boss_track_bg: Hsla,
    /// Boss label strip fill and bottom border.
    pub strip_bg: Hsla,
    pub strip_border: Hsla,
    /// Boss marker label rest fill / text, selected ring, lethal border.
    pub marker_label_bg: Hsla,
    pub marker_label_text: Hsla,
    pub marker_selected_ring: Hsla,
    pub marker_lethal_border: Hsla,
    /// Gridline colour.
    pub gridline: Hsla,
    /// Pre-pull shade and pull line.
    pub pre_pull_shade: Hsla,
    pub pull_line: Hsla,
    /// Phase divider (colour already carries its opacity).
    pub phase_divider: Hsla,
    /// The chip section's 10px border (Top: bottom, Bottom: top).
    pub chip_section_border: Hsla,
    /// Job gutter fill and right border, and the phantom gutter on the ruler row.
    pub gutter_bg: Hsla,
    pub gutter_border: Hsla,
    pub phantom_ruler_bg: Hsla,
    // ── player lanes and sub-lanes ──
    /// Player header row bottom border.
    pub player_header_border: Hsla,
    /// Player header track and chip row track.
    pub player_header_track_bg: Hsla,
    /// Sub-lane bottom border.
    pub sub_lane_border: Hsla,
    /// Sub-lane track fill.
    pub sub_lane_track_bg: Hsla,
    /// Boss-hit guide and lethal boss-hit guide fill.
    pub damage_guide: Hsla,
    pub damage_guide_lethal: Hsla,
    /// Top border (4px) between slot mit groups.
    pub slot_group_border: Hsla,
    /// Mit bar fill shares (active / faint / strong) as 0..1.
    pub mit_fill_active: f32,
    pub mit_fill_faint: f32,
    pub mit_fill_strong: f32,
}

impl CanvasPalette {
    pub fn of(light: bool) -> Self {
        if light {
            Self::light()
        } else {
            Self::dark()
        }
    }

    fn dark() -> Self {
        Self {
            light: false,
            scroll_bg: rgb_hex(0x161616),
            row_border: rgb_hex(0x333333),
            label_bg: rgb_hex(0x1c1c1c),
            label_text: rgb_hex(0xcccccc),
            label_border: rgb_hex(0x333333),
            ruler_label_bg: rgb_hex(0x1f1f1f),
            ruler_track_bg: rgb_hex(0x1f1f1f),
            ruler_track_border: rgb_hex(0x333333),
            tick: rgb_hex(0x333333),
            tick_labeled: rgb_hex(0x555555),
            tick_label: rgb_hex(0xffffff),
            boss_label_bg: rgb_hex(0x2a1f15),
            boss_label_text: rgb_hex(0xff8800),
            boss_prefix: rgba_hex(0xff8800bf),
            boss_field_border: rgba_hex(0xff880073),
            boss_field_bg: black_a(0.25),
            boss_row_border: rgb_hex(0x2a1f15),
            boss_track_bg: rgb_hex(0x161616),
            strip_bg: rgb_hex(0x141414),
            strip_border: rgb_hex(0x222222),
            marker_label_bg: rgb_hex(0x2a2a2a),
            marker_label_text: rgb_hex(0xe8e8e8),
            marker_selected_ring: rgb_hex(0x66ccff),
            marker_lethal_border: rgb_hex(0xff5a5a),
            gridline: white_a(0.03),
            pre_pull_shade: rgba_hex(0xffc85a0d),
            pull_line: rgba_hex(0xffc85a73),
            phase_divider: rgb_hex(0xd0d0d0).opacity(0.3),
            chip_section_border: rgb_hex(0x2a1f15),
            gutter_bg: rgb_hex(0x2a2a2a),
            gutter_border: rgb_hex(0x333333),
            phantom_ruler_bg: rgb_hex(0x1f1f1f),
            player_header_border: rgb_hex(0x2a2a2a),
            player_header_track_bg: rgb_hex(0x000000),
            sub_lane_border: rgb_hex(0x242424),
            sub_lane_track_bg: rgb_hex(0x181818),
            damage_guide: rgba_hex(0xffdc7859),
            damage_guide_lethal: rgba_hex(0xff5a5a8c),
            slot_group_border: rgba_hex(0xffffff46),
            mit_fill_active: 0.60,
            mit_fill_faint: 0.50,
            mit_fill_strong: 0.82,
        }
    }

    fn light() -> Self {
        Self {
            light: true,
            scroll_bg: rgb_hex(0xf7f8f9),
            row_border: rgb_hex(0xd8dbe0),
            label_bg: rgb_hex(0xf6f7f8),
            label_text: rgb_hex(0x24292f),
            label_border: rgb_hex(0xd8dbe0),
            ruler_label_bg: rgb_hex(0xeceef1),
            ruler_track_bg: rgb_hex(0xeceef1),
            ruler_track_border: rgb_hex(0xd0d4da),
            tick: rgb_hex(0xc5c9d0),
            tick_labeled: rgb_hex(0x7a828d),
            tick_label: rgb_hex(0x1f2328),
            boss_label_bg: rgb_hex(0xfbe7c6),
            boss_label_text: rgb_hex(0x7a4300),
            boss_prefix: rgba_hex(0x7a4300d9),
            boss_field_border: rgba_hex(0x7a430073),
            boss_field_bg: white_a(0.7),
            boss_row_border: rgb_hex(0xf3d9a8),
            boss_track_bg: rgb_hex(0xffffff),
            strip_bg: rgb_hex(0xf1f2f4),
            strip_border: rgb_hex(0xd8dbe0),
            marker_label_bg: rgb_hex(0xe1e4e9),
            marker_label_text: rgb_hex(0x1f2328),
            marker_selected_ring: rgb_hex(0x1565c0),
            marker_lethal_border: rgb_hex(0xc62828),
            gridline: black_a(0.07),
            pre_pull_shade: rgba_hex(0xbe780017),
            pull_line: rgba_hex(0xb4690099),
            phase_divider: rgb_hex(0x1f2328).opacity(0.35),
            chip_section_border: rgb_hex(0xf3d9a8),
            gutter_bg: rgb_hex(0xe6e8ec),
            gutter_border: rgb_hex(0xd8dbe0),
            phantom_ruler_bg: rgb_hex(0xeceef1),
            player_header_border: rgb_hex(0xd8dbe0),
            player_header_track_bg: rgb_hex(0xe4e7ec),
            sub_lane_border: rgb_hex(0xe3e6ea),
            sub_lane_track_bg: rgb_hex(0xffffff),
            damage_guide: rgba_hex(0xc777008c),
            damage_guide_lethal: rgba_hex(0xd32f2fb3),
            slot_group_border: rgb_hex(0xc5c9d0),
            mit_fill_active: 0.50,
            mit_fill_faint: 0.26,
            mit_fill_strong: 0.82,
        }
    }
}

/// Boss marker colours.
pub mod marker {
    use crate::ui::theme::{tok, tok_a, Token};
    /// Pin fill and glow (4px, `rgba(255,136,0,.5)`).
    pub const PIN: Token = tok(0xff8800, 0xe07000);
    pub const PIN_GLOW: Token = tok_a(0xff880080, 0xe0700066);
    /// Lethal pin (`#e44`, glow 6px `rgba(238,68,68,.6)`).
    pub const LETHAL_PIN: Token = tok(0xee4444, 0xd32f2f);
    pub const LETHAL_PIN_GLOW: Token = tok_a(0xee444499, 0xd32f2f80);
    /// Needs-target pin (`#fa3`, glow 6px `rgba(255,170,51,.7)`), label fill, label text.
    pub const NEEDS_TARGET_PIN: Token = tok(0xffaa33, 0xe08a00);
    pub const NEEDS_TARGET_PIN_GLOW: Token = tok_a(0xffaa33b3, 0xe08a0099);
    pub const NEEDS_TARGET_LABEL_TEXT: Token = tok(0x111111, 0x111111);
    /// Leader line strokes (`rgba(255,136,0,.45)`, lethal `rgba(238,68,68,.45)`, needs target `rgba(255,170,51,.55)`).
    pub const LEADER: Token = tok_a(0xff880073, 0xc7600080);
    pub const LETHAL_LEADER: Token = tok_a(0xee444473, 0xd32f2f80);
    pub const NEEDS_TARGET_LEADER: Token = tok_a(0xffaa338c, 0xc7770099);
}

/// The boss track's hover ghost (a translucent green block).
pub mod ghost {
    use crate::ui::theme::{tok_a, Token};
    pub const FILL: Token = tok_a(0x78dc7838, 0x2e9e4e33);
    pub const BORDER: Token = tok_a(0x78dc7880, 0x2e9e4e99);
}

/// Boss placement picker colours.
pub mod picker {
    use crate::ui::theme::{tok, Token};
    /// Picker fill and border (shadow: 0 4px 16px `rgba(0,0,0,.55)`).
    pub const BG: Token = tok(0x1a1a1a, 0xffffff);
    pub const BORDER: Token = tok(0x555555, 0xaab0ba);
    /// Empty-state and meta text.
    pub const MUTED_TEXT: Token = tok(0x888888, 0x5d6672);
    /// Item fill, border, text; hover fill and border.
    pub const ITEM_BG: Token = tok(0x222222, 0xf6f7f8);
    pub const ITEM_BORDER: Token = tok(0x333333, 0xd8dbe0);
    pub const ITEM_TEXT: Token = tok(0xdddddd, 0x1f2328);
    pub const ITEM_HOVER_BG: Token = tok(0x2c2c2c, 0xe9ecf0);
    pub const ITEM_HOVER_BORDER: Token = tok(0x555555, 0x9aa1ad);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_surface_follows_the_appearance() {
        let (d, l) = (CanvasPalette::of(false), CanvasPalette::of(true));
        assert_ne!(d.scroll_bg, l.scroll_bg);
        assert_ne!(d.strip_bg, l.strip_bg);
        assert_ne!(d.player_header_track_bg, l.player_header_track_bg);
        assert!(l.light && !d.light);
    }
}

// ─── Player lanes, sub-lanes, mit bars, damage chips ─────────────────────────

/// Colours of the player lanes, sub-lane labels, mit bars and damage chips that differ
/// between the appearances. The token groups in the modules below cover the rest.
#[derive(Clone, Copy, Debug)]
pub struct LanePalette {
    /// Opacity of the lane / chip row of an unset slot.
    pub unset_opacity: f32,
    /// Player label text of an assigned slot (drawn on the role tint).
    pub player_label_text: Hsla,
    /// Chip section row bottom border.
    pub chip_row_border: Hsla,
    /// Active band border.
    pub bar_border: Hsla,
    /// Cooldown stripes (`a`, `b`) and border, also used by shared-cooldown bands.
    pub cooldown_a: Hsla,
    pub cooldown_b: Hsla,
    pub cooldown_border: Hsla,
    /// Held extension right dashed border colour and the solid border.
    pub held_dash: Hsla,
    pub held_border: Hsla,
    /// Resize handle line (rest / hover) colours.
    pub handle: Hsla,
    pub handle_active: Hsla,
    /// Inner execution-zone borders.
    pub zone_inner: Hsla,
    /// Conditional bonus marker glyph colour.
    pub marker: Hsla,
    /// Selected bar border and inset ring; selected child icon outline.
    pub select: Hsla,
    pub select_inset: Hsla,
}

impl LanePalette {
    pub fn of(light: bool) -> Self {
        if light {
            Self {
                unset_opacity: 0.6,
                player_label_text: rgb_hex(0x14181d),
                chip_row_border: rgb_hex(0xd0d4da),
                bar_border: black_a(0.28),
                cooldown_a: rgba_hex(0x4b556380),
                cooldown_b: rgba_hex(0x4b55631f),
                cooldown_border: rgba_hex(0x4b556385),
                held_dash: black_a(0.4),
                held_border: black_a(0.14),
                handle: black_a(0.55),
                handle_active: black_a(0.85),
                zone_inner: black_a(0.35),
                marker: black_a(0.75),
                select: rgb_hex(0x1565c0),
                select_inset: rgba_hex(0x1565c066),
            }
        } else {
            Self {
                unset_opacity: 0.55,
                player_label_text: rgb_hex(0xcccccc),
                chip_row_border: rgb_hex(0x2a2a2a),
                bar_border: white_a(0.18),
                cooldown_a: rgba_hex(0xa0a0a038),
                cooldown_b: rgba_hex(0xa0a0a014),
                cooldown_border: rgba_hex(0xa0a0a04d),
                held_dash: white_a(0.55),
                held_border: white_a(0.14),
                handle: white_a(0.55),
                handle_active: white_a(0.9),
                zone_inner: white_a(0.45),
                marker: white_a(0.85),
                select: rgb_hex(0x66ccff),
                select_inset: rgba_hex(0x66ccff66),
            }
        }
    }
}

/// Placement preview (active and cooldown parts).
pub mod placement_ghost {
    use crate::ui::theme::{tok_a, Token};
    pub const ACTIVE_FILL: Token = tok_a(0x78dc7838, 0x2e9e4e33);
    pub const ACTIVE_BORDER: Token = tok_a(0x78dc7880, 0x2e9e4e99);
    pub const COOLDOWN_FILL: Token = tok_a(0xa0a0a029, 0x4b556324);
    pub const COOLDOWN_BORDER: Token = tok_a(0xa0a0a059, 0x4b556366);
}

/// Mit bar colours that are not part of [`LanePalette`].
pub mod bar {
    use crate::ui::theme::{tok, tok_a, Token};
    /// Dashed border of a bar that needs a target or is in conflict; unset badge border.
    pub const NEEDS_TARGET: Token = tok(0xffaa33, 0xc77700);
    /// A barrier row: its fill (0.42 / 0.50 alpha) and its rim; the rim also marks where a
    /// shield broke, where a barrier was used up and where one was handed over.
    pub const BARRIER_FILL: Token = tok_a(0xf0a0406b, 0xc7770080);
    pub const BARRIER_RIM: Token = tok(0xf0a040, 0x7a4300);
    pub const BADGE_UNSET_BG: Token = tok_a(0x281900b3, 0xfff3d6f2);
    pub const BADGE_UNSET_TEXT: Token = tok(0xffcc66, 0x7a4300);
}

/// Damage chip colours.
pub mod chip {
    use crate::ui::theme::{tok, tok_a, Token};
    pub const BORDER: Token = tok(0x3a8e4f, 0x2e7d43);
    pub const BORDER_LETHAL: Token = tok(0xcc3333, 0xc62828);
    pub const BORDER_ZERO: Token = tok(0xdddddd, 0x7a828d);
    pub const HP: Token = tok(0x7ed094, 0x7ed094);
    pub const MISSING: Token = tok(0xffffff, 0xffffff);
    pub const MISSING_LETHAL: Token = tok(0xffaaaa, 0xffaaaa);
    pub const SHIELD: Token = tok(0xf0a040, 0xf0a040);
    pub const TEXT: Token = tok(0x000000, 0x000000);
    pub const FOCUS: Token = tok(0x4aa3ff, 0x1565c0);
    /// Ring and glow of a chip whose slot carries its HP.
    pub const CARRIED_RING: Token = tok(0xc46fe6, 0x9b3fc4);
    pub const CARRIED_GLOW: Token = tok_a(0xb25fd6b3, 0x9b3fc480);
}

/// Fill of the chip row label.
pub const CHIP_LABEL_BG: crate::ui::theme::Token = crate::ui::theme::tok(0x1c1c1c, 0xeceef1);
/// Glow of a lethal boss-hit guide (3px blur).
pub const LETHAL_GUIDE_GLOW: crate::ui::theme::Token =
    crate::ui::theme::tok_a(0xff5a5a66, 0xd32f2f4d);
