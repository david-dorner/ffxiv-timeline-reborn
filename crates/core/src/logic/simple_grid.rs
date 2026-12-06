//! Pure computations behind the Simple Timeline View grid.
//!
//! | Function | What |
//! |---|---|
//! | [`sort_rows`] | row order: effect_time asc, source-index tiebreak |
//! | [`build_chip_layout`] | per-slot per-row chips + greedy sub-column colouring |
//! | [`compute_child_placement`] | re-anchor targets of a selected gated child |
//! | [`reanchor_updates`] / [`remove_child_plan`] | re-anchor / remove via restack |
//! | [`build_render_items`] | phase headers interleaved with hit rows, `P2: ` / `I1: ` prefix |
//! | [`cell_layout`] | one slot cell: chips, gaps, placement slot |
//! | [`row_is_mitigation_free`] | the mitigation-free row marker |
//! | [`commit_effect_time`] / [`effect_time_is_valid`] | Time cell validate / commit clamp |
//! | [`phase_head_text`], consts | strings / column count |
//!
//! Not extracted (view-only): the scroll-into-view + flash effect on boss
//! selection, styling, the toolbar sliders (their state lives in
//! `logic::view_state`).

use std::collections::{HashMap, HashSet};

use super::damage_chip::slot_label;
use super::mit_bar::{bar_icon_candidates, bar_name};
use super::mit_display::{cooldown_receiver, modifier_show, ModifierShow, Receiver};
use super::simple_grid_empty_row::{is_row_mitigation_free, ChipPresence};
use super::simple_grid_placement::{
    legal_child_anchor_rows, restack_gated_children, AnchorRow, ChildAnchorParams, EffectTimeEntry,
};
use super::simple_grid_projection::{project_instances_to_hits, ProjectionInput};
use super::timeline_constants::seconds_to_timecode;
use crate::data::mit_library::get_mit_by_id;
use crate::domain::barrier_size::{elapsed_scale_step, resolved_barrier};
use crate::domain::cast_resolution::WindowEndCause;
use crate::domain::effects::{effects_end, EffectSpan, SpanEnd};
use crate::domain::evaluate_timeline::ResolvedMits;
use crate::domain::hit_series::{series_shape, SeriesShape};
use crate::domain::mit_windows::{resolved_presence_seconds, InstanceWindow};
use crate::domain::phases::{phase_labels, phase_ordinal_for};
use crate::domain::placement::{child_zone, parent_window_for_child, ParentWindow};
use crate::domain::types::{
    effective_type, BossAbilityInstance, BossAbilityType, JobOrUnset, MitAffects,
    MitigationInstance, MitigationType, Phase, PlayerSlot,
};
use crate::util::format_number;

/// Fixed leading columns: Time, Ability, Type, Damage.
pub const FIXED_COLUMN_COUNT: usize = 4;
/// Text of the grid when there are no boss abilities.
pub const NO_BOSS_ABILITIES_TEXT: &str = "No boss abilities yet.";
/// Text of the grid when no timeline is loaded.
pub const NO_TIMELINE_TEXT: &str = "No timeline loaded.";
/// Placement-slot / chip-x tooltips.
pub const PLACEMENT_SLOT_TITLE: &str = "Move child here";
pub const REMOVE_CHILD_TITLE: &str = "Remove this child";

/// Hits toggle: `(every hit has a row, label)`.
pub const HITS_OPTIONS: [(bool, &str); 2] = [(false, "First"), (true, "All")];

/// Total table columns excluding the filler: `FIXED_COLUMN_COUNT + displayed slots`.
pub fn total_columns(displayed_slot_count: usize) -> usize {
    FIXED_COLUMN_COUNT + displayed_slot_count
}

/// The player a tank's single-target cooldown is cast on, when that is someone else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipReceiver {
    pub slot_id: String,
    pub job: JobOrUnset,
    /// The slot's label (`name_label`, else the job), for tooltips and text.
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChipInfo {
    /// The chip's own instance: selected on click (a gated child selecting itself
    /// opens its placement slots).
    pub instance_id: String,
    /// The name of the form the cast resolved to, else the entry's.
    pub name: String,
    /// The name plus [`cast_note`]: the chip's tooltip.
    pub title: String,
    /// Icon names to try, best first (`mit_bar::bar_icon_candidates`); the last
    /// one is the entry's own and always has an image.
    pub icon_candidates: Vec<String>,
    /// Home cell (First covered hit) vs a read-only Coverage marker at a later hit.
    pub is_home: bool,
    /// Gated child (auto-spawned with a parent); visually marked with a dashed outline.
    pub is_gated: bool,
    /// Who the cast is on, for a tank's cooldown cast on someone else (on every row the
    /// cooldown is listed).
    pub receiver: Option<ChipReceiver>,
    /// A tank's single-target cooldown with no target picked yet (Home chips only).
    pub receiver_unset: bool,
    /// Seconds between the cast and the first hit it covers, when that is longer than
    /// the lead threshold (Home chips of casts that are not gated only).
    pub lead_sec: Option<f64>,
    /// Rising Rhythm stacks of a barrier sized by the time since its parent
    /// (Improvised Finish), on Home chips.
    pub stacks: Option<u8>,
    /// Modifier casts this cast used (Zoe, Recitation, Emergency Tactics), drawn as
    /// badges on its Home chip; the modifiers have no chips of their own.
    pub modifiers: Vec<ChipModifier>,
}

/// A modifier cast shown as a badge on the Home chip of the cast that used it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipModifier {
    /// The modifier's own instance: selected when the badge is clicked.
    pub instance_id: String,
    /// Icon names to try, best first, as for [`ChipInfo::icon_candidates`].
    pub icon_candidates: Vec<String>,
    pub name: String,
}

/// Title suffix of a modifier cast that nothing used.
pub const UNUSED_MODIFIER_NOTE: &str = " (not used by a cast)";

/// The receiver of a tank's cooldown as a chip carries it: `(receiver, unset)`.
pub fn chip_receiver(
    inst: &MitigationInstance,
    ty: &MitigationType,
    roster: &[PlayerSlot],
) -> (Option<ChipReceiver>, bool) {
    match cooldown_receiver(inst, ty, roster) {
        Receiver::None => (None, false),
        Receiver::Unset => (None, true),
        Receiver::Slot(slot) => (
            Some(ChipReceiver {
                slot_id: slot.id.clone(),
                job: slot.job,
                label: slot_label(slot),
            }),
            false,
        ),
    }
}

/// The lead of a cast: how far its time lies before the hit it first covers, only when
/// that is strictly longer than `threshold_sec`.
pub fn lead_seconds(cast_time: f64, first_hit_time: f64, threshold_sec: f64) -> Option<f64> {
    let lead = first_hit_time - cast_time;
    (lead > threshold_sec).then_some(lead)
}

/// What a cast's name is followed by where it is listed as text: ` (until m:ss)` when
/// its early end cut the window, and ` (n slots)` when it is limited to some slots.
/// Empty for a cast with neither.
pub fn cast_note(
    inst: &MitigationInstance,
    ty: &MitigationType,
    window: Option<&InstanceWindow>,
) -> String {
    let mut note = String::new();
    if let Some(w) = window.filter(|w| w.cause == WindowEndCause::Override) {
        note.push_str(&format!(" (until {})", seconds_to_timecode(w.end)));
    }
    let limited = ty.affects == MitAffects::Party || ty.spreads_pool.is_some();
    if let (true, Some(ids)) = (limited, inst.only_slot_ids.as_ref()) {
        let mut unique: Vec<&String> = ids.iter().collect();
        unique.sort();
        unique.dedup();
        match unique.len() {
            0 => {}
            1 => note.push_str(" (1 slot)"),
            n => note.push_str(&format!(" ({n} slots)")),
        }
    }
    note
}

/// Rows in display order: effect_time asc, tiebroken by index in the source array.
/// Returns indices into `boss_instances`.
pub fn sort_rows(boss_instances: &[BossAbilityInstance]) -> Vec<usize> {
    sort_rows_by(boss_instances, |_| false)
}

/// [`sort_rows`] with a tank buster placed before the other hits of the same second,
/// so a tank's personal cooldown is first applied to the buster. `types` are the
/// timeline's ability types; a hit's own overrides count.
pub fn sort_rows_tank_buster_first(
    boss_instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
) -> Vec<usize> {
    sort_rows_by(boss_instances, |inst| {
        types
            .iter()
            .find(|t| t.id == inst.type_id)
            .is_some_and(|declared| effective_type(inst, declared).tank_buster.is_some())
    })
}

fn sort_rows_by(
    boss_instances: &[BossAbilityInstance],
    is_tank_buster: impl Fn(&BossAbilityInstance) -> bool,
) -> Vec<usize> {
    let mut tagged: Vec<usize> = (0..boss_instances.len()).collect();
    tagged.sort_by(|&a, &b| {
        let (ta, tb) = (boss_instances[a].effect_time, boss_instances[b].effect_time);
        if ta == tb {
            // true sorts first.
            is_tank_buster(&boss_instances[b])
                .cmp(&is_tank_buster(&boss_instances[a]))
                .then(a.cmp(&b))
        } else {
            ta.partial_cmp(&tb).unwrap_or_else(|| ta.total_cmp(&tb))
        }
    });
    tagged
}

/// Which multi-hit placements the user opened or closed by hand, against the
/// toolbar's First/All setting. The toolbar setting clears the overrides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesExpansion {
    expanded: HashSet<String>,
    collapsed: HashSet<String>,
}

impl SeriesExpansion {
    /// Whether the placement `first_id` (its first hit's id) shows a row per hit:
    /// its own override, else `all_hits`.
    pub fn is_expanded(&self, first_id: &str, all_hits: bool) -> bool {
        if self.expanded.contains(first_id) {
            true
        } else if self.collapsed.contains(first_id) {
            false
        } else {
            all_hits
        }
    }

    /// Flips one placement against what it currently shows.
    pub fn toggle(&mut self, first_id: &str, all_hits: bool) {
        let next = !self.is_expanded(first_id, all_hits);
        self.expanded.remove(first_id);
        self.collapsed.remove(first_id);
        if next != all_hits {
            let set = if next {
                &mut self.expanded
            } else {
                &mut self.collapsed
            };
            set.insert(first_id.to_string());
        }
    }

    /// Drops every override: all placements follow the toolbar again.
    pub fn clear(&mut self) {
        self.expanded.clear();
        self.collapsed.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.expanded.is_empty() && self.collapsed.is_empty()
    }
}

/// Whether the row of a hit is listed: plain hits and first hits always, a later hit
/// of a series only when that series is expanded.
pub fn hit_row_listed(
    info: Option<&SeriesRowInfo>,
    expansion: &SeriesExpansion,
    all_hits: bool,
) -> bool {
    info.is_none_or(|i| i.hit_index == 0 || expansion.is_expanded(&i.first_id, all_hits))
}

/// `(first row, hidden row)` for each hit of a collapsed series, for
/// [`fold_hidden_rows`]. `row_of` maps a hit id to its row index.
pub fn hidden_row_groups(
    series: &HashMap<String, SeriesRowInfo>,
    row_of: &HashMap<&str, usize>,
    expansion: &SeriesExpansion,
    all_hits: bool,
) -> Vec<(usize, usize)> {
    let mut groups: Vec<(usize, usize)> = series
        .iter()
        .filter(|(_, info)| !hit_row_listed(Some(info), expansion, all_hits))
        .filter_map(|(id, info)| {
            Some((
                *row_of.get(info.first_id.as_str())?,
                *row_of.get(id.as_str())?,
            ))
        })
        .collect();
    // The map's order is random; folding depends on order, so fix it.
    groups.sort_unstable();
    groups
}

/// Displayed slots: the roster minus hidden slot ids (same semantics as the canvas
/// lanes).
pub fn displayed_slots<'a>(
    roster: &'a [PlayerSlot],
    hidden_slot_ids: &HashSet<String>,
) -> Vec<&'a PlayerSlot> {
    roster
        .iter()
        .filter(|s| !hidden_slot_ids.contains(&s.id))
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChipLayout {
    /// slot id -> row index -> chips positioned by sub-column (array index =
    /// column; holes are `None` gaps, already densified).
    pub chips_by_slot_row: HashMap<String, HashMap<usize, Vec<Option<ChipInfo>>>>,
    /// Each visible instance's stable sub-column, keyed by instance id: used to
    /// align a selected child's placement slots under its Home chip's column.
    pub column_by_id: HashMap<String, usize>,
}

/// A cast with what its chips show: instance, name, tooltip, icon candidates, receiver
/// and whether that receiver is still unset.
type ResolvedCast<'a> = (
    &'a MitigationInstance,
    &'a str,
    String,
    Vec<String>,
    Option<ChipReceiver>,
    bool,
);

struct Interval {
    i: usize,
    start: usize,
    end: usize,
    effect_time: f64,
    id: String,
}

/// Per slot: row index -> chips positioned by sub-column. Each slot's mits are
/// resolved to scalar `{effect_time, duration_sec}` at this seam (the resolved
/// window from `resolved_mits`, i.e. `resolve_mits` of the same mits), then projected
/// onto the hit rows by the pure module. Each
/// instance is assigned a stable sub-column so its Coverage markers stack directly
/// under its Home chip. Instances whose type is no longer in the library are skipped,
/// and so are casts that cannot be made where they sit (locked out, a child outside its
/// parent's window, a card that is not in hand): they are present at no hit. A chip carries the name and icon of
/// the form its cast resolved to. A modifier cast that a cast used is a badge on that
/// cast's Home chip instead of a chip of its own (none at all for Zoe on Pneuma); one
/// nothing used is a single Home chip without Coverage markers.
pub fn build_chip_layout(
    displayed_slots: &[&PlayerSlot],
    mit_instances: &[MitigationInstance],
    hit_times: &[f64],
    resolved_mits: &ResolvedMits,
) -> ChipLayout {
    build_chip_layout_evaluated(
        displayed_slots,
        mit_instances,
        hit_times,
        resolved_mits,
        None,
        &[],
        None,
    )
}

/// The Rising Rhythm stacks of a cast whose barrier is sized by the time since its
/// parent (Improvised Finish): how many steps its scale has climbed. `None` for any
/// other cast.
pub fn rising_rhythm_stacks(
    inst: &MitigationInstance,
    ty: &MitigationType,
    resolved: Option<&crate::domain::cast_resolution::ResolvedCast>,
    mit_instances: &[MitigationInstance],
) -> Option<usize> {
    let scale = resolved_barrier(ty, resolved)?.elapsed_scale.as_ref()?;
    let parent_id = inst.parent_instance_id.as_deref()?;
    let parent = mit_instances.iter().find(|x| x.id == parent_id)?;
    Some(elapsed_scale_step(
        scale,
        (inst.effect_time - parent.effect_time).max(0.0),
    ))
}

/// What the damage walk found out about the casts: the effects of each cast with the
/// moment each really ended, and the casts it left out.
#[derive(Clone, Copy, Debug)]
pub struct EvaluatedCasts<'a> {
    pub effects: &'a HashMap<String, Vec<EffectSpan>>,
    pub blocked_ids: &'a HashSet<String>,
}

/// How long a cast is present, read from its effects: until the last one of them ended
/// (a barrier the hits used up ends where the last hit took it, a heal over time
/// where its own time ran out). A hit on the very second a cut cast ends does not
/// count, as for a cut window. `None` for a cast without effects.
fn effects_presence_seconds(spans: &[EffectSpan], effect_time: f64) -> Option<f64> {
    let end = effects_end(spans)?;
    let held_to_the_end = spans.iter().any(|s| {
        s.end >= end
            && !matches!(
                s.cause,
                SpanEnd::CutShort | SpanEnd::Replaced | SpanEnd::Removed | SpanEnd::Spread
            )
    });
    let margin = if held_to_the_end { 0.0 } else { 1e-6 };
    Some((end - effect_time - margin).max(0.0))
}

/// [`build_chip_layout`] with the casts' real ends: a cast stays on a hit row only
/// while one of its effects is still going (a shield that was used up is gone from
/// the hits after it), and a cast the damage walk left out is not shown. Without
/// `evaluated` a cast is shown for its whole window. Home chips carry the receiver of a
/// tank's cooldown (looked up in the whole `roster`, hidden slots included) and, with a
/// `lead_threshold_sec`, the lead of the cast.
pub fn build_chip_layout_evaluated(
    displayed_slots: &[&PlayerSlot],
    mit_instances: &[MitigationInstance],
    hit_times: &[f64],
    resolved_mits: &ResolvedMits,
    evaluated: Option<EvaluatedCasts<'_>>,
    roster: &[PlayerSlot],
    lead_threshold_sec: Option<f64>,
) -> ChipLayout {
    let mut layout = ChipLayout::default();
    let is_left_out = |id: &str| {
        resolved_mits.is_blocked(id) || evaluated.is_some_and(|e| e.blocked_ids.contains(id))
    };
    let mut modifiers_by_consumer: HashMap<&str, Vec<ChipModifier>> = HashMap::new();
    let mut shows: HashMap<&str, ModifierShow> = HashMap::new();
    for m in mit_instances {
        let Some(ty) = get_mit_by_id(&m.type_id) else {
            continue;
        };
        if is_left_out(&m.id) {
            continue;
        }
        let Some(show) = modifier_show(m, ty, &resolved_mits.resolution, mit_instances) else {
            continue;
        };
        if let ModifierShow::Badge(consumer_id) = show {
            let cast = resolved_mits.resolution.get(&m.id);
            modifiers_by_consumer
                .entry(consumer_id)
                .or_default()
                .push(ChipModifier {
                    instance_id: m.id.clone(),
                    icon_candidates: bar_icon_candidates(ty, cast)
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                    name: bar_name(ty, cast).to_string(),
                });
        }
        shows.insert(m.id.as_str(), show);
    }
    for slot in displayed_slots {
        let mut resolved: Vec<ResolvedCast> = Vec::new();
        let mut inputs: Vec<ProjectionInput> = Vec::new();
        // Per resolved cast: shown on its Home hit only (an unused modifier).
        let mut home_only: Vec<bool> = Vec::new();
        for m in mit_instances {
            if m.player_slot_id != slot.id {
                continue;
            }
            let Some(ty) = get_mit_by_id(&m.type_id) else {
                continue;
            };
            if is_left_out(&m.id) {
                continue;
            }
            let show = shows.get(m.id.as_str()).copied();
            if matches!(show, Some(ModifierShow::Badge(_) | ModifierShow::Hidden)) {
                continue;
            }
            let unused_modifier = show == Some(ModifierShow::Unused);
            home_only.push(unused_modifier);
            let cast = resolved_mits.resolution.get(&m.id);
            let mut duration_sec = evaluated
                .and_then(|e| e.effects.get(&m.id))
                .and_then(|spans| effects_presence_seconds(spans, m.effect_time))
                .unwrap_or_else(|| resolved_presence_seconds(&resolved_mits.windows, m, ty));
            // The shield a badge'd spreading cast carries on stays with this cast.
            let spread_end = modifiers_by_consumer
                .get(m.id.as_str())
                .into_iter()
                .flatten()
                .filter(|modifier| {
                    mit_instances
                        .iter()
                        .find(|x| x.id == modifier.instance_id)
                        .and_then(|x| get_mit_by_id(&x.type_id))
                        .is_some_and(|t| t.spreads_pool.is_some())
                })
                .filter_map(|modifier| evaluated?.effects.get(&modifier.instance_id))
                .filter_map(|spans| effects_end(spans))
                .reduce(f64::max);
            if let Some(end) = spread_end {
                duration_sec = duration_sec.max(end - m.effect_time);
            }
            inputs.push(ProjectionInput {
                id: m.id.clone(),
                effect_time: m.effect_time,
                duration_sec,
            });
            let name = bar_name(ty, cast);
            let (receiver, receiver_unset) = chip_receiver(m, ty, roster);
            let mut title = format!(
                "{name}{}",
                cast_note(m, ty, resolved_mits.windows.instance.get(&m.id))
            );
            let stacks = rising_rhythm_stacks(m, ty, cast, mit_instances);
            if let Some(n) = stacks {
                title.push_str(&format!(
                    " ({n} {})",
                    if n == 1 { "stack" } else { "stacks" }
                ));
            }
            if unused_modifier {
                title.push_str(UNUSED_MODIFIER_NOTE);
            }
            for modifier in modifiers_by_consumer
                .get(m.id.as_str())
                .into_iter()
                .flatten()
            {
                title.push_str(&format!(" + {}", modifier.name));
            }
            if let Some(r) = &receiver {
                title.push_str(&format!(" \u{2192} {}", r.label));
            }
            resolved.push((
                m,
                name,
                title,
                bar_icon_candidates(ty, cast)
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                receiver,
                receiver_unset,
            ));
        }
        let mut projections = project_instances_to_hits(hit_times, &inputs);
        // Rows at the same second as a cast's first covered hit are all first
        // applications: the cast covers every one of them.
        for p in &mut projections {
            let Some(home) = p.home_hit_index else {
                continue;
            };
            for j in home..hit_times.len() {
                if hit_times[j] != hit_times[home] {
                    break;
                }
                if !p.covered_hit_indices.contains(&j) {
                    p.covered_hit_indices.push(j);
                }
            }
            p.covered_hit_indices.sort_unstable();
        }

        // Assign each visible instance a stable sub-column via greedy interval
        // colouring over its covered-row range (home..last). Overlapping instances
        // get distinct columns; non-overlapping ones reuse a column so cells stay
        // narrow. The column is shared by an instance's Home chip and all its
        // Coverage markers, keeping the marker stack vertically aligned.
        let mut intervals: Vec<Interval> = Vec::new();
        for (i, p) in projections.iter().enumerate() {
            let Some(home) = p.home_hit_index else {
                continue;
            };
            let end = if home_only[i] {
                p.covered_hit_indices
                    .iter()
                    .copied()
                    .rfind(|&j| hit_times[j] == hit_times[home])
                    .unwrap_or(home)
            } else {
                p.covered_hit_indices.last().copied().unwrap_or(home)
            };
            intervals.push(Interval {
                i,
                start: home,
                end,
                effect_time: resolved[i].0.effect_time,
                id: resolved[i].0.id.clone(),
            });
        }
        intervals.sort_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then(a.end.cmp(&b.end))
                .then_with(|| a.effect_time.total_cmp(&b.effect_time))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut col_last_end: Vec<usize> = Vec::new();
        let mut column_by_proj: HashMap<usize, usize> = HashMap::new();
        for iv in &intervals {
            let col = match col_last_end.iter().position(|&end| end < iv.start) {
                Some(c) => {
                    col_last_end[c] = iv.end;
                    c
                }
                None => {
                    col_last_end.push(iv.end);
                    col_last_end.len() - 1
                }
            };
            column_by_proj.insert(iv.i, col);
        }

        let mut row_map: HashMap<usize, Vec<Option<ChipInfo>>> = HashMap::new();
        for (i, p) in projections.iter().enumerate() {
            let Some(home) = p.home_hit_index else {
                continue;
            };
            let (instance, name, title, icon_candidates, receiver, receiver_unset) = &resolved[i];
            let lead_sec = lead_threshold_sec
                .filter(|_| instance.parent_instance_id.is_none())
                .and_then(|threshold| {
                    lead_seconds(instance.effect_time, hit_times[home], threshold)
                });
            let stacks = get_mit_by_id(&instance.type_id).and_then(|ty| {
                let cast = resolved_mits.resolution.get(&instance.id);
                rising_rhythm_stacks(instance, ty, cast, mit_instances)
            });
            let stacks = stacks.map(|n| n as u8);
            let column = column_by_proj.get(&i).copied().unwrap_or(0);
            layout.column_by_id.insert(instance.id.clone(), column);
            let modifiers = modifiers_by_consumer
                .get(instance.id.as_str())
                .cloned()
                .unwrap_or_default();
            for &hit_idx in &p.covered_hit_indices {
                if home_only[i] && hit_times[hit_idx] != hit_times[home] {
                    continue;
                }
                let is_home = hit_times[hit_idx] == hit_times[home];
                let chips = row_map.entry(hit_idx).or_default();
                // Densify: column assignment leaves holes for unoccupied
                // sub-columns; fill them with `None` so gaps render.
                if chips.len() <= column {
                    chips.resize(column + 1, None);
                }
                chips[column] = Some(ChipInfo {
                    instance_id: instance.id.clone(),
                    name: (*name).to_string(),
                    title: title.clone(),
                    icon_candidates: icon_candidates.clone(),
                    is_home,
                    is_gated: instance.parent_instance_id.is_some(),
                    receiver: receiver.clone(),
                    receiver_unset: *receiver_unset && is_home,
                    lead_sec: lead_sec.filter(|_| is_home),
                    stacks: stacks.filter(|_| is_home),
                    modifiers: if is_home {
                        modifiers.clone()
                    } else {
                        Vec::new()
                    },
                });
            }
        }
        layout.chips_by_slot_row.insert(slot.id.clone(), row_map);
    }
    layout
}

impl ChipLayout {
    /// The chips of `slot_id` at `row_index`.
    pub fn chips(&self, slot_id: &str, row_index: usize) -> Option<&[Option<ChipInfo>]> {
        self.chips_by_slot_row
            .get(slot_id)?
            .get(&row_index)
            .map(Vec::as_slice)
    }
}

/// Where a hit sits in its multi-hit placement.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesRowInfo {
    /// 0 for the first hit.
    pub hit_index: usize,
    /// The id of the placement's first hit (the placement's own id).
    pub first_id: String,
    pub shape: SeriesShape,
}

/// The series position of every hit of a multi-hit placement, keyed by hit id.
/// Plain placements have no entry.
pub fn series_rows(boss_instances: &[BossAbilityInstance]) -> HashMap<String, SeriesRowInfo> {
    let mut out = HashMap::new();
    for inst in boss_instances {
        let (Some(shape), Some(series)) = (series_shape(inst), inst.series.as_ref()) else {
            continue;
        };
        for (hit_index, hit) in series.hits.iter().enumerate() {
            out.insert(
                hit.id.clone(),
                SeriesRowInfo {
                    hit_index,
                    first_id: inst.id.clone(),
                    shape,
                },
            );
        }
    }
    out
}

/// The text a series row's name is followed by. With only the first hit shown it
/// reads `x3 / 3s` (hit count and interval, just `x3` when the hits are not evenly
/// spaced); with every hit shown each row reads `1/3`, `2/3`, ...
pub fn series_note(info: &SeriesRowInfo, all_hits: bool) -> String {
    if all_hits {
        return format!("{}/{}", info.hit_index + 1, info.shape.hits);
    }
    if info.shape.regular {
        format!(
            "x{} / {}s",
            info.shape.hits,
            format_number(info.shape.hit_spacing_sec)
        )
    } else {
        format!("x{}", info.shape.hits)
    }
}

/// Folds the rows of the hidden hits of a series into the series' first row: a cast
/// that covers a hidden hit shows there. Each group is `(first row, hidden row)`.
/// A cast already listed on the first row keeps that chip; one that starts at a hidden
/// hit becomes the first row's Home chip (its lead is measured to the first row).
pub fn fold_hidden_rows(
    layout: &mut ChipLayout,
    groups: &[(usize, usize)],
    hit_times: &[f64],
    lead_threshold_sec: Option<f64>,
) {
    for rows in layout.chips_by_slot_row.values_mut() {
        for &(first, hidden) in groups {
            let Some(moved) = rows.remove(&hidden) else {
                continue;
            };
            let delta = hit_times[hidden] - hit_times[first];
            let target = rows.entry(first).or_default();
            for mut chip in moved.into_iter().flatten() {
                // The same cast, or the same ability for the same receiver (one shield
                // used per hit), is shown once.
                let listed = target.iter().flatten().any(|c| {
                    c.instance_id == chip.instance_id
                        || (c.name == chip.name
                            && c.icon_candidates == chip.icon_candidates
                            && c.receiver == chip.receiver
                            && c.receiver_unset == chip.receiver_unset)
                });
                if listed {
                    continue;
                }
                chip.is_home = true;
                chip.lead_sec = chip.lead_sec.and_then(|l| {
                    lead_seconds(0.0, l - delta, lead_threshold_sec.unwrap_or(f64::MAX))
                });
                match layout.column_by_id.get(&chip.instance_id) {
                    Some(&col) if target.get(col).is_some_and(Option::is_none) => {
                        target[col] = Some(chip)
                    }
                    Some(&col) if col >= target.len() => {
                        target.resize(col, None);
                        target.push(Some(chip));
                    }
                    _ => target.push(Some(chip)),
                }
            }
        }
    }
}

/// Gives each cast its first application on every shown row at the earliest time it
/// covers: simultaneous rows are all "first", later rows are coverage. A cast whose
/// Home row is filtered out (a hidden tank buster, a phase out of focus) so becomes
/// Home on the first shown rows it covers, with the receiver, the lead and the modifier
/// badges of its Home chip, so a hidden row never swallows them. `shown_rows` holds the
/// row indexes that are listed; fold collapsed series rows first ([`fold_hidden_rows`]).
pub fn promote_visible_homes(
    layout: &mut ChipLayout,
    shown_rows: &HashSet<usize>,
    hit_times: &[f64],
    lead_threshold_sec: Option<f64>,
) {
    for rows in layout.chips_by_slot_row.values_mut() {
        // The Home chip of each cast, from its earliest row.
        let mut homes: HashMap<String, (usize, ChipInfo)> = HashMap::new();
        for (&row, chips) in rows.iter() {
            for chip in chips.iter().flatten().filter(|c| c.is_home) {
                match homes.get(&chip.instance_id) {
                    Some((r, _)) if *r <= row => {}
                    _ => {
                        homes.insert(chip.instance_id.clone(), (row, chip.clone()));
                    }
                }
            }
        }
        // The earliest time each cast shows on a shown row.
        let mut first_time: HashMap<&str, f64> = HashMap::new();
        for (&row, chips) in rows.iter() {
            if !shown_rows.contains(&row) {
                continue;
            }
            for chip in chips.iter().flatten() {
                let t = hit_times[row];
                first_time
                    .entry(chip.instance_id.as_str())
                    .and_modify(|f| *f = f.min(t))
                    .or_insert(t);
            }
        }
        let first_time: HashMap<String, f64> = first_time
            .into_iter()
            .map(|(id, t)| (id.to_string(), t))
            .collect();
        for (&row, chips) in rows.iter_mut() {
            if !shown_rows.contains(&row) {
                continue;
            }
            for chip in chips.iter_mut().flatten() {
                let (Some(&first), Some((home_row, home))) = (
                    first_time.get(&chip.instance_id),
                    homes.get(&chip.instance_id),
                ) else {
                    continue;
                };
                if hit_times[row] != first {
                    chip.is_home = false;
                    chip.receiver_unset = false;
                    chip.lead_sec = None;
                    chip.stacks = None;
                    chip.modifiers.clear();
                } else if !chip.is_home || *home_row != row {
                    let delta = hit_times[row] - hit_times[*home_row];
                    chip.is_home = true;
                    chip.receiver = home.receiver.clone();
                    chip.receiver_unset = home.receiver_unset;
                    chip.modifiers = home.modifiers.clone();
                    chip.stacks = home.stacks;
                    chip.lead_sec = home.lead_sec.and_then(|l| {
                        lead_seconds(0.0, l + delta, lead_threshold_sec.unwrap_or(f64::MAX))
                    });
                }
            }
        }
    }
}

/// Re-anchor targets for the selected gated child.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildPlacement {
    pub child_id: String,
    pub slot_id: String,
    /// The child's own sub-column.
    pub column: usize,
    /// Row indexes that get a dashed placement slot.
    pub rows: HashSet<usize>,
    /// The effect_time to write when a row's slot is clicked: the hit itself for
    /// activation rows, or `hit - duration_sec` for coverage-only rows.
    pub effect_time_by_row: HashMap<usize, f64>,
    pub parent_id: String,
    pub parent_home_time: f64,
    /// Every charge of this child type under the parent (post-operation base set).
    pub charges: Vec<EffectTimeEntry>,
}

/// When the selected mit is a gated child, compute where it may be re-anchored:
/// legal boss-hit rows in the child's zone (mirrors the canvas drag clamp
/// and the 2s charge gap), plus coverage-only rows just past the zone that the child's
/// active window can still reach (placed at `hit - duration_sec`), minus the rows it
/// already covers. The grid draws a dashed placement slot at each, in the child's
/// own sub-column; clicking writes `effect_time_by_row`'s value. `None` when nothing
/// is selected, the selection isn't a gated child, or its parent/types/home hit
/// can't be resolved.
pub fn compute_child_placement(
    selected_mit_id: Option<&str>,
    mit_instances: &[MitigationInstance],
    hit_times: &[f64],
    fight_duration_sec: Option<f64>,
    column_by_id: &HashMap<String, usize>,
    resolved_mits: &ResolvedMits,
) -> Option<ChildPlacement> {
    let selected = selected_mit_id.filter(|s| !s.is_empty())?;
    let child = mit_instances.iter().find(|m| m.id == selected)?;
    let parent_id = child.parent_instance_id.as_deref()?;
    let parent = mit_instances.iter().find(|m| m.id == parent_id)?;
    let child_type = get_mit_by_id(&child.type_id)?;
    let parent_type = get_mit_by_id(&parent.type_id)?;
    let duration_sec = resolved_presence_seconds(&resolved_mits.windows, child, child_type);
    let projections = project_instances_to_hits(
        hit_times,
        &[
            ProjectionInput {
                id: child.id.clone(),
                effect_time: child.effect_time,
                duration_sec,
            },
            ProjectionInput {
                id: parent.id.clone(),
                effect_time: parent.effect_time,
                duration_sec: resolved_presence_seconds(
                    &resolved_mits.windows,
                    parent,
                    parent_type,
                ),
            },
        ],
    );
    let (child_proj, parent_proj) = (&projections[0], &projections[1]);
    // The parent's Home hit T anchors everything: re-anchor zones are computed from
    // the parent's NATURAL (un-shifted) position, which is T: so the rows reach the
    // full execution zone the planner perceives, not the one hidden 2s per charge
    // earlier by the co-location shift. Row T itself is the co-locate target, offered
    // only when the child currently sits away from it.
    let parent_home_index = parent_proj.home_hit_index?;
    let parent_home_time = *hit_times.get(parent_home_index)?;
    let siblings: Vec<&MitigationInstance> = mit_instances
        .iter()
        .filter(|m| {
            m.type_id == child.type_id
                && m.parent_instance_id.as_deref() == Some(parent.id.as_str())
        })
        .collect();
    // The zone as it lies with the parent on T.
    let shift = parent_home_time - parent.effect_time;
    let window = parent_window_for_child(
        parent,
        parent_type,
        resolved_mits.resolution.get(&parent.id),
    );
    let parent_on_home = MitigationInstance {
        effect_time: parent_home_time,
        ..parent.clone()
    };
    let zone = child_zone(
        &parent_on_home,
        parent_type,
        child_type,
        &ParentWindow {
            end: window.end + shift,
            end_inclusive: window.end_inclusive,
            early_end: window.early_end.map(|t| t + shift),
        },
    );
    let rows = legal_child_anchor_rows(
        hit_times,
        &ChildAnchorParams {
            zone,
            duration_sec,
            fight_duration_sec: fight_duration_sec.unwrap_or(f64::INFINITY),
            sibling_effect_times: siblings
                .iter()
                .filter(|m| m.id != child.id)
                .map(|m| m.effect_time)
                .collect(),
            home_hit_index: child_proj.home_hit_index,
        },
    );
    let mut anchor_rows: Vec<AnchorRow> = rows;
    if child_proj.home_hit_index != Some(parent_home_index) {
        anchor_rows.push(AnchorRow {
            hit_index: parent_home_index,
            effect_time: parent_home_time,
        });
    }
    Some(ChildPlacement {
        child_id: child.id.clone(),
        slot_id: child.player_slot_id.clone(),
        column: column_by_id.get(&child.id).copied().unwrap_or(0),
        rows: anchor_rows.iter().map(|r| r.hit_index).collect(),
        effect_time_by_row: anchor_rows
            .iter()
            .map(|r| (r.hit_index, r.effect_time))
            .collect(),
        parent_id: parent.id.clone(),
        parent_home_time,
        charges: siblings
            .iter()
            .map(|m| EffectTimeEntry {
                id: m.id.clone(),
                effect_time: m.effect_time,
            })
            .collect(),
    })
}

/// Re-anchor a gated child from the Simple view: recompute the parent + co-located-
/// charge stack so the parent slides as charges enter/leave its row
/// ([`restack_gated_children`]). Returns the updates for
/// `TimelineStore::apply_gated_restack(&updates, None)` (convert with
/// `GatedRestackUpdate::from`). Empty when there is no placement.
pub fn reanchor_updates(
    placement: Option<&ChildPlacement>,
    effect_time: f64,
) -> Vec<EffectTimeEntry> {
    let Some(p) = placement else {
        return Vec::new();
    };
    let charges: Vec<EffectTimeEntry> = p
        .charges
        .iter()
        .map(|c| {
            if c.id == p.child_id {
                EffectTimeEntry {
                    id: c.id.clone(),
                    effect_time,
                }
            } else {
                c.clone()
            }
        })
        .collect();
    restack_gated_children(&p.parent_id, p.parent_home_time, &charges)
}

#[derive(Clone, Debug, PartialEq)]
pub enum RemoveChildPlan {
    /// The chip is not the selected child's: plain `remove_mitigation_instance(id)`.
    Plain,
    /// `apply_gated_restack(&updates, Some(child_id))`.
    Restack(Vec<EffectTimeEntry>),
}

/// Remove a gated child (the Home chip's x). When it is the selected child, the
/// parent + remaining co-located stack is re-derived without it.
pub fn remove_child_plan(placement: Option<&ChildPlacement>, child_id: &str) -> RemoveChildPlan {
    match placement {
        Some(p) if p.child_id == child_id => {
            let charges: Vec<EffectTimeEntry> = p
                .charges
                .iter()
                .filter(|c| c.id != child_id)
                .cloned()
                .collect();
            RemoveChildPlan::Restack(restack_gated_children(
                &p.parent_id,
                p.parent_home_time,
                &charges,
            ))
        }
        _ => RemoveChildPlan::Plain,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderItem {
    Phase {
        /// 1-based position in the phase list (not the label's number).
        ordinal: usize,
        /// `"P2"` / `"I1"`.
        label: String,
        name: String,
    },
    Hit {
        /// Index into the SOURCE `boss_ability_instances` array.
        source_index: usize,
        /// Index in display order (zebra striping, the `chips_by_slot_row` key).
        row_index: usize,
        /// `"P2: "` / `"I1: "` when phases exist, else `""` (tags the Time cell).
        phase_prefix: String,
    },
}

/// Hit rows interleaved with a phase header at each boundary (when phases exist);
/// the `"P2: "` / `"I1: "` prefix tags each hit's Time cell. Flat list otherwise.
/// `sorted_rows` = [`sort_rows`] output.
pub fn build_render_items(
    boss_instances: &[BossAbilityInstance],
    sorted_rows: &[usize],
    phases: &[Phase],
) -> Vec<RenderItem> {
    let mut items = Vec::new();
    let labels = phase_labels(phases);
    let mut last_ordinal: Option<usize> = None;
    for (row_index, &source_index) in sorted_rows.iter().enumerate() {
        let inst = &boss_instances[source_index];
        let ordinal = phase_ordinal_for(inst.effect_time, phases);
        if let Some(ord) = ordinal {
            if Some(ord) != last_ordinal {
                let name = phases
                    .get(ord - 1)
                    .map_or_else(|| format!("Phase {ord}"), |p| p.name.clone());
                let label = labels[ord - 1].prefix();
                items.push(RenderItem::Phase {
                    ordinal: ord,
                    label,
                    name,
                });
                last_ordinal = Some(ord);
            }
        }
        items.push(RenderItem::Hit {
            source_index,
            row_index,
            phase_prefix: ordinal
                .map_or_else(String::new, |o| format!("{}: ", labels[o - 1].prefix())),
        });
    }
    items
}

/// Text of a phase header row: `"P2: {name}"`.
pub fn phase_head_text(label: &str, name: &str) -> String {
    format!("{label}: {name}")
}

/// Where the selected child's placement slot goes in one cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceInfo<'a> {
    pub column: usize,
    pub child_id: &'a str,
    /// The effect_time to write when the slot is clicked.
    pub effect_time: f64,
}

/// `Some` when the selected child lives in this slot and this row is a legal target.
pub fn place_for_cell<'a>(
    placement: Option<&'a ChildPlacement>,
    slot_id: &str,
    row_index: usize,
) -> Option<PlaceInfo<'a>> {
    let p = placement?;
    if p.slot_id == slot_id && p.rows.contains(&row_index) {
        Some(PlaceInfo {
            column: p.column,
            child_id: p.child_id.as_str(),
            effect_time: p.effect_time_by_row.get(&row_index).copied().unwrap_or(0.0),
        })
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CellNode {
    Chip(ChipInfo),
    /// An empty sub-column (`icon_size` x `icon_size` spacer).
    Gap,
    /// A dashed placement slot; clicking writes `effect_time` via [`reanchor_updates`].
    PlacementSlot {
        effect_time: f64,
    },
}

/// One slot cell's nodes. While a child is selected, legal re-anchor rows show a
/// dashed placement slot: aligned to the child's sub-column when that column is free
/// there, otherwise trailing the row so no other chip is hidden. With markers hidden
/// the Home chips are left-packed and the placement slot trails them.
pub fn cell_layout(
    chips: &[Option<ChipInfo>],
    place: Option<PlaceInfo<'_>>,
    show_coverage_markers: bool,
) -> Vec<CellNode> {
    if !show_coverage_markers {
        let mut nodes: Vec<CellNode> = chips
            .iter()
            .flatten()
            .filter(|c| c.is_home)
            .cloned()
            .map(CellNode::Chip)
            .collect();
        if let Some(p) = place {
            nodes.push(CellNode::PlacementSlot {
                effect_time: p.effect_time,
            });
        }
        return nodes;
    }

    let place_col: Option<usize> = place.map(|p| p.column);
    let length = match place_col {
        Some(c) => chips.len().max(c + 1),
        None => chips.len(),
    };
    let mut nodes = Vec::with_capacity(length + 1);
    let mut placed = false;
    for col in 0..length {
        let chip = chips.get(col).and_then(Option::as_ref);
        // The placement slot takes the child's own sub-column, replacing the child's
        // Coverage marker there (a covered, non-Home row is still a valid re-anchor
        // target) or filling the empty column. Another instance's chip in that column
        // is never displaced: the slot then trails the row (below).
        let is_own_marker = match (chip, place) {
            (Some(c), Some(p)) => c.instance_id == p.child_id,
            _ => false,
        };
        match (place, chip) {
            (Some(p), c) if Some(col) == place_col && (c.is_none() || is_own_marker) => {
                nodes.push(CellNode::PlacementSlot {
                    effect_time: p.effect_time,
                });
                placed = true;
            }
            (_, Some(c)) => nodes.push(CellNode::Chip(c.clone())),
            (_, None) => nodes.push(CellNode::Gap),
        }
    }
    if let (Some(p), false) = (place, placed) {
        nodes.push(CellNode::PlacementSlot {
            effect_time: p.effect_time,
        });
    }
    nodes
}

/// Rows rendering no chip in any displayed slot (WYSIWYG: Coverage markers count
/// only while shown) are marked mitigation-free so the Image Share can opt to drop
/// them.
pub fn row_is_mitigation_free(
    displayed_slots: &[&PlayerSlot],
    layout: &ChipLayout,
    row_index: usize,
    show_coverage_markers: bool,
) -> bool {
    let chips_per_slot: Vec<Option<Vec<Option<ChipPresence>>>> = displayed_slots
        .iter()
        .map(|slot| {
            layout.chips(&slot.id, row_index).map(|chips| {
                chips
                    .iter()
                    .map(|c| c.as_ref().map(|c| ChipPresence { is_home: c.is_home }))
                    .collect()
            })
        })
        .collect();
    is_row_mitigation_free(&chips_per_slot, show_coverage_markers)
}

/// Time cell validity: `n <= fight_duration_sec` (always valid without a timeline).
pub fn effect_time_is_valid(n: f64, fight_duration_sec: Option<f64>) -> bool {
    fight_duration_sec.is_none_or(|d| n <= d)
}

/// Time cell commit: `min(fight, max(0, n))` (just `max(0, n)` without a
/// timeline), the value written to `update_boss_ability_instance`'s `effect_time`.
pub fn commit_effect_time(n: f64, fight_duration_sec: Option<f64>) -> f64 {
    match fight_duration_sec {
        Some(d) => d.min(n.max(0.0)),
        None => n.max(0.0),
    }
}

/// Text shown instead of the footer when the timeline has no
/// boss ability types.
pub const ADD_ROW_EMPTY_TEXT: &str =
    "Define a boss ability in the Boss Abilities panel to add rows.";
/// Add-row target-picker button text with no targets chosen.
pub const ADD_ROW_PICK_TARGETS_TEXT: &str = "Pick targets…";

/// Add-row target-picker button text: `Targets (n)` once any are chosen.
pub fn add_row_targets_text(target_count: usize) -> String {
    if target_count > 0 {
        format!("Targets ({target_count})")
    } else {
        ADD_ROW_PICK_TARGETS_TEXT.to_string()
    }
}

/// Add-row `can_add`: a parsed time and at least `min_count` targets.
pub fn add_row_can_add(parsed_time: Option<f64>, target_count: usize, min_count: usize) -> bool {
    parsed_time.is_some() && target_count >= min_count
}

/// Add-row commit clamp: `max(0, min(parsed, fight))` (just
/// `max(0, parsed)` without a timeline). The nesting is the reverse of
/// [`commit_effect_time`]'s, so a negative fight duration gives 0 here.
pub fn add_row_effect_time(parsed: f64, fight_duration_sec: Option<f64>) -> f64 {
    match fight_duration_sec {
        Some(d) => parsed.min(d).max(0.0),
        None => parsed.max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_row_clamps_into_zero_to_fight_duration_with_reversed_nesting() {
        assert_eq!(add_row_effect_time(30.0, Some(600.0)), 30.0);
        assert_eq!(add_row_effect_time(700.0, Some(600.0)), 600.0);
        assert_eq!(add_row_effect_time(-5.0, Some(600.0)), 0.0);
        assert_eq!(add_row_effect_time(-5.0, None), 0.0);
        assert_eq!(add_row_effect_time(700.0, None), 700.0);
        // Opposite nesting from the Time cell commit: they differ for a negative fight.
        assert_eq!(add_row_effect_time(10.0, Some(-1.0)), 0.0);
        assert_eq!(commit_effect_time(10.0, Some(-1.0)), -1.0);
    }

    #[test]
    fn add_row_can_add_needs_a_parsed_time_and_enough_targets() {
        assert!(add_row_can_add(Some(0.0), 0, 0));
        assert!(!add_row_can_add(None, 3, 0));
        assert!(!add_row_can_add(Some(5.0), 1, 2));
        assert!(add_row_can_add(Some(5.0), 2, 2));
    }

    #[test]
    fn add_row_target_button_text() {
        assert_eq!(add_row_targets_text(0), "Pick targets…");
        assert_eq!(add_row_targets_text(3), "Targets (3)");
    }

    /// Every mit with its natural window.
    fn natural() -> ResolvedMits {
        ResolvedMits::default()
    }

    fn boss(id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.to_string(),
            type_id: "t".to_string(),
            effect_time: t,
            ..BossAbilityInstance::default()
        }
    }

    fn mit(
        id: &str,
        type_id: &str,
        slot: &str,
        t: f64,
        parent: Option<&str>,
    ) -> MitigationInstance {
        MitigationInstance {
            id: id.to_string(),
            type_id: type_id.to_string(),
            player_slot_id: slot.to_string(),
            effect_time: t,
            target_slot_ids: vec![],
            charge_row: None,
            coverage_overrides: vec![],
            parent_instance_id: parent.map(str::to_string),
            held_duration_seconds: None,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        }
    }

    fn phase(id: &str, start: f64, name: &str) -> Phase {
        Phase {
            id: id.to_string(),
            start_time: start,
            name: name.to_string(),
            kind: Default::default(),
        }
    }

    fn chip(id: &str, is_home: bool) -> ChipInfo {
        ChipInfo {
            instance_id: id.to_string(),
            name: id.to_string(),
            title: id.to_string(),
            icon_candidates: vec![id.to_string()],
            is_home,
            is_gated: false,
            receiver: None,
            receiver_unset: false,
            lead_sec: None,
            stacks: None,
            modifiers: vec![],
        }
    }

    #[test]
    fn rows_sort_by_effect_time_then_source_index() {
        let b = [
            boss("a", 30.0),
            boss("b", 10.0),
            boss("c", 30.0),
            boss("d", 10.0),
        ];
        assert_eq!(sort_rows(&b), vec![1, 3, 0, 2]);
    }

    #[test]
    fn chips_get_home_and_coverage_in_stable_sub_columns() {
        // Rampart 90s CD / 20s active; hits at 10, 20, 100.
        let slot = PlayerSlot::new("s0", crate::domain::types::Job::PLD);
        let mits = [
            mit("m1", "pld.rampart", "s0", 8.0, None),
            mit("m2", "pld.reprisal", "s0", 15.0, None),
            mit("m3", "does.not.exist", "s0", 10.0, None),
        ];
        let layout = build_chip_layout(&[&slot], &mits, &[10.0, 20.0, 100.0], &natural());
        // m1 covers [8, 28] -> hits 0,1; m2 (Reprisal, 15s) covers [15, 30] -> hit 1.
        let row0 = layout.chips("s0", 0).expect("row 0");
        assert_eq!(row0.len(), 1);
        assert!(row0[0]
            .as_ref()
            .is_some_and(|c| c.instance_id == "m1" && c.is_home));
        let row1 = layout.chips("s0", 1).expect("row 1");
        // m1 (cols by start) and m2 overlap on row 1 -> distinct columns.
        assert_eq!(row1.len(), 2);
        let m1 = row1[0].as_ref().expect("m1 marker");
        let m2 = row1[1].as_ref().expect("m2 home");
        assert_eq!((m1.instance_id.as_str(), m1.is_home), ("m1", false));
        assert_eq!((m2.instance_id.as_str(), m2.is_home), ("m2", true));
        assert_eq!(layout.column_by_id.get("m1"), Some(&0));
        assert_eq!(layout.column_by_id.get("m2"), Some(&1));
        assert!(layout.chips("s0", 2).is_none());
        // The unknown type contributes nothing.
        assert!(!layout.column_by_id.contains_key("m3"));
    }

    #[test]
    fn a_gcd_shield_covers_its_whole_window_also_when_cast_again() {
        let slot = PlayerSlot::new("s0", crate::domain::types::Job::SCH);
        let mits = [
            mit("m1", "sch.concitation", "s0", 20.0, None),
            mit("m2", "sch.concitation", "s0", 25.0, None),
        ];
        let layout = build_chip_layout(&[&slot], &mits, &[22.0, 25.0, 30.0], &natural());
        let covered = |row: usize, id: &str| {
            layout
                .chips("s0", row)
                .is_some_and(|cells| cells.iter().flatten().any(|c| c.instance_id == id))
        };
        assert!(covered(0, "m1"));
        assert!(covered(1, "m1"));
        assert!(covered(1, "m2"));
        assert!(covered(2, "m1"));
        assert!(covered(2, "m2"));
    }

    #[test]
    fn a_cast_that_ends_early_covers_no_hit_from_its_early_end_on() {
        use crate::domain::evaluate_timeline::resolve_mits;
        use crate::domain::test_support::roster_of;
        use crate::domain::types::{Job, JobOrUnset};

        let mut jobs = [JobOrUnset::Unset; 8];
        jobs[0] = Job::PLD.into();
        let roster = roster_of(jobs);
        let mut early = mit("m1", "pld.rampart", "s0", 8.0, None);
        early.end_after_seconds = Some(12.0);
        let mits = [early];
        let resolved = resolve_mits(&mits, &roster, &|id| get_mit_by_id(id));
        // Rampart runs 20 s, here cut at 20: the hit at 10 is covered, the hit on
        // the early end itself is not.
        let layout = build_chip_layout(&[&roster[0]], &mits, &[10.0, 20.0], &resolved);
        assert!(layout.chips("s0", 0).is_some());
        assert!(layout.chips("s0", 1).is_none());
    }

    /// A roster whose slot `s0` has `job`, resolved over `mits` with the real library.
    fn resolved_for(
        job: crate::domain::types::Job,
        mits: &[MitigationInstance],
    ) -> (PlayerSlot, ResolvedMits) {
        use crate::domain::evaluate_timeline::resolve_mits;
        use crate::domain::test_support::roster_of;
        use crate::domain::types::JobOrUnset;

        let mut jobs = [JobOrUnset::Unset; 8];
        jobs[0] = job.into();
        let roster = roster_of(jobs);
        let resolved = resolve_mits(mits, &roster, &|id| get_mit_by_id(id));
        (roster[0].clone(), resolved)
    }

    /// A cast of a single-target entry with its target picked.
    fn targeted(mut inst: MitigationInstance) -> MitigationInstance {
        inst.target_slot_ids = vec!["s0".to_string()];
        inst
    }

    fn covers_hit(layout: &ChipLayout, row: usize, id: &str) -> bool {
        layout
            .chips("s0", row)
            .is_some_and(|cells| cells.iter().flatten().any(|c| c.instance_id == id))
    }

    fn chip_of(layout: &ChipLayout, row: usize, id: &str) -> Option<ChipInfo> {
        layout
            .chips("s0", row)?
            .iter()
            .flatten()
            .find(|c| c.instance_id == id)
            .cloned()
    }

    fn badge_ids(chip: &ChipInfo) -> Vec<&str> {
        chip.modifiers
            .iter()
            .map(|m| m.instance_id.as_str())
            .collect()
    }

    fn shown_anywhere(layout: &ChipLayout, rows: usize, id: &str) -> bool {
        (0..rows).any(|row| covers_hit(layout, row, id)) || layout.column_by_id.contains_key(id)
    }

    #[test]
    fn a_used_recitation_is_a_badge_on_the_cast_that_used_it() {
        use crate::domain::types::Job;
        // Recitation lasts 15 s; the Adloquium at 14 uses it up.
        let mits = [
            mit("rec", "sch.recitation", "s0", 10.0, None),
            targeted(mit("adl", "sch.adloquium", "s0", 14.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[12.0, 14.0, 20.0], &resolved);
        assert!(!shown_anywhere(&layout, 3, "rec"));
        let adl = chip_of(&layout, 1, "adl").expect("adloquium home");
        assert_eq!(badge_ids(&adl), ["rec"]);
        assert_eq!(adl.modifiers[0].name, "Recitation");
        assert_eq!(adl.modifiers[0].icon_candidates, ["Recitation"]);
        assert!(adl.title.ends_with(" + Recitation"), "{}", adl.title);
        // The Adloquium's own column starts at its hit: no gap is left for Recitation.
        assert_eq!(layout.column_by_id.get("adl"), Some(&0));
        // Its markers carry no badge.
        let marker = chip_of(&layout, 2, "adl").expect("adloquium marker");
        assert!(!marker.is_home && marker.modifiers.is_empty());
    }

    #[test]
    fn a_hidden_home_row_hands_the_first_application_to_the_next_shown_row() {
        use crate::domain::types::Job;
        // Hit 0 (a hidden tank buster) is the cast's Home; hit 1 is the first shown one.
        let mits = [
            mit("rec", "sch.recitation", "s0", 5.0, None),
            targeted(mit("adl", "sch.adloquium", "s0", 10.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        let hits = [12.0, 14.0, 20.0];
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        let shown: HashSet<usize> = [1, 2].into();
        promote_visible_homes(&mut layout, &shown, &hits, Some(1.0));
        let first = chip_of(&layout, 1, "adl").expect("adloquium on the first shown row");
        assert!(first.is_home);
        assert_eq!(badge_ids(&first), ["rec"]);
        let later = chip_of(&layout, 2, "adl").expect("adloquium marker");
        assert!(!later.is_home && later.modifiers.is_empty());
    }

    #[test]
    fn an_improvised_finish_chip_carries_its_rising_rhythm_stacks() {
        use crate::domain::types::Job;
        let imp = mit("imp", "dnc.improvisation", "s0", 100.0, None);
        let mut fin = mit("fin", "dnc.improvised_finish", "s0", 109.0, None);
        fin.parent_instance_id = Some("imp".to_string());
        let mits = [imp, fin];
        let (slot, resolved) = resolved_for(Job::DNC, &mits);
        let hits = [110.0];
        let layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        let finish = chip_of(&layout, 0, "fin").expect("finish chip");
        assert_eq!(finish.stacks, Some(3));
        assert!(finish.title.ends_with("(3 stacks)"), "{}", finish.title);
    }

    #[test]
    fn a_collapsed_series_hands_the_application_to_the_first_shown_row() {
        use crate::domain::types::Job;
        let mits = [
            mit("rec", "sch.recitation", "s0", 5.0, None),
            targeted(mit("adl", "sch.adloquium", "s0", 10.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        // Rows 0 (hidden tank buster), 1 and 2 (a collapsed series, 2 folded into 1).
        let hits = [12.0, 14.0, 15.0];
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        fold_hidden_rows(&mut layout, &[(1, 2)], &hits, None);
        promote_visible_homes(&mut layout, &[1].into(), &hits, None);
        let first = chip_of(&layout, 1, "adl").expect("adloquium on the series row");
        assert!(first.is_home);
        assert_eq!(badge_ids(&first), ["rec"]);
    }

    #[test]
    fn simultaneous_rows_are_all_the_first_application() {
        use crate::domain::types::Job;
        let mits = [mit("holos", "sge.holos", "s0", 5.0, None)];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        // Rows 0 and 1 share a second; row 2 is later.
        let hits = [10.0, 10.0, 20.0];
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        promote_visible_homes(&mut layout, &[0, 1, 2].into(), &hits, None);
        assert!(chip_of(&layout, 0, "holos").unwrap().is_home);
        assert!(chip_of(&layout, 1, "holos").unwrap().is_home);
        assert!(!chip_of(&layout, 2, "holos").unwrap().is_home);
    }

    #[test]
    fn a_hidden_row_does_not_swallow_the_first_application_of_its_second() {
        use crate::domain::types::Job;
        let mits = [mit("holos", "sge.holos", "s0", 5.0, None)];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        let hits = [10.0, 10.0, 20.0];
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        promote_visible_homes(&mut layout, &[1, 2].into(), &hits, None);
        assert!(chip_of(&layout, 1, "holos").unwrap().is_home);
        assert!(!chip_of(&layout, 2, "holos").unwrap().is_home);
        // Both of the second's rows hidden: the later row takes over.
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        promote_visible_homes(&mut layout, &[2].into(), &hits, None);
        assert!(chip_of(&layout, 2, "holos").unwrap().is_home);
    }

    #[test]
    fn collapsed_series_rows_at_one_second_are_all_first() {
        use crate::domain::types::Job;
        let mits = [mit("holos", "sge.holos", "s0", 4.0, None)];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        // Two series, hits at 0 and 5 (rows 0..=3 as A0, B0, A1, B1); A1 and B1 fold
        // into A0 and B0.
        let hits = [0.0, 0.0, 5.0, 5.0];
        let mut layout = build_chip_layout(&[&slot], &mits, &hits, &resolved);
        fold_hidden_rows(&mut layout, &[(0, 2), (1, 3)], &hits, None);
        promote_visible_homes(&mut layout, &[0, 1].into(), &hits, None);
        assert!(chip_of(&layout, 0, "holos").unwrap().is_home);
        assert!(chip_of(&layout, 1, "holos").unwrap().is_home);
    }

    #[test]
    fn an_unused_modifier_is_one_home_chip_without_markers() {
        use crate::domain::types::Job;
        let alone = [mit("zoe", "sge.zoe", "s0", 10.0, None)];
        let (slot, resolved) = resolved_for(Job::SGE, &alone);
        let layout = build_chip_layout(&[&slot], &alone, &[12.0, 20.0, 24.0], &resolved);
        let home = chip_of(&layout, 0, "zoe").expect("zoe home");
        assert!(home.is_home);
        assert_eq!(home.title, format!("Zoe{UNUSED_MODIFIER_NOTE}"));
        assert!(!covers_hit(&layout, 1, "zoe") && !covers_hit(&layout, 2, "zoe"));
    }

    #[test]
    fn a_used_zoe_is_a_badge_on_the_eukrasian_shield() {
        use crate::domain::types::Job;
        let mits = [
            mit("zoe", "sge.zoe", "s0", 10.0, None),
            targeted(mit("ed", "sge.eukrasian_diagnosis", "s0", 20.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[12.0, 21.0, 25.0], &resolved);
        assert!(!shown_anywhere(&layout, 3, "zoe"));
        let ed = chip_of(&layout, 1, "ed").expect("shield home");
        assert_eq!(badge_ids(&ed), ["zoe"]);
        assert!(ed.title.ends_with(" + Zoe"), "{}", ed.title);
    }

    #[test]
    fn a_zoe_added_after_its_shield_in_the_same_second_still_pairs() {
        use crate::domain::types::Job;
        let mits = [
            targeted(mit("ed", "sge.eukrasian_diagnosis", "s0", 20.0, None)),
            mit("zoe", "sge.zoe", "s0", 20.0, None),
        ];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[21.0], &resolved);
        assert!(!shown_anywhere(&layout, 1, "zoe"));
        assert_eq!(
            badge_ids(&chip_of(&layout, 0, "ed").expect("shield")),
            ["zoe"]
        );
    }

    #[test]
    fn a_zoe_used_by_pneuma_shows_nothing() {
        use crate::domain::types::Job;
        let mits = [
            mit("zoe", "sge.zoe", "s0", 10.0, None),
            mit("pn", "sge.pneuma", "s0", 20.0, None),
        ];
        let (slot, resolved) = resolved_for(Job::SGE, &mits);
        assert!(resolved
            .resolution
            .get("zoe")
            .is_some_and(|r| r.consumed_by.is_some()));
        let layout = build_chip_layout(&[&slot], &mits, &[12.0, 20.0], &resolved);
        assert!(!shown_anywhere(&layout, 2, "zoe"));
        let pneuma = chip_of(&layout, 1, "pn").expect("pneuma");
        assert!(pneuma.modifiers.is_empty());
        assert_eq!(pneuma.title, "Pneuma");
    }

    #[test]
    fn emergency_tactics_is_a_badge_on_the_adloquium_that_used_it() {
        use crate::domain::types::Job;
        let mits = [
            mit("et", "sch.emergency_tactics", "s0", 10.0, None),
            targeted(mit("adl", "sch.adloquium", "s0", 12.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[11.0, 13.0], &resolved);
        assert!(!shown_anywhere(&layout, 2, "et"));
        let adl = chip_of(&layout, 1, "adl").expect("adloquium");
        assert_eq!(badge_ids(&adl), ["et"]);
        assert!(adl.title.ends_with(" + Emergency Tactics"), "{}", adl.title);
    }

    #[test]
    fn a_follow_up_ends_its_parent_s_presence() {
        use crate::domain::types::Job;
        let mits = [
            mit("mac", "ast.macrocosmos", "s0", 10.0, None),
            mit("mic", "ast.microcosmos", "s0", 18.0, Some("mac")),
        ];
        let (slot, resolved) = resolved_for(Job::AST, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[12.0, 18.0, 22.0], &resolved);
        assert!(covers_hit(&layout, 0, "mac"));
        assert!(!covers_hit(&layout, 1, "mac"));
        assert!(!covers_hit(&layout, 2, "mac"));
    }

    #[test]
    fn an_extended_window_keeps_covering_hits_past_its_natural_end() {
        use crate::domain::types::Job;
        // Horoscope runs 10 s; Helios Conjunction at 15 moves its end to 45.
        let mits = [
            mit("hor", "ast.horoscope", "s0", 10.0, None),
            mit("hel", "ast.helios_conjunction", "s0", 15.0, None),
        ];
        let (slot, resolved) = resolved_for(Job::AST, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[30.0, 44.0, 50.0], &resolved);
        assert!(covers_hit(&layout, 0, "hor") && covers_hit(&layout, 1, "hor"));
        assert!(!covers_hit(&layout, 2, "hor"));
    }

    #[test]
    fn a_locked_out_cast_is_present_at_no_hit() {
        use crate::domain::types::Job;
        // Dissipation cannot be cast while Seraphism is active.
        let mits = [
            mit("ser", "sch.seraphism", "s0", 10.0, None),
            mit("dis", "sch.dissipation", "s0", 15.0, None),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        assert!(resolved.resolution.is_blocked("dis"));
        let layout = build_chip_layout(&[&slot], &mits, &[16.0, 20.0], &resolved);
        assert!(covers_hit(&layout, 0, "ser"));
        assert!(!covers_hit(&layout, 0, "dis") && !covers_hit(&layout, 1, "dis"));
        assert!(!layout.column_by_id.contains_key("dis"));
    }

    #[test]
    fn a_chip_carries_the_name_and_icon_of_its_form() {
        use crate::domain::types::Job;
        let mits = [
            mit("ser", "sch.seraphism", "s0", 10.0, None),
            targeted(mit("adl", "sch.adloquium", "s0", 12.0, None)),
            targeted(mit("late", "sch.adloquium", "s0", 80.0, None)),
        ];
        let (slot, resolved) = resolved_for(Job::SCH, &mits);
        let layout = build_chip_layout(&[&slot], &mits, &[13.0, 81.0], &resolved);
        let chip = |row: usize, id: &str| {
            layout
                .chips("s0", row)
                .and_then(|cells| cells.iter().flatten().find(|c| c.instance_id == id))
                .cloned()
                .expect("chip")
        };
        let formed = chip(0, "adl");
        assert_eq!(formed.name, "Manifestation");
        assert_eq!(formed.icon_candidates, vec!["Manifestation", "Adloquium"]);
        let plain = chip(1, "late");
        assert_eq!(plain.name, "Adloquium");
        assert_eq!(plain.icon_candidates, vec!["Adloquium"]);
    }

    #[test]
    fn non_overlapping_instances_reuse_a_sub_column() {
        let slot = PlayerSlot::new("s0", crate::domain::types::Job::PLD);
        let mits = [
            mit("m1", "pld.rampart", "s0", 8.0, None),
            mit("m2", "pld.rampart", "s0", 98.0, None),
        ];
        let layout = build_chip_layout(&[&slot], &mits, &[10.0, 100.0], &natural());
        assert_eq!(layout.column_by_id.get("m1"), Some(&0));
        assert_eq!(layout.column_by_id.get("m2"), Some(&0));
    }

    fn library_id(name: &str) -> String {
        crate::data::mit_library::mit_library()
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("no library type named {name}"))
            .id
            .clone()
    }

    fn tank_roster() -> Vec<PlayerSlot> {
        use crate::domain::types::Job;
        vec![
            PlayerSlot::new("s1", Job::WAR),
            PlayerSlot::new("s2", Job::PLD),
            PlayerSlot::new("s3", Job::WHM),
        ]
    }

    /// The chips of the roster slots at the `shown` indexes, with the receivers looked
    /// up over the whole roster.
    fn layout_with(
        roster: &[PlayerSlot],
        shown: &[usize],
        mits: &[MitigationInstance],
        hits: &[f64],
        threshold: Option<f64>,
    ) -> ChipLayout {
        let slots: Vec<&PlayerSlot> = shown.iter().map(|&i| &roster[i]).collect();
        build_chip_layout_evaluated(&slots, mits, hits, &natural(), None, roster, threshold)
    }

    fn home_chip(layout: &ChipLayout, slot: &str, row: usize) -> ChipInfo {
        layout
            .chips(slot, row)
            .and_then(|cells| cells.iter().flatten().find(|c| c.is_home))
            .cloned()
            .expect("a home chip")
    }

    #[test]
    fn a_tank_cooldown_on_someone_else_carries_its_receiver_even_when_hidden() {
        let roster = tank_roster();
        let mut cast = mit("m1", &library_id("Intervention"), "s2", 10.0, None);
        cast.target_slot_ids = vec!["s1".into()];
        // The receiver (s1) is not displayed.
        let layout = layout_with(&roster, &[1], &[cast], &[12.0], None);
        let chip = home_chip(&layout, "s2", 0);
        let receiver = chip.receiver.expect("a receiver");
        assert_eq!(receiver.slot_id, "s1");
        assert_eq!(
            receiver.job,
            JobOrUnset::Job(crate::domain::types::Job::WAR)
        );
        assert_eq!(receiver.label, "WAR");
        assert!(!chip.receiver_unset);
        assert!(chip.title.ends_with(" \u{2192} WAR"), "{}", chip.title);
    }

    #[test]
    fn a_receiver_shows_on_every_row_of_the_cooldown() {
        let roster = tank_roster();
        let mut cast = mit("m1", &library_id("Intervention"), "s2", 10.0, None);
        cast.target_slot_ids = vec!["s1".into()];
        let layout = layout_with(&roster, &[1], &[cast], &[12.0, 14.0], None);
        let marker = layout.chips("s2", 1).and_then(|c| c[0].clone()).unwrap();
        assert!(!marker.is_home);
        assert_eq!(marker.receiver.map(|r| r.slot_id), Some("s1".to_string()));
    }

    #[test]
    fn self_cast_and_party_cooldowns_carry_no_receiver() {
        let roster = tank_roster();
        let mut oblation = mit("m1", &library_id("Oblation"), "s2", 10.0, None);
        oblation.target_slot_ids = vec!["s2".into()];
        let shake = mit("m2", &library_id("Shake It Off"), "s1", 10.0, None);
        let layout = layout_with(&roster, &[0, 1], &[oblation, shake], &[12.0], None);
        for slot in ["s1", "s2"] {
            let chip = home_chip(&layout, slot, 0);
            assert!(chip.receiver.is_none() && !chip.receiver_unset, "{slot}");
        }
    }

    #[test]
    fn a_tank_cooldown_without_a_target_is_flagged_unset() {
        let roster = tank_roster();
        let cast = mit("m1", &library_id("Intervention"), "s2", 10.0, None);
        let layout = layout_with(&roster, &[1], &[cast], &[12.0, 14.0], None);
        let chip = home_chip(&layout, "s2", 0);
        assert!(chip.receiver.is_none() && chip.receiver_unset);
        // Coverage markers carry no receiver flag.
        let marker = layout.chips("s2", 1).and_then(|c| c[0].clone()).unwrap();
        assert!(!marker.is_home && !marker.receiver_unset);
    }

    #[test]
    fn the_lead_shows_only_beyond_the_threshold_on_home_chips() {
        let roster = tank_roster();
        let rampart = library_id("Rampart");
        let hits = [15.0, 16.0];
        let lead = |cast_at: f64, threshold: Option<f64>| {
            let layout = layout_with(
                &roster,
                &[1],
                &[mit("m1", &rampart, "s2", cast_at, None)],
                &hits,
                threshold,
            );
            let marker = layout.chips("s2", 1).and_then(|c| c[0].clone()).unwrap();
            (home_chip(&layout, "s2", 0).lead_sec, marker.lead_sec)
        };
        assert_eq!(lead(5.0, Some(5.0)), (Some(10.0), None));
        assert_eq!(lead(10.0, Some(5.0)), (None, None));
        assert_eq!(lead(9.0, Some(5.0)), (Some(6.0), None));
        assert_eq!(lead(5.0, None), (None, None));
    }

    #[test]
    fn a_gated_child_shows_no_lead() {
        let roster = tank_roster();
        let child = mit("m2", &library_id("Rampart"), "s2", 5.0, Some("m1"));
        let layout = layout_with(&roster, &[1], &[child], &[15.0], Some(5.0));
        assert_eq!(home_chip(&layout, "s2", 0).lead_sec, None);
    }

    #[test]
    fn render_items_interleave_phase_headers_with_prefixes() {
        let b = [boss("a", 5.0), boss("b", 70.0), boss("c", 80.0)];
        let sorted = sort_rows(&b);
        let phases = [phase("p1", 0.0, "Opener"), phase("p2", 60.0, "Nael")];
        let items = build_render_items(&b, &sorted, &phases);
        assert_eq!(items.len(), 5);
        assert_eq!(
            items[0],
            RenderItem::Phase {
                ordinal: 1,
                label: "P1".into(),
                name: "Opener".into()
            }
        );
        assert_eq!(
            items[1],
            RenderItem::Hit {
                source_index: 0,
                row_index: 0,
                phase_prefix: "P1: ".into()
            }
        );
        assert_eq!(
            items[2],
            RenderItem::Phase {
                ordinal: 2,
                label: "P2".into(),
                name: "Nael".into()
            }
        );
        // No phases: flat list, no prefix.
        let flat = build_render_items(&b, &sorted, &[]);
        assert_eq!(flat.len(), 3);
        assert!(
            matches!(&flat[0], RenderItem::Hit { phase_prefix, .. } if phase_prefix.is_empty())
        );
        assert_eq!(phase_head_text("P2", "Nael"), "P2: Nael");
    }

    #[test]
    fn an_intermission_is_labelled_i1_and_the_next_phase_stays_p2() {
        let b = [boss("a", 5.0), boss("b", 70.0), boss("c", 130.0)];
        let sorted = sort_rows(&b);
        let mut phases = [
            phase("p1", 0.0, "Opener"),
            phase("p2", 60.0, "Adds"),
            phase("p3", 120.0, "Burn"),
        ];
        phases[1].kind = crate::domain::types::PhaseKind::Intermission;
        let items = build_render_items(&b, &sorted, &phases);
        let heads: Vec<String> = items
            .iter()
            .filter_map(|i| match i {
                RenderItem::Phase { label, name, .. } => Some(phase_head_text(label, name)),
                _ => None,
            })
            .collect();
        assert_eq!(heads, ["P1: Opener", "I1: Adds", "P2: Burn"]);
        let prefixes: Vec<&str> = items
            .iter()
            .filter_map(|i| match i {
                RenderItem::Hit { phase_prefix, .. } => Some(phase_prefix.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(prefixes, ["P1: ", "I1: ", "P2: "]);
    }

    #[test]
    fn child_placement_offers_rows_in_the_zone_and_reanchors_via_restack() {
        // Seraph at 28 covers hit 30 (Home); Consolation at 30 (co-located on T=30).
        let mits = [
            mit("p", "sch.summon_seraph", "s2", 28.0, None),
            mit("c", "sch.consolation", "s2", 30.0, Some("p")),
        ];
        let hits = [30.0, 40.0];
        let layout_cols = HashMap::from([("c".to_string(), 1_usize)]);
        let pl = compute_child_placement(
            Some("c"),
            &mits,
            &hits,
            Some(600.0),
            &layout_cols,
            &natural(),
        )
        .expect("placement");
        assert_eq!(pl.parent_id, "p");
        assert_eq!(pl.parent_home_time, 30.0);
        assert_eq!(pl.column, 1);
        assert_eq!(pl.rows, HashSet::from([1]));
        assert_eq!(pl.effect_time_by_row.get(&1), Some(&40.0));
        assert_eq!(pl.charges.len(), 1);

        // Move the child to the 40s hit: parent un-shifts to T, child away.
        let ups = reanchor_updates(Some(&pl), 40.0);
        assert_eq!(
            ups,
            vec![
                EffectTimeEntry {
                    id: "p".into(),
                    effect_time: 30.0
                },
                EffectTimeEntry {
                    id: "c".into(),
                    effect_time: 40.0
                },
            ]
        );
        // Removing the selected child re-derives the parent without it.
        assert_eq!(
            remove_child_plan(Some(&pl), "c"),
            RemoveChildPlan::Restack(vec![EffectTimeEntry {
                id: "p".into(),
                effect_time: 30.0
            }])
        );
        assert_eq!(
            remove_child_plan(Some(&pl), "other"),
            RemoveChildPlan::Plain
        );
        assert_eq!(remove_child_plan(None, "c"), RemoveChildPlan::Plain);
    }

    #[test]
    fn child_placement_is_none_without_a_gated_selection() {
        let mits = [mit("p", "sch.summon_seraph", "s2", 28.0, None)];
        let cols = HashMap::new();
        let none = |selected| {
            compute_child_placement(selected, &mits, &[30.0], None, &cols, &natural()).is_none()
        };
        assert!(none(None));
        assert!(none(Some("")));
        assert!(none(Some("p")));
        assert!(none(Some("zz")));
    }

    #[test]
    fn cell_layout_places_slot_in_the_childs_column_or_trails() {
        let chips = vec![Some(chip("a", true)), None, Some(chip("c", false))];
        let place = |col| PlaceInfo {
            column: col,
            child_id: "c",
            effect_time: 7.0,
        };
        // Free column 1 takes the slot.
        let n = cell_layout(&chips, Some(place(1)), true);
        assert_eq!(
            n,
            vec![
                CellNode::Chip(chip("a", true)),
                CellNode::PlacementSlot { effect_time: 7.0 },
                CellNode::Chip(chip("c", false)),
            ]
        );
        // The child's own marker is replaced.
        let n = cell_layout(&chips, Some(place(2)), true);
        assert_eq!(n[2], CellNode::PlacementSlot { effect_time: 7.0 });
        // Another instance's chip is never displaced: the slot trails.
        let n = cell_layout(&chips, Some(place(0)), true);
        assert_eq!(n[0], CellNode::Chip(chip("a", true)));
        assert_eq!(
            n.last(),
            Some(&CellNode::PlacementSlot { effect_time: 7.0 })
        );
        assert_eq!(n.len(), 4);
        // Gaps render; a column past the chips pads with gaps.
        let n = cell_layout(&chips, None, true);
        assert_eq!(n[1], CellNode::Gap);
        let n = cell_layout(&[Some(chip("a", true))], Some(place(2)), true);
        assert_eq!(
            n,
            vec![
                CellNode::Chip(chip("a", true)),
                CellNode::Gap,
                CellNode::PlacementSlot { effect_time: 7.0 },
            ]
        );
    }

    #[test]
    fn cell_layout_with_markers_hidden_left_packs_home_chips() {
        let chips = vec![
            Some(chip("m", false)),
            Some(chip("a", true)),
            None,
            Some(chip("b", true)),
        ];
        let place = PlaceInfo {
            column: 3,
            child_id: "b",
            effect_time: 1.0,
        };
        assert_eq!(
            cell_layout(&chips, Some(place), false),
            vec![
                CellNode::Chip(chip("a", true)),
                CellNode::Chip(chip("b", true)),
                CellNode::PlacementSlot { effect_time: 1.0 },
            ]
        );
    }

    #[test]
    fn time_cell_commit_and_validation_follow_the_fight_length() {
        assert!(effect_time_is_valid(100.0, None));
        assert!(effect_time_is_valid(100.0, Some(100.0)));
        assert!(!effect_time_is_valid(100.5, Some(100.0)));
        assert_eq!(commit_effect_time(-5.0, Some(100.0)), 0.0);
        assert_eq!(commit_effect_time(500.0, Some(100.0)), 100.0);
        assert_eq!(commit_effect_time(-5.0, None), 0.0);
        assert_eq!(commit_effect_time(42.0, None), 42.0);
    }

    #[test]
    fn empty_row_tag_follows_the_markers_toggle() {
        let slot = PlayerSlot::new("s0", crate::domain::types::Job::PLD);
        let mits = [mit("m1", "pld.rampart", "s0", 8.0, None)];
        let layout = build_chip_layout(&[&slot], &mits, &[10.0, 20.0, 100.0], &natural());
        assert!(!row_is_mitigation_free(&[&slot], &layout, 0, true)); // Home chip
        assert!(!row_is_mitigation_free(&[&slot], &layout, 1, true)); // marker, shown
        assert!(row_is_mitigation_free(&[&slot], &layout, 1, false)); // marker, hidden
        assert!(row_is_mitigation_free(&[&slot], &layout, 2, true)); // nothing
    }

    #[test]
    fn displayed_slots_drop_hidden_ids() {
        let roster = [
            PlayerSlot::new("a", crate::domain::types::Job::PLD),
            PlayerSlot::new("b", crate::domain::types::Job::WAR),
        ];
        let hidden = HashSet::from(["a".to_string()]);
        let shown = displayed_slots(&roster, &hidden);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].id, "b");
        assert_eq!(total_columns(shown.len()), 5);
    }

    fn series_info(hit_index: usize, regular: bool) -> SeriesRowInfo {
        SeriesRowInfo {
            hit_index,
            first_id: "a".into(),
            shape: SeriesShape {
                hits: 3,
                hit_spacing_sec: 3.0,
                regular,
                span_sec: 6.0,
            },
        }
    }

    #[test]
    fn series_note_gives_count_and_interval_or_position() {
        assert_eq!(series_note(&series_info(0, true), false), "x3 / 3s");
        assert_eq!(series_note(&series_info(0, false), false), "x3");
        assert_eq!(series_note(&series_info(1, true), true), "2/3");
    }

    #[test]
    fn folding_moves_a_cast_that_starts_at_a_hidden_hit_onto_the_first_row() {
        let mut layout = ChipLayout::default();
        let rows = layout.chips_by_slot_row.entry("s".into()).or_default();
        // Row 0: the series' first hit with a cast of its own; rows 1 and 2 are hidden hits.
        rows.insert(0, vec![Some(chip("x", true))]);
        rows.insert(1, vec![Some(chip("x", false)), Some(chip("y", true))]);
        rows.insert(2, vec![Some(chip("y", false))]);
        layout.column_by_id.insert("x".into(), 0);
        layout.column_by_id.insert("y".into(), 1);
        fold_hidden_rows(&mut layout, &[(0, 1), (0, 2)], &[10.0, 13.0, 16.0], None);
        let first = layout.chips("s", 0).unwrap();
        assert_eq!(first.len(), 2);
        assert!(first[0].as_ref().unwrap().is_home);
        let y = first[1].as_ref().unwrap();
        assert_eq!(y.instance_id, "y");
        assert!(y.is_home);
        assert!(layout.chips("s", 1).is_none());
        assert!(layout.chips("s", 2).is_none());
    }

    fn ability(id: &str, tank_buster: bool) -> BossAbilityType {
        BossAbilityType {
            id: id.into(),
            name: id.into(),
            base_damage: 1.0,
            damage_type: crate::domain::types::DamageType::Magical,
            target_pattern: crate::domain::types::TargetPattern::Raidwide,
            boss_targetable: true,
            description: None,
            tank_buster: tank_buster.then_some(crate::domain::types::TankBuster {
                all_tanks: false,
                hits: 1,
                hit_spacing_sec: 3.0,
            }),
            alias: None,
            multi_hit: None,
        }
    }

    #[test]
    fn a_tank_buster_sorts_before_other_hits_of_the_same_second_only() {
        let mut aoe = boss("aoe", 10.0);
        aoe.type_id = "aoe".into();
        let mut tb = boss("tb", 10.0);
        tb.type_id = "tb".into();
        let mut early = boss("early", 5.0);
        early.type_id = "aoe".into();
        let mut tb2 = boss("tb2", 10.0);
        tb2.type_id = "tb".into();
        let b = [aoe, tb, early, tb2];
        let types = [ability("aoe", false), ability("tb", true)];
        // early, then the busters in source order, then the aoe.
        assert_eq!(sort_rows_tank_buster_first(&b, &types), vec![2, 1, 3, 0]);
        assert_eq!(sort_rows(&b), vec![2, 0, 1, 3]);
    }

    #[test]
    fn manual_expansion_overrides_the_toolbar_and_clears() {
        let mut e = SeriesExpansion::default();
        assert!(!e.is_expanded("a", false));
        assert!(e.is_expanded("a", true));
        e.toggle("a", false);
        assert!(e.is_expanded("a", false));
        assert!(e.is_expanded("a", true));
        e.toggle("b", true);
        assert!(!e.is_expanded("b", true));
        assert!(!e.is_expanded("b", false));
        // Toggling back to the toolbar state leaves no override.
        e.toggle("a", false);
        assert!(!e.is_expanded("a", false));
        e.clear();
        assert!(e.is_empty());
        assert!(e.is_expanded("b", true));
    }

    #[test]
    fn hidden_groups_follow_the_per_series_state() {
        let info = |i: usize, first: &str| SeriesRowInfo {
            hit_index: i,
            first_id: first.into(),
            ..series_info(i, true)
        };
        let series = HashMap::from([
            ("a".to_string(), info(0, "a")),
            ("a2".to_string(), info(1, "a")),
            ("b".to_string(), info(0, "b")),
            ("b2".to_string(), info(1, "b")),
        ]);
        let row_of = HashMap::from([("a", 0), ("a2", 1), ("b", 2), ("b2", 3)]);
        let mut e = SeriesExpansion::default();
        let mut g = hidden_row_groups(&series, &row_of, &e, false);
        g.sort();
        assert_eq!(g, vec![(0, 1), (2, 3)]);
        e.toggle("a", false);
        assert_eq!(hidden_row_groups(&series, &row_of, &e, false), vec![(2, 3)]);
        assert!(hit_row_listed(series.get("a2"), &e, false));
        assert!(!hit_row_listed(series.get("b2"), &e, false));
        assert!(hit_row_listed(None, &e, false));
    }

    #[test]
    fn folding_shows_the_same_ability_once_when_cast_per_hit() {
        let mut layout = ChipLayout::default();
        let rows = layout.chips_by_slot_row.entry("s".into()).or_default();
        let shield = |id: &str, home: bool| ChipInfo {
            name: "Shield".into(),
            icon_candidates: vec!["shield".into()],
            ..chip(id, home)
        };
        rows.insert(0, vec![Some(shield("g1", true))]);
        rows.insert(1, vec![Some(shield("g2", true))]);
        rows.insert(2, vec![Some(shield("g3", true))]);
        fold_hidden_rows(&mut layout, &[(0, 1), (0, 2)], &[10.0, 13.0, 16.0], None);
        let first: Vec<_> = layout.chips("s", 0).unwrap().iter().flatten().collect();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].instance_id, "g1");
    }
}
