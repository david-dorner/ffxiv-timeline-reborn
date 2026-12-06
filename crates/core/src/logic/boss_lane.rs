//! Pure computations behind the boss lane: label strip, pins, hover/click
//! placement, and the name/Start/End label.
//!
//! | Function | What |
//! |---|---|
//! | [`phase_prefix_by_id`] | per-instance `"P2: "` / `"I1: "` prefix |
//! | [`pack_boss_labels`] | label-strip row packing (items + shift by `start_sec`) |
//! | [`lane_instances`] | the instances the strip lays out (phase focus, Hide tank busters) |
//! | [`without_tank_buster_marks`] | damage marks minus the tank-buster-only seconds |
//! | [`content_height`] | strip + track height |
//! | [`pinned_cutoff`], [`pinned_offset`] | where the lane pins while scrolling down |
//! | [`hover_sec`], [`track_click_sec`] | no boss ghost / clicks in the Pre-pull section |
//! | [`hover_ghost_width_px`] | ghost width |
//! | [`is_lethal`] | marker lethal flag from the aggregate damage at that time |
//! | [`marker_layout`] | label top, label dx, leader SVG geometry, pin |
//! | [`selected_hit_times`] | effect times of the selected placement's hits (canvas highlight) |
//! | [`marker_title`] | marker tooltip |
//! | [`marker_target_state`] | needs-target colouring rule |
//! | [`commit_boss_name`], [`strip_newlines`] | boss-name draft commit |
//! | [`start_is_valid`], [`start_commit`], [`end_is_valid`], titles | Start / End field rules |
//!
//! Placement click = `TimelineStore::add_boss_ability_instance(BossInstanceInput {
//! type_id, effect_time: sec, target_slot_ids: vec![] })` after the
//! `BossPlacementPicker` pick (the placement picker lists `types`; it needs no
//! further logic). Not extracted (view-only): the centring scroll-into-view effect.

use std::collections::{HashMap, HashSet};

use super::boss_label_packing::{clamp_label_center, pack_label_rows, PackInput, PackResult};
use super::damage_chip::DamageMark;
use super::mit_display::tank_buster_type_ids;
use super::number_format::to_locale_string;
use super::timeline_constants::{
    boss_lane_strip_height, estimate_label_width, seconds_to_timecode, BOSS_PIN_HEIGHT,
    BOSS_TRACK_HEIGHT, LABEL_HEIGHT, LABEL_ROW_GAP, STRIP_BOTTOM_PADDING,
};
use crate::domain::boss_ability_name::{labelled_name, AliasDisplay};
use crate::domain::damage::DamageByTime;
use crate::domain::hit_series::{find_hit, flat_hits, hit_count, hit_offset, hits_of};
use crate::domain::phases::phase_label_for;
use crate::domain::tank_buster::{hit_series, tank_buster_summary};
use crate::domain::targeting::targeting_for_boss;
use crate::domain::types::{
    effective_type, BossAbilityInstance, BossAbilityType, Phase, MAX_FIGHT_DURATION_SEC,
    MAX_PRE_PULL_SEC,
};

/// Hard ceiling on the visible width of a marker label.
/// `estimate_label_width` can exceed this for long names; clamping uses the visible
/// width so we don't over-shift labels whose extra text is invisible anyway.
pub const MAX_LABEL_WIDTH_PX: f64 = 140.0;
/// Fallback when the boss-name draft is blank.
pub const BOSS_NAME_FALLBACK: &str = "Boss Name";
/// Boss-name textarea placeholder.
pub const BOSS_NAME_PLACEHOLDER: &str = "Boss name";
pub const START_ARIA_LABEL: &str = "Timeline start (0:00 or a negative pre-pull time)";
pub const END_ARIA_LABEL: &str = "Fight end (mm:ss)";

/// Per-instance `"P2: "` / `"I1: "` prefix derived from the current phase list. Empty map
/// when no user-added phases exist. Used both for label-strip packing (so a prefixed
/// label's width is measured correctly) and for rendering.
pub fn phase_prefix_by_id(
    instances: &[BossAbilityInstance],
    phases: &[Phase],
) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if phases.is_empty() {
        return m;
    }
    for inst in instances {
        if let Some(label) = phase_label_for(inst.effect_time, phases) {
            m.insert(inst.id.clone(), format!("{}: ", label.prefix()));
        }
    }
    m
}

/// The name a placement's label shows, without the phase prefix: its own label when it
/// has one, else the type's name as `mode` displays it; a multi-hit series gets
/// `" x{hits}"` appended, so the whole series reads as one label.
pub fn marker_base_name(
    inst: &BossAbilityInstance,
    ty: &BossAbilityType,
    mode: AliasDisplay,
) -> String {
    let name = labelled_name(inst.label.as_deref(), &ty.name, ty.alias.as_deref(), mode);
    match hit_count(inst) {
        1 => name,
        n => format!("{name} x{n}"),
    }
}

/// Horizontal offset in seconds from the placement of each hit after the first (empty
/// for a plain placement): where the series' extra pins go.
pub fn extra_hit_offsets(inst: &BossAbilityInstance) -> Vec<f64> {
    match &inst.series {
        Some(series) => (1..series.hits.len())
            .map(|i| hit_offset(series, i))
            .collect(),
        None => Vec::new(),
    }
}

/// The leader from a marker's label down to an extra hit's pin `dx_px` right of the
/// marker, in the same coordinates as [`MarkerLayout::leader`]. `None` when the strip
/// leaves no room for a leader.
pub fn hit_leader(layout: &MarkerLayout, dx_px: f64) -> Option<LeaderGeometry> {
    let svg_top = layout.label_top + LABEL_HEIGHT;
    let svg_height = layout.pin_top - svg_top;
    if svg_height <= 0.0 {
        return None;
    }
    let svg_left = layout.label_dx.min(dx_px) - 1.0;
    Some(LeaderGeometry {
        svg_left,
        svg_top,
        svg_width: (layout.label_dx - dx_px).abs() + 2.0,
        svg_height,
        label_x: layout.label_dx - svg_left,
        pin_x: dx_px - svg_left,
    })
}

/// One line per hit of a series (`"Hit 2 @ 0:12"`, with the hit's own label when it has
/// one), for the marker tooltip. Empty for a plain placement.
pub fn series_hit_lines(inst: &BossAbilityInstance) -> Vec<String> {
    if inst.series.is_none() {
        return Vec::new();
    }
    hits_of(inst)
        .iter()
        .enumerate()
        .map(|(i, hit)| {
            let at = seconds_to_timecode(hit.effect_time);
            match hit.label.as_deref().filter(|l| !l.is_empty()) {
                Some(label) => format!("Hit {} @ {at}: {label}", i + 1),
                None => format!("Hit {} @ {at}", i + 1),
            }
        })
        .collect()
}

/// The effect times of every hit of the placement that owns `selected_id` (a placement id
/// or the id of one of its later hits), so the canvas can highlight all its boss lines.
/// Empty when nothing matches.
pub fn selected_hit_times(instances: &[BossAbilityInstance], selected_id: &str) -> Vec<f64> {
    find_hit(instances, selected_id)
        .map(|r| hits_of(r.instance).iter().map(|h| h.effect_time).collect())
        .unwrap_or_default()
}

/// Greedy row-packing for the label strip. Recompute whenever the instances, their
/// type names, the zoom, or the lane width changes. Lane width is fed in so labels
/// near the boundaries get the same horizontal clamp the marker applies: otherwise
/// the packer would predict overlaps from un-clamped positions and a clamped
/// end-label could collide with its in-row neighbour. Instances with an unknown type
/// are skipped. The packer positions by `effect_time * px_per_sec` from the track's
/// left edge; shifting by `start_sec` lines labels up when a Pre-pull section moves
/// that edge left of the pull. Names are measured as `mode` displays them.
pub fn pack_boss_labels(
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
    prefixes: &HashMap<String, String>,
    px_per_sec: f64,
    start_sec: f64,
    lane_width_px: f64,
    mode: AliasDisplay,
) -> PackResult {
    let type_map: HashMap<&str, &BossAbilityType> =
        types.iter().map(|t| (t.id.as_str(), t)).collect();
    let items: Vec<PackInput> = instances
        .iter()
        .filter_map(|inst| {
            let t = type_map.get(inst.type_id.as_str())?;
            let prefix = prefixes.get(&inst.id).map_or("", String::as_str);
            Some(PackInput {
                id: inst.id.clone(),
                effect_time: inst.effect_time - start_sec,
                name: format!("{prefix}{}", marker_base_name(inst, t, mode)),
            })
        })
        .collect();
    pack_label_rows(&items, px_per_sec, Some(lane_width_px))
}

/// The instances the label strip lays out: those inside the focused `range`
/// (`None` = the whole fight) and, with `hide_tank_busters`, only those whose
/// type is not a tank buster. The range is half-open, so a hit on the next
/// phase's start belongs to that phase; only a range ending at `fight_end_sec`
/// includes its end.
pub fn lane_instances(
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
    range: Option<(f64, f64)>,
    fight_end_sec: f64,
    hide_tank_busters: bool,
) -> Vec<BossAbilityInstance> {
    let busters = if hide_tank_busters {
        tank_buster_type_ids(types)
    } else {
        HashSet::new()
    };
    instances
        .iter()
        .filter(|i| {
            range.is_none_or(|(s, e)| {
                i.effect_time >= s
                    && (i.effect_time < e || (e >= fight_end_sec && i.effect_time <= e))
            })
        })
        .filter(|i| !busters.contains(&i.type_id))
        .cloned()
        .collect()
}

/// Drops the damage marks whose every boss hit is a tank buster, except lethal
/// ones (a lethal hit is never hidden).
pub fn without_tank_buster_marks(
    marks: &[DamageMark],
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
) -> Vec<DamageMark> {
    let busters = tank_buster_type_ids(types);
    let mut buster_times = HashSet::new();
    let mut other_times = HashSet::new();
    for inst in flat_hits(instances).iter() {
        let times = if busters.contains(&inst.type_id) {
            &mut buster_times
        } else {
            &mut other_times
        };
        times.insert(inst.effect_time.to_bits());
    }
    marks
        .iter()
        .filter(|m| {
            let key = m.effect_time.to_bits();
            m.lethal || !buster_times.contains(&key) || other_times.contains(&key)
        })
        .cloned()
        .collect()
}

/// `(strip_height, content_height)` for a packed row count.
pub fn content_height(row_count: usize) -> (f64, f64) {
    let strip = boss_lane_strip_height(row_count);
    (strip, strip + BOSS_TRACK_HEIGHT)
}

/// Room kept above the topmost visible label when the lane is pinned.
pub const PINNED_LABEL_PAD: f64 = 4.0;

/// How far the boss lane scrolls before it pins: the empty strip space above the topmost
/// label on screen (`visible_rows` = its row; `None` = no label on screen, so the whole
/// strip scrolls away and only the pin track stays). `full_height` pins it right away.
pub fn pinned_cutoff(strip_height: f64, visible_rows: Option<usize>, full_height: bool) -> f64 {
    if full_height {
        return 0.0;
    }
    let Some(row) = visible_rows else {
        return strip_height;
    };
    let label_top = strip_height
        - STRIP_BOTTOM_PADDING
        - LABEL_HEIGHT
        - row as f64 * (LABEL_HEIGHT + LABEL_ROW_GAP);
    (label_top - PINNED_LABEL_PAD).max(0.0)
}

/// Downward shift that keeps the pinned lane in place once the content has scrolled
/// `scroll_y` (>= 0) past `cutoff`.
pub fn pinned_offset(scroll_y: f64, cutoff: f64) -> f64 {
    (scroll_y - cutoff).max(0.0)
}

/// The lane is inert (no hover ghost, no clicks) until a boss ability type exists.
pub fn is_inert(type_count: usize) -> bool {
    type_count == 0
}

/// The Pre-pull section is mit-only: the boss cannot act before the pull, so the
/// boss lane shows no ghost there (`None`).
pub fn hover_sec(snapped_sec: f64) -> Option<f64> {
    (snapped_sec >= 0.0).then_some(snapped_sec)
}

/// Same rule for clicks (only clicks landing on the lane track itself count: markers
/// and the open picker have a different target). `Some(sec)` => open the placement
/// picker at `sec` and deselect the instance.
pub fn track_click_sec(snapped_sec: f64) -> Option<f64> {
    (snapped_sec >= 0.0).then_some(snapped_sec)
}

/// Ghost width: `px_per_sec` floored at 2.
pub fn hover_ghost_width_px(px_per_sec: f64) -> f64 {
    px_per_sec.max(2.0)
}

/// Lethality is computed against the aggregate damage at this marker's effect_time:
/// simultaneous hits sum, so two markers at the same time share a lethal verdict when
/// their combined damage tips any player over.
pub fn is_lethal(damage_by_time: &DamageByTime, effect_time: f64) -> bool {
    damage_by_time.get(effect_time).is_some_and(|results| {
        results
            .iter()
            .flatten()
            .any(|r| r.damage_taken_to_hp >= r.max_hp)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaderGeometry {
    pub svg_left: f64,
    pub svg_top: f64,
    pub svg_width: f64,
    pub svg_height: f64,
    /// Line start (label end) x inside the svg; y1 = 0.
    pub label_x: f64,
    /// Line end (pin) x inside the svg; y2 = `svg_height`.
    pub pin_x: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkerLayout {
    /// `"{prefix}{type name}"`.
    pub display_name: String,
    /// Marker (and pin) x: the true effect_time position.
    pub left_px: f64,
    pub label_top: f64,
    /// Label's horizontal shift from the marker (it stays inside the lane).
    pub label_dx: f64,
    /// `None` when `leader_height <= 0`.
    pub leader: Option<LeaderGeometry>,
    pub pin_top: f64,
    pub pin_height: f64,
}

/// Labels anchor to the bottom of the strip so that when the strip is taller than its
/// packed rows (`MIN_BOSS_LABEL_STRIP_HEIGHT` floor), the empty space sits above the
/// labels and they stay glued to the pins. Pin sits at the true effect_time; the
/// label can shift horizontally to stay inside the lane, so the connecting leader
/// slants.
pub fn marker_layout(
    effect_time: f64,
    display_name: &str,
    row_index: usize,
    strip_height: f64,
    start_sec: f64,
    px_per_sec: f64,
    lane_width_px: f64,
) -> MarkerLayout {
    let label_top = strip_height
        - STRIP_BOTTOM_PADDING
        - LABEL_HEIGHT
        - row_index as f64 * (LABEL_HEIGHT + LABEL_ROW_GAP);
    let label_bottom = label_top + LABEL_HEIGHT;
    // Leader line spans from label bottom down to pin top (= strip_height).
    let leader_top = label_bottom;
    let leader_height = strip_height - label_bottom;

    let natural_center = (effect_time - start_sec) * px_per_sec;
    let visible_width = estimate_label_width(display_name).min(MAX_LABEL_WIDTH_PX);
    let label_center = clamp_label_center(natural_center, visible_width, Some(lane_width_px));
    let label_dx = label_center - natural_center;
    // SVG bounding box for the leader: covers both endpoints with 1px stroke pad.
    let leader_svg_left = label_dx.min(0.0) - 1.0;
    let leader_svg_width = label_dx.abs() + 2.0;

    MarkerLayout {
        display_name: display_name.to_string(),
        left_px: natural_center,
        label_top,
        label_dx,
        leader: (leader_height > 0.0).then_some(LeaderGeometry {
            svg_left: leader_svg_left,
            svg_top: leader_top,
            svg_width: leader_svg_width,
            svg_height: leader_height,
            label_x: label_dx - leader_svg_left,
            pin_x: -leader_svg_left,
        }),
        pin_top: strip_height,
        pin_height: BOSS_PIN_HEIGHT,
    }
}

/// Marker tooltip: `"{name} @ {m:ss}\n{damage }{damage_type} · {target_pattern}"`
/// plus warning lines for unset targets / lethal. `ty` is the instance's effective
/// type (see [`effective_type`]).
pub fn marker_title(
    display_name: &str,
    effect_time: f64,
    ty: &BossAbilityType,
    targets_unset: bool,
    lethal: bool,
) -> String {
    let damage = if ty.base_damage > 0.0 {
        format!("{} ", to_locale_string(ty.base_damage))
    } else {
        String::new()
    };
    let tank_buster = tank_buster_summary(ty)
        .or_else(|| hit_series(ty).map(|(hits, _)| format!("{hits} hits")))
        .map_or(String::new(), |s| format!("\n{s}"));
    format!(
        "{display_name} @ {}\n{damage}{} · {}{tank_buster}{}{}",
        seconds_to_timecode(effect_time),
        ty.damage_type.as_str(),
        ty.target_pattern.as_str(),
        if targets_unset {
            "\n⚠ no target picked — pick in the panel"
        } else {
            ""
        },
        if lethal {
            "\n⚠ lethal to at least one player"
        } else {
            ""
        }
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerTargetState {
    pub needs_target: bool,
    /// Needs a target and the selection is incomplete. The unset-target state wins the
    /// text/bg outright (yellow bg + dark text), so the type colour is suppressed
    /// there; otherwise it's painted (composing with the lethal red border and the
    /// selected blue halo).
    pub targets_unset: bool,
}

pub fn marker_target_state(inst: &BossAbilityInstance, ty: &BossAbilityType) -> MarkerTargetState {
    let t = targeting_for_boss(inst, &effective_type(inst, ty));
    let needs_target = t.max_count > 0;
    MarkerTargetState {
        needs_target,
        targets_unset: needs_target && !t.is_complete,
    }
}

/// Wrapping is purely visual: strip any newlines from typing or paste.
pub fn strip_newlines(s: &str) -> String {
    s.replace('\n', "")
}

/// Boss-name draft commit (on blur / Enter): a blank draft falls back to
/// [`BOSS_NAME_FALLBACK`]; `Some(next)` => `set_boss_name(next)` (only when it
/// differs from the stored name, so a rename is one undo step). Note a non-blank
/// draft is not trimmed.
pub fn commit_boss_name(draft: &str, current: &str) -> Option<String> {
    let next = if crate::util::trim_whitespace(draft).is_empty() {
        BOSS_NAME_FALLBACK
    } else {
        draft
    };
    (next != current).then(|| next.to_string())
}

/// Start field validity: `n <= 0 && n >= -MAX_PRE_PULL_SEC`.
pub fn start_is_valid(n: f64) -> bool {
    (-MAX_PRE_PULL_SEC..=0.0).contains(&n)
}

/// Start field commit: `Err(())` (the field is painted invalid and the draft
/// reverted) when out of range, else `Ok(duration)` for
/// `set_pre_pull_duration(duration)` (`-n`).
#[allow(clippy::result_unit_err)]
pub fn start_commit(n: f64) -> Result<f64, ()> {
    if n > 0.0 || n < -MAX_PRE_PULL_SEC {
        Err(())
    } else {
        Ok(-n)
    }
}

/// Start field tooltip: `"-0:30 to 0:00 — a negative Start adds a pre-pull section"`.
pub fn start_title() -> String {
    format!(
        "{} to 0:00 — a negative Start adds a pre-pull section",
        seconds_to_timecode(-MAX_PRE_PULL_SEC)
    )
}

/// End field validity: `n >= 1 && n <= MAX_FIGHT_DURATION_SEC` (commit =
/// `set_fight_duration(n)`).
pub fn end_is_valid(n: f64) -> bool {
    (1.0..=MAX_FIGHT_DURATION_SEC).contains(&n)
}

/// End field tooltip: `"Max 30:00"`.
pub fn end_title() -> String {
    format!("Max {}", seconds_to_timecode(MAX_FIGHT_DURATION_SEC))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{DamageType, TargetPattern};

    fn inst(id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.into(),
            type_id: "t".into(),
            effect_time: t,
            ..BossAbilityInstance::default()
        }
    }

    fn ty(name: &str) -> BossAbilityType {
        BossAbilityType {
            id: "t".into(),
            name: name.into(),
            base_damage: 80_000.0,
            damage_type: DamageType::Physical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    #[test]
    fn prefixes_follow_phase_ordinals() {
        let phases = [
            Phase {
                id: "p1".into(),
                start_time: 0.0,
                name: "A".into(),
                kind: Default::default(),
            },
            Phase {
                id: "p2".into(),
                start_time: 60.0,
                name: "B".into(),
                kind: Default::default(),
            },
        ];
        let m = phase_prefix_by_id(&[inst("a", 10.0), inst("b", 90.0)], &phases);
        assert_eq!(m.get("a").map(String::as_str), Some("P1: "));
        assert_eq!(m.get("b").map(String::as_str), Some("P2: "));
        assert!(phase_prefix_by_id(&[inst("a", 10.0)], &[]).is_empty());
    }

    #[test]
    fn packing_measures_the_prefixed_label_and_skips_unknown_types() {
        let prefixes = HashMap::from([("a".to_string(), "P1: ".to_string())]);
        let mut orphan = inst("z", 5.0);
        orphan.type_id = "missing".into();
        let r = pack_boss_labels(
            &[inst("a", 10.0), inst("b", 11.0), orphan],
            &[ty("Cleave")],
            &prefixes,
            10.0,
            0.0,
            6000.0,
            AliasDisplay::Official,
        );
        assert_eq!(r.row_count, 2); // a and b collide at 10 px/s
        assert!(!r.row_by_instance_id.contains_key("z"));
        assert_eq!(
            content_height(2),
            (boss_lane_strip_height(2), boss_lane_strip_height(2) + 64.0)
        );
    }

    #[test]
    fn prefixes_label_an_intermission_i1_and_the_next_phase_p2() {
        let mut phases = vec![
            Phase {
                id: "p1".into(),
                start_time: 0.0,
                name: "A".into(),
                kind: Default::default(),
            },
            Phase {
                id: "p2".into(),
                start_time: 60.0,
                name: "B".into(),
                kind: crate::domain::types::PhaseKind::Intermission,
            },
            Phase {
                id: "p3".into(),
                start_time: 120.0,
                name: "C".into(),
                kind: Default::default(),
            },
        ];
        let m = phase_prefix_by_id(
            &[inst("a", 10.0), inst("b", 90.0), inst("c", 130.0)],
            &phases,
        );
        assert_eq!(m.get("a").map(String::as_str), Some("P1: "));
        assert_eq!(m.get("b").map(String::as_str), Some("I1: "));
        assert_eq!(m.get("c").map(String::as_str), Some("P2: "));
        phases.clear();
        assert!(phase_prefix_by_id(&[inst("a", 10.0)], &phases).is_empty());
    }

    #[test]
    fn packing_measures_the_displayed_alias() {
        // A long official name collides with its neighbour; the short alias does not.
        let mut long = ty("An Extremely Long Official Ability Name");
        long.alias = Some("Short".into());
        let pack = |mode| {
            pack_boss_labels(
                &[inst("a", 10.0), inst("b", 20.0)],
                &[long.clone()],
                &HashMap::new(),
                10.0,
                0.0,
                6000.0,
                mode,
            )
            .row_count
        };
        assert_eq!(pack(AliasDisplay::Official), 2);
        assert_eq!(pack(AliasDisplay::Alias), 1);
    }

    #[test]
    fn a_multi_hit_ability_says_how_many_hits() {
        let mut t = ty("Cleave");
        t.multi_hit = Some(crate::domain::types::MultiHit {
            hits: 3,
            hit_spacing_sec: 2.0,
        });
        assert_eq!(
            marker_title("Cleave", 5.0, &t, false, false),
            "Cleave @ 0:05\n80,000 physical · raidwide\n3 hits"
        );
    }

    #[test]
    fn marker_layout_clamps_the_label_and_slants_the_leader() {
        // t=1 at 10 px/s: natural centre 10; "X" is 21px wide so the label shifts
        // right by 0.5 to stay inside the lane.
        let l = marker_layout(1.0, "X", 0, 64.0, 0.0, 10.0, 1000.0);
        assert_eq!(l.left_px, 10.0);
        assert_eq!(l.label_top, 64.0 - 4.0 - 18.0);
        assert_eq!(l.label_dx, 0.5);
        let leader = l.leader.expect("leader");
        assert_eq!(leader.svg_top, 60.0);
        assert_eq!(leader.svg_height, 4.0);
        assert_eq!(leader.svg_left, -1.0);
        assert_eq!(leader.svg_width, 2.5);
        assert_eq!(leader.label_x, 1.5);
        assert_eq!(leader.pin_x, 1.0);
        assert_eq!((l.pin_top, l.pin_height), (64.0, 56.0));
        // A second row sits one label + gap higher and has a taller leader.
        let l2 = marker_layout(50.0, "X", 1, 64.0, 0.0, 10.0, 1000.0);
        assert_eq!(l2.label_top, 42.0 - 22.0);
        assert_eq!(l2.label_dx, 0.0);
        assert_eq!(l2.leader.map(|g| g.svg_height), Some(26.0));
        // Pre-pull: a negative start shifts the marker right.
        assert_eq!(
            marker_layout(0.0, "X", 0, 64.0, -15.0, 10.0, 1000.0).left_px,
            150.0
        );
    }

    #[test]
    fn titles() {
        assert_eq!(
            marker_title("P1: Cleave", 150.0, &ty("Cleave"), false, false),
            "P1: Cleave @ 2:30\n80,000 physical · raidwide"
        );
        let mut t = ty("Cleave");
        t.base_damage = 0.0;
        assert_eq!(
            marker_title("Cleave", 5.0, &t, true, true),
            "Cleave @ 0:05\nphysical · raidwide\n⚠ no target picked — pick in the panel\n⚠ lethal to at least one player"
        );
        assert_eq!(
            start_title(),
            "-0:30 to 0:00 — a negative Start adds a pre-pull section"
        );
        assert_eq!(end_title(), "Max 30:00");
    }

    #[test]
    fn pinned_cutoff_keeps_the_topmost_visible_label() {
        let strip = boss_lane_strip_height(4); // 4 + 4*18 + 3*4 = 88
        assert_eq!(strip, 88.0);
        // No label on screen: the whole strip scrolls away.
        assert_eq!(pinned_cutoff(strip, None, false), strip);
        // Row 0 sits at 88 - 4 - 18 = 66; keep 4px above it.
        assert_eq!(pinned_cutoff(strip, Some(0), false), 62.0);
        // The top row of a full strip leaves nothing to scroll away.
        assert_eq!(pinned_cutoff(strip, Some(2), false), 18.0);
        assert_eq!(pinned_cutoff(strip, Some(3), false), 0.0);
        // Full height pins at once, whatever is visible.
        assert_eq!(pinned_cutoff(strip, Some(0), true), 0.0);
        assert_eq!(pinned_cutoff(strip, None, true), 0.0);
    }

    #[test]
    fn pinned_offset_starts_once_the_cutoff_has_scrolled_away() {
        assert_eq!(pinned_offset(0.0, 40.0), 0.0);
        assert_eq!(pinned_offset(30.0, 40.0), 0.0);
        assert_eq!(pinned_offset(40.0, 40.0), 0.0);
        assert_eq!(pinned_offset(250.0, 40.0), 210.0);
        assert_eq!(pinned_offset(250.0, 0.0), 250.0);
    }

    #[test]
    fn hover_and_click_ignore_the_pre_pull_section() {
        assert_eq!(hover_sec(-1.0), None);
        assert_eq!(hover_sec(0.0), Some(0.0));
        assert_eq!(track_click_sec(-5.0), None);
        assert_eq!(track_click_sec(12.0), Some(12.0));
        assert_eq!(hover_ghost_width_px(1.0), 2.0);
        assert_eq!(hover_ghost_width_px(12.0), 12.0);
        assert!(is_inert(0) && !is_inert(1));
    }

    #[test]
    fn boss_name_commit_and_field_validators() {
        assert_eq!(commit_boss_name("  ", "Old"), Some("Boss Name".into()));
        assert_eq!(commit_boss_name("Boss Name", "Boss Name"), None);
        assert_eq!(commit_boss_name("Twin ", "Twin"), Some("Twin ".into()));
        assert_eq!(strip_newlines("a\nb\n"), "ab");
        assert!(start_is_valid(0.0) && start_is_valid(-30.0));
        assert!(!start_is_valid(1.0) && !start_is_valid(-31.0));
        assert_eq!(start_commit(-15.0), Ok(15.0));
        assert_eq!(start_commit(5.0), Err(()));
        assert_eq!(start_commit(-31.0), Err(()));
        assert!(end_is_valid(1.0) && end_is_valid(1800.0));
        assert!(!end_is_valid(0.0) && !end_is_valid(1801.0));
    }

    #[test]
    fn marker_target_state_for_raidwide_and_targeted() {
        let raid = marker_target_state(&inst("a", 1.0), &ty("Cleave"));
        assert_eq!(
            raid,
            MarkerTargetState {
                needs_target: false,
                targets_unset: false
            }
        );
        let mut targeted = ty("Buster");
        targeted.target_pattern = TargetPattern::Targeted;
        let s = marker_target_state(&inst("a", 1.0), &targeted);
        assert!(s.needs_target && s.targets_unset);
    }

    #[test]
    fn lethal_flag_reads_the_aggregate_damage_at_the_time() {
        assert!(!is_lethal(&DamageByTime::default(), 10.0));
    }

    fn buster_type() -> BossAbilityType {
        BossAbilityType {
            id: "tb".into(),
            tank_buster: Some(crate::domain::types::TankBuster::DEFAULT),
            target_pattern: TargetPattern::Targeted,
            ..ty("Buster")
        }
    }

    fn typed(id: &str, type_id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            type_id: type_id.into(),
            ..inst(id, t)
        }
    }

    fn mark(t: f64, lethal: bool) -> DamageMark {
        DamageMark {
            id: format!("t-{t}"),
            effect_time: t,
            damage: 1.0,
            hp_after: 1.0,
            hp_before: 2.0,
            shields_after: 0.0,
            max_hp: 2.0,
            lethal,
            no_full_heal: false,
        }
    }

    #[test]
    fn lane_instances_keep_only_the_focused_range() {
        let types = [ty("A")];
        let all = [inst("a", 5.0), inst("b", 20.0), inst("c", 45.0)];
        let ids = |r| -> Vec<String> {
            lane_instances(&all, &types, r, 45.0, false)
                .into_iter()
                .map(|i| i.id)
                .collect()
        };
        assert_eq!(ids(None), ["a", "b", "c"]);
        assert_eq!(ids(Some((10.0, 40.0))), ["b"]);
        assert_eq!(ids(Some((5.0, 45.0))), ["a", "b", "c"]);
        // A hit on the next phase's start is not part of this phase.
        assert_eq!(ids(Some((5.0, 20.0))), ["a"]);
    }

    #[test]
    fn lane_instances_drop_tank_busters_when_hidden() {
        let types = [ty("A"), buster_type()];
        let all = [typed("a", "t", 5.0), typed("b", "tb", 8.0)];
        assert_eq!(lane_instances(&all, &types, None, 0.0, false).len(), 2);
        let shown = lane_instances(&all, &types, None, 0.0, true);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].id, "a");
    }

    #[test]
    fn hidden_range_instances_do_not_inflate_the_packed_rows() {
        let types = [ty("A very long ability name")];
        let all: Vec<_> = (0..6)
            .map(|i| inst(&format!("i{i}"), f64::from(i)))
            .collect();
        let pack = |list: &[BossAbilityInstance]| {
            pack_boss_labels(
                list,
                &types,
                &HashMap::new(),
                10.0,
                0.0,
                600.0,
                AliasDisplay::Official,
            )
            .row_count
        };
        let focused = lane_instances(&all, &types, Some((0.0, 0.0)), 0.0, false);
        assert_eq!(focused.len(), 1);
        assert!(pack(&focused) < pack(&all));
    }

    #[test]
    fn tank_buster_only_seconds_lose_their_marks_unless_lethal() {
        let types = [ty("A"), buster_type()];
        let all = [
            typed("a", "tb", 10.0),
            typed("b", "tb", 20.0),
            typed("c", "t", 20.0),
            typed("d", "tb", 30.0),
            typed("e", "t", 40.0),
        ];
        let marks = [
            mark(10.0, false),
            mark(20.0, false),
            mark(30.0, true),
            mark(40.0, false),
        ];
        let kept: Vec<f64> = without_tank_buster_marks(&marks, &all, &types)
            .iter()
            .map(|m| m.effect_time)
            .collect();
        // 10 is buster-only (hidden), 20 is shared, 30 is a lethal buster, 40 is no buster.
        assert_eq!(kept, [20.0, 30.0, 40.0]);
    }

    fn series_inst(id: &str, t: f64, hits: u8) -> BossAbilityInstance {
        use crate::domain::types::{HitSeries, SeriesHit};
        let mut i = inst(id, t);
        i.series = Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: (0..hits)
                .map(|n| SeriesHit {
                    id: if n == 0 {
                        id.to_string()
                    } else {
                        format!("{id}-{n}")
                    },
                    ..Default::default()
                })
                .collect(),
        });
        i
    }

    #[test]
    fn a_series_is_one_label_with_its_hit_count() {
        let c = ty("Fell Forces");
        let series = series_inst("a", 10.0, 3);
        assert_eq!(
            marker_base_name(&series, &c, AliasDisplay::Official),
            "Fell Forces x3"
        );
        let mut plain = inst("b", 10.0);
        assert_eq!(
            marker_base_name(&plain, &c, AliasDisplay::Official),
            "Fell Forces"
        );
        plain.label = Some(" Soak ".into());
        assert_eq!(marker_base_name(&plain, &c, AliasDisplay::Official), "Soak");
        let r = pack_boss_labels(
            &[series],
            &[c],
            &HashMap::new(),
            10.0,
            0.0,
            6000.0,
            AliasDisplay::Official,
        );
        assert_eq!(r.row_by_instance_id.len(), 1);
    }

    #[test]
    fn a_series_exposes_its_extra_hits_and_tooltip_lines() {
        let series = series_inst("a", 10.0, 3);
        assert_eq!(extra_hit_offsets(&series), vec![3.0, 6.0]);
        assert!(extra_hit_offsets(&inst("b", 1.0)).is_empty());
        let lines = series_hit_lines(&series);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "Hit 2 @ 0:13");
        assert!(series_hit_lines(&inst("b", 1.0)).is_empty());
    }

    #[test]
    fn the_selected_series_reports_all_its_hit_times() {
        let series = series_inst("a", 10.0, 3);
        assert_eq!(
            selected_hit_times(std::slice::from_ref(&series), "a"),
            vec![10.0, 13.0, 16.0]
        );
        let later = series.series.as_ref().unwrap().hits[1].id.clone();
        assert_eq!(
            selected_hit_times(std::slice::from_ref(&series), &later).len(),
            3
        );
        assert!(selected_hit_times(&[series], "nope").is_empty());
    }

    #[test]
    fn an_extra_hit_leader_runs_from_the_label_to_the_hit_pin() {
        let l = marker_layout(10.0, "Cleave x3", 0, 60.0, 0.0, 10.0, 6000.0);
        let g = hit_leader(&l, 30.0).expect("room for a leader");
        assert_eq!(g.svg_top, l.label_top + LABEL_HEIGHT);
        assert_eq!(g.svg_height, l.pin_top - g.svg_top);
        assert_eq!(g.pin_x - g.label_x, 30.0 - l.label_dx);
    }
}
