//! Pure helpers for the Share image: the pixel-ratio clamp ([`clamp_pixel_ratio`]),
//! the filename sanitiser ([`sanitize_filename`]), the layout constants of the
//! title band and the choice of which rows the image holds ([`filter_render_items`]); the
//! rasterising itself lives in the app crate.

use std::collections::HashSet;

use super::simple_grid::RenderItem;
use crate::domain::phases::phase_ordinal_for;
use crate::domain::types::{BossAbilityInstance, Phase};
use crate::util::{is_trim_whitespace, trim_whitespace};

/// Maximum image dimension (width or height) the export allows, in pixels.
pub const MAX_CANVAS_PX: f64 = 15000.0;
/// Unscaled title-band height.
pub const TITLE_BAND_PX: f64 = 48.0;
/// Unscaled left padding of the title text.
pub const TITLE_PAD_PX: f64 = 16.0;
/// Unscaled title font size.
pub const TITLE_FONT_PX: f64 = 22.0;

/// Target ratio 2 for crisp text/icons, stepped down (integer floor => {1, 2} in
/// practice) so neither dimension exceeds the maximum image dimension. Very long fights
/// (ultimates) drop to 1; never below 1. The usual `max_canvas_px` is
/// [`MAX_CANVAS_PX`].
pub fn clamp_pixel_ratio(width: f64, height: f64, max_canvas_px: f64) -> f64 {
    let max_dim = width.max(height).max(1.0);
    let fit = (max_canvas_px / max_dim).floor();
    1.0_f64.max(2.0_f64.min(fit))
}

/// Start offsets of the tiles of `tile` pixels that cover `total` pixels (the last tile may
/// stick out past the end). Empty for a `tile` of 0.
pub fn tile_origins(total: u32, tile: u32) -> impl Iterator<Item = u32> {
    let end = if tile == 0 { 0 } else { total };
    (0..end).step_by(tile.max(1) as usize)
}

/// Strip characters illegal in file names (Windows is the strictest target) and
/// collapse whitespace (folding tabs/newlines), for the Save dialog's default name.
/// May return `""`: the caller falls back to `"timeline"`.
pub fn sanitize_filename(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                ' '
            } else {
                c
            }
        })
        .collect();
    // Collapse each whitespace run to a single space.
    let mut collapsed = String::with_capacity(replaced.len());
    let mut in_run = false;
    for c in replaced.chars() {
        if is_trim_whitespace(c) {
            if !in_run {
                collapsed.push(' ');
            }
            in_run = true;
        } else {
            collapsed.push(c);
            in_run = false;
        }
    }
    trim_whitespace(&collapsed).to_string()
}

/// The rows an image holds: one phase (`phase_position`, the 1-based position in
/// `phases`) or all of them, without the rows of the boss ability types in `hidden_type_ids`. A phase header stays only
/// while a row of its phase does.
pub fn filter_render_items(
    items: Vec<RenderItem>,
    boss_instances: &[BossAbilityInstance],
    phases: &[Phase],
    phase_position: Option<usize>,
    hidden_type_ids: &HashSet<String>,
) -> Vec<RenderItem> {
    let mut kept = Vec::with_capacity(items.len());
    let mut header: Option<RenderItem> = None;
    for item in items {
        match item {
            RenderItem::Phase { ordinal, .. } => {
                header = phase_position.is_none_or(|p| p == ordinal).then_some(item);
            }
            RenderItem::Hit { source_index, .. } => {
                let inst = &boss_instances[source_index];
                let in_phase = phase_position
                    .is_none_or(|p| phase_ordinal_for(inst.effect_time, phases) == Some(p));
                if in_phase && !hidden_type_ids.contains(&inst.type_id) {
                    kept.extend(header.take());
                    kept.push(item);
                }
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::simple_grid::{build_render_items, sort_rows};

    // ─── clamp_pixel_ratio ──────────────────────────────────────────────────

    #[test]
    fn targets_2_for_normal_grids() {
        assert_eq!(clamp_pixel_ratio(1200.0, 2000.0, MAX_CANVAS_PX), 2.0);
    }

    #[test]
    fn stays_at_2_right_at_the_half_ceiling_boundary() {
        assert_eq!(clamp_pixel_ratio(7500.0, 100.0, 15000.0), 2.0);
    }

    #[test]
    fn steps_down_to_1_once_a_dimension_passes_the_half_ceiling() {
        assert_eq!(clamp_pixel_ratio(100.0, 8000.0, 15000.0), 1.0);
    }

    #[test]
    fn never_drops_below_1_even_past_the_full_ceiling() {
        assert_eq!(clamp_pixel_ratio(100.0, 16000.0, 15000.0), 1.0);
    }

    #[test]
    fn never_exceeds_2_for_tiny_grids() {
        assert_eq!(clamp_pixel_ratio(10.0, 10.0, 15000.0), 2.0);
    }

    // ─── tile_origins ───────────────────────────────────────────────────────

    #[test]
    fn tiles_cover_the_whole_extent() {
        assert_eq!(
            tile_origins(2465, 1000).collect::<Vec<_>>(),
            [0, 1000, 2000]
        );
        assert_eq!(tile_origins(1000, 1000).collect::<Vec<_>>(), [0]);
        assert_eq!(tile_origins(600, 1000).collect::<Vec<_>>(), [0]);
        assert_eq!(
            tile_origins(2001, 1000).collect::<Vec<_>>(),
            [0, 1000, 2000]
        );
    }

    #[test]
    fn no_tiles_for_an_empty_extent_or_tile() {
        assert_eq!(tile_origins(0, 1000).count(), 0);
        assert_eq!(tile_origins(500, 0).count(), 0);
    }

    // ─── sanitize_filename ──────────────────────────────────────────────────

    #[test]
    fn replaces_characters_illegal_in_file_names() {
        assert_eq!(sanitize_filename("UCOB: P2 <mit>/\"x\""), "UCOB P2 mit x");
    }

    #[test]
    fn keeps_hyphens_and_collapses_runs_of_whitespace() {
        assert_eq!(sanitize_filename("  UCOB - P2   mit  "), "UCOB - P2 mit");
    }

    #[test]
    fn returns_empty_string_when_nothing_usable_remains() {
        assert_eq!(sanitize_filename("///"), "");
    }

    // ─── additional cases ───────────────────────────────────────────────────

    #[test]
    fn sanitize_folds_tabs_and_newlines() {
        assert_eq!(sanitize_filename("a\t\nb\u{00A0}c"), "a b c");
    }

    // ─── filter_render_items / export_mechanics ─────────────────────────────

    fn boss(id: &str, type_id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.into(),
            type_id: type_id.into(),
            effect_time: t,
            ..BossAbilityInstance::default()
        }
    }

    fn phase(id: &str, start: f64, name: &str) -> Phase {
        Phase {
            id: id.into(),
            start_time: start,
            name: name.into(),
            kind: Default::default(),
        }
    }

    /// Hits a1 (type a, 5 s), b1 (type b, 10 s), a2 (type a, 70 s), b2 (type b, 80 s)
    /// and phases starting at 0 and 60.
    fn fixture() -> (Vec<BossAbilityInstance>, Vec<Phase>, Vec<RenderItem>) {
        let hits = vec![
            boss("a1", "a", 5.0),
            boss("b1", "b", 10.0),
            boss("a2", "a", 70.0),
            boss("b2", "b", 80.0),
        ];
        let phases = vec![phase("p1", 0.0, "One"), phase("p2", 60.0, "Two")];
        let items = build_render_items(&hits, &sort_rows(&hits), &phases);
        (hits, phases, items)
    }

    /// `P{n}` for a header, the instance id for a row.
    fn labels(items: &[RenderItem], hits: &[BossAbilityInstance]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                RenderItem::Phase { ordinal, .. } => format!("P{ordinal}"),
                RenderItem::Hit { source_index, .. } => hits[*source_index].id.clone(),
            })
            .collect()
    }

    #[test]
    fn no_choice_keeps_every_row() {
        let (hits, phases, items) = fixture();
        let all = filter_render_items(items.clone(), &hits, &phases, None, &HashSet::new());
        assert_eq!(all, items);
    }

    #[test]
    fn one_phase_keeps_its_header_and_rows_only() {
        let (hits, phases, items) = fixture();
        let two = filter_render_items(items, &hits, &phases, Some(2), &HashSet::new());
        assert_eq!(labels(&two, &hits), ["P2", "a2", "b2"]);
    }

    #[test]
    fn hidden_types_drop_their_rows_and_an_emptied_phase_loses_its_header() {
        let (hits, phases, items) = fixture();
        let hide_a: HashSet<String> = ["a".to_string()].into();
        let kept = filter_render_items(items.clone(), &hits, &phases, None, &hide_a);
        assert_eq!(labels(&kept, &hits), ["P1", "b1", "P2", "b2"]);
        let hide_both: HashSet<String> = ["a".to_string(), "b".to_string()].into();
        assert!(filter_render_items(items.clone(), &hits, &phases, None, &hide_both).is_empty());
        // One phase and a hidden type together.
        let kept = filter_render_items(items, &hits, &phases, Some(1), &hide_a);
        assert_eq!(labels(&kept, &hits), ["P1", "b1"]);
    }

    #[test]
    fn rows_without_phases_filter_by_type_only() {
        let hits = vec![boss("a1", "a", 5.0), boss("b1", "b", 10.0)];
        let items = build_render_items(&hits, &sort_rows(&hits), &[]);
        let hide_b: HashSet<String> = ["b".to_string()].into();
        let kept = filter_render_items(items, &hits, &[], None, &hide_b);
        assert_eq!(labels(&kept, &hits), ["a1"]);
    }
}
