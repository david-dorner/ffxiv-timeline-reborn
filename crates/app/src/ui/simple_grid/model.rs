//! The data the Simple grid draws, computed from a timeline by the core `logic::simple_grid`
//! functions. No GPUI here: a plain snapshot, so the live grid and the Image Share's off-screen render use the same input.

use std::{borrow::Cow, collections::HashSet};

use gpui::Hsla;

use ffxiv_timeline_core::{
    data::{mit_library::get_mit_by_id, resources::resources_for_job},
    domain::boss_ability_name::{labelled_name, AliasDisplay},
    domain::coverage::damage_per_person,
    domain::evaluate_timeline::{resolve_timeline_mits, TimelineEvaluation},
    domain::hit_series::flat_hits,
    domain::types::{effective_type, DamageType, JobOrUnset, Phase, TimelineFile},
    logic::ability_color::ability_text_color,
    logic::share_image::filter_render_items,
    logic::simple_grid::{
        build_chip_layout_evaluated, build_render_items, cell_layout, compute_child_placement,
        displayed_slots, fold_hidden_rows, hidden_row_groups, hit_row_listed, phase_head_text,
        place_for_cell, promote_visible_homes, row_is_mitigation_free, series_note, series_rows,
        sort_rows_tank_buster_first, CellNode, ChildPlacement, EvaluatedCasts, RenderItem,
        SeriesExpansion,
    },
    logic::simple_grid_columns::ColumnLayout,
    prefs::ability_colors::{AbilityColorConfig, SurfacedScheme},
    util::format_number,
};

use crate::ui::theme;

/// One Slot column head.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotHead {
    pub id: String,
    pub job: JobOrUnset,
    /// The slot's name label, or its job when it has none.
    pub label: String,
}

/// The boss ability type of a row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowAbility {
    pub name: String,
    /// The Type column shows its icon.
    pub damage_type: DamageType,
    /// Each person's damage as text: a stack's is split between its players.
    pub base_damage: String,
    /// Target-pattern colour of the Ability name, if configured.
    pub name_color: Option<Hsla>,
    /// The ability is a tank buster: the name cell carries a tint and a stripe.
    pub tank_buster: bool,
    /// Follows the name for a hit of a multi-hit ability: `x3 / 3s`, or `2/3` when every
    /// hit has its row.
    pub series_note: Option<String>,
    /// The expand / collapse state of the placement, on the row of its first hit.
    pub series_toggle: Option<SeriesToggle>,
}

/// A multi-hit placement's own expand / collapse control.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesToggle {
    /// The id of the placement's first hit, which keys the expansion.
    pub first_id: String,
    /// Whether the placement lists a row per hit.
    pub expanded: bool,
}

/// One boss ability instance row.
#[derive(Clone, Debug, PartialEq)]
pub struct GridRow {
    pub instance_id: String,
    /// Index in display order among all the boss rows (picker and placement lookups).
    pub row_index: usize,
    /// Position among the rows shown, so the zebra striping stays even when rows are
    /// left out.
    pub stripe: usize,
    pub effect_time: f64,
    /// `"P2: "` / `"I1: "` or empty.
    pub phase_prefix: String,
    /// `None` when the type is gone (the cells show an em dash and `0`).
    pub ability: Option<RowAbility>,
    /// One node list per displayed slot, in slot order.
    pub cells: Vec<Vec<CellNode>>,
    /// No chip in any displayed slot (the Image Share can drop it).
    pub empty: bool,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // rows are the common item and live in a Vec
pub enum GridItem {
    /// A phase header row: `P2: {name}` / `I1: {name}`.
    Phase {
        text: String,
    },
    Hit(GridRow),
}

/// Everything the grid body shows.
#[derive(Clone, Debug, PartialEq)]
pub struct GridModel {
    pub slots: Vec<SlotHead>,
    pub items: Vec<GridItem>,
    /// Fight End: validates / clamps the Time cells.
    pub fight_duration: Option<f64>,
    /// The selected gated child's re-anchor targets (live grid only).
    pub placement: Option<ChildPlacement>,
}

/// The display options that are not part of the document.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayOptions {
    /// The Slot column width in px.
    pub column_width: f32,
    /// Mit icon size in px.
    pub icon_size: f32,
    /// Whether Coverage markers are shown.
    pub show_coverage_markers: bool,
    /// The user's width and visibility choices for the fixed columns.
    pub columns: ColumnLayout,
    /// Whether the rows carry their expand / collapse control (the live grid; the image
    /// export has none).
    pub row_toggles: bool,
}

/// Which boss rows an Image Export holds.
#[derive(Clone, Copy, Debug)]
pub struct RowFilter<'a> {
    /// One phase (its 1-based position in the phase list), or every phase.
    pub phase_position: Option<usize>,
    /// Boss ability types whose rows are left out.
    pub hidden_type_ids: &'a HashSet<String>,
    /// Mitigation casts (instance ids) left out of the chips.
    pub hidden_mit_ids: &'a HashSet<String>,
    /// Every hit of a multi-hit ability has its own row (otherwise only the first).
    pub all_hits: bool,
    /// The placements the user opened or closed by hand against `all_hits`.
    pub expansion: &'a SeriesExpansion,
}

/// A phase id as its 1-based position in `phases`; `None` for no id or a phase that is
/// gone.
pub fn phase_position_of(phases: &[Phase], id: Option<&str>) -> Option<usize> {
    let id = id?;
    phases.iter().position(|p| p.id == id).map(|i| i + 1)
}

impl GridModel {
    /// `hidden_slot_ids` hides roster slots (same semantics as the canvas lanes);
    /// `selected_mit_id` is the selected Mit instance (placement slots appear when it is a
    /// gated child); pass `None` for a render without selection. With `evaluation` a cast
    /// is listed on the hits while one of its effects still goes (a used-up shield is
    /// gone), without it for its whole window. A `lead_threshold_sec` puts the lead time
    /// on the Home chips of casts made longer than that before the hit they cover. A
    /// `filter` holds only the boss rows it lets through (the chips of the rows kept do
    /// not change).
    #[allow(clippy::too_many_arguments)]
    pub fn build_filtered(
        timeline: &TimelineFile,
        hidden_slot_ids: &HashSet<String>,
        show_coverage_markers: bool,
        selected_mit_id: Option<&str>,
        colors: &AbilityColorConfig,
        alias_display: AliasDisplay,
        evaluation: Option<&TimelineEvaluation>,
        lead_threshold_sec: Option<f64>,
        filter: Option<RowFilter<'_>>,
    ) -> GridModel {
        let slots = displayed_slots(&timeline.roster, hidden_slot_ids);
        // One row per hit: a multi-hit ability is listed hit by hit.
        let hits = flat_hits(&timeline.boss_ability_instances);
        let series = series_rows(&timeline.boss_ability_instances);
        let no_overrides = SeriesExpansion::default();
        let (all_hits, expansion) = match filter.as_ref() {
            Some(f) => (f.all_hits, f.expansion),
            None => (true, &no_overrides),
        };
        let sorted = sort_rows_tank_buster_first(&hits, &timeline.boss_ability_types);
        let hit_times: Vec<f64> = sorted.iter().map(|&i| hits[i].effect_time).collect();
        let resolved = resolve_timeline_mits(timeline, &|id| get_mit_by_id(id), &|job| {
            resources_for_job(job)
        });
        let shown_mits: Cow<[_]> = match filter.as_ref().map(|f| f.hidden_mit_ids) {
            Some(hidden) if !hidden.is_empty() => Cow::Owned(
                timeline
                    .mitigation_instances
                    .iter()
                    .filter(|m| !hidden.contains(&m.id))
                    .cloned()
                    .collect(),
            ),
            _ => Cow::Borrowed(timeline.mitigation_instances.as_slice()),
        };
        let mut layout = build_chip_layout_evaluated(
            &slots,
            &shown_mits,
            &hit_times,
            &resolved,
            evaluation.map(|e| EvaluatedCasts {
                effects: &e.effects,
                blocked_ids: &e.blocked_ids,
            }),
            &timeline.roster,
            lead_threshold_sec,
        );
        if !(all_hits && expansion.is_empty()) {
            let row_of: std::collections::HashMap<&str, usize> = sorted
                .iter()
                .enumerate()
                .map(|(row, &i)| (hits[i].id.as_str(), row))
                .collect();
            let groups = hidden_row_groups(&series, &row_of, expansion, all_hits);
            fold_hidden_rows(&mut layout, &groups, &hit_times, lead_threshold_sec);
        }
        let render_items = build_render_items(&hits, &sorted, &timeline.phases);
        let render_items = match filter {
            Some(f) => filter_render_items(
                render_items,
                &hits,
                &timeline.phases,
                f.phase_position,
                f.hidden_type_ids,
            ),
            None => render_items,
        };
        // A cast's first application is attributed to the first row that is shown.
        let shown_rows: HashSet<usize> = render_items
            .iter()
            .filter_map(|item| match item {
                RenderItem::Hit {
                    source_index,
                    row_index,
                    ..
                } if hit_row_listed(series.get(&hits[*source_index].id), expansion, all_hits) => {
                    Some(*row_index)
                }
                _ => None,
            })
            .collect();
        promote_visible_homes(&mut layout, &shown_rows, &hit_times, lead_threshold_sec);
        let fight = Some(timeline.metadata.fight_duration_sec);
        let placement = compute_child_placement(
            selected_mit_id,
            &timeline.mitigation_instances,
            &hit_times,
            fight,
            &layout.column_by_id,
            &resolved,
        );
        let mut next_stripe = 0;
        let items: Vec<GridItem> = render_items
            .into_iter()
            .filter_map(|item| match item {
                RenderItem::Phase { label, name, .. } => Some(GridItem::Phase {
                    text: phase_head_text(&label, &name),
                }),
                RenderItem::Hit {
                    source_index,
                    row_index,
                    phase_prefix,
                } => {
                    let inst = &hits[source_index];
                    let info = series.get(&inst.id);
                    if !hit_row_listed(info, expansion, all_hits) {
                        return None;
                    }
                    let ability = timeline
                        .boss_ability_types
                        .iter()
                        .find(|t| t.id == inst.type_id)
                        .map(|declared| {
                            // This row's own values: the type's, with the placement's
                            // overrides applied.
                            let t = effective_type(inst, declared);
                            RowAbility {
                                name: labelled_name(
                                    inst.label.as_deref(),
                                    &t.name,
                                    t.alias.as_deref(),
                                    alias_display,
                                ),
                                damage_type: t.damage_type,
                                base_damage: format_number(damage_per_person(
                                    inst,
                                    declared,
                                    &timeline.roster,
                                )),
                                name_color: ability_text_color(
                                    t.damage_type,
                                    t.target_pattern,
                                    SurfacedScheme::TargetPattern,
                                    colors,
                                )
                                .and_then(theme::parse_hex_color),
                                tank_buster: t.tank_buster.is_some(),
                                series_note: info.map(|i| {
                                    series_note(i, expansion.is_expanded(&i.first_id, all_hits))
                                }),
                                series_toggle: info
                                    .filter(|i| i.hit_index == 0 && i.shape.hits > 1)
                                    .map(|i| SeriesToggle {
                                        first_id: i.first_id.clone(),
                                        expanded: expansion.is_expanded(&i.first_id, all_hits),
                                    }),
                            }
                        });
                    let cells = slots
                        .iter()
                        .map(|slot| {
                            let chips = layout.chips(&slot.id, row_index).unwrap_or(&[]);
                            let place = place_for_cell(placement.as_ref(), &slot.id, row_index);
                            cell_layout(chips, place, show_coverage_markers)
                        })
                        .collect();
                    let stripe = next_stripe;
                    next_stripe += 1;
                    Some(GridItem::Hit(GridRow {
                        instance_id: inst.id.clone(),
                        row_index,
                        stripe,
                        effect_time: inst.effect_time,
                        phase_prefix,
                        ability,
                        cells,
                        empty: row_is_mitigation_free(
                            &slots,
                            &layout,
                            row_index,
                            show_coverage_markers,
                        ),
                    }))
                }
            })
            .collect();
        let items = drop_empty_phase_heads(items);
        GridModel {
            slots: slots
                .iter()
                .map(|s| SlotHead {
                    id: s.id.clone(),
                    job: s.job,
                    label: s
                        .name_label
                        .clone()
                        .unwrap_or_else(|| s.job.as_str().to_string()),
                })
                .collect(),
            items,
            fight_duration: fight,
            placement,
        }
    }
}

/// Drops each phase header that no listed row follows (the later hits of a collapsed
/// series sit in a phase of their own while their first row is in another).
fn drop_empty_phase_heads(items: Vec<GridItem>) -> Vec<GridItem> {
    let mut kept = Vec::with_capacity(items.len());
    let mut pending: Option<GridItem> = None;
    for item in items {
        match item {
            GridItem::Phase { .. } => pending = Some(item),
            GridItem::Hit(_) => {
                kept.extend(pending.take());
                kept.push(item);
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffxiv_timeline_core::{
        domain::types::{BossAbilityInstance, BossAbilityType, Phase, TargetPattern},
        persistence::serialize::new_timeline,
    };

    /// The model of `tl` with no lead time and no row filter.
    fn build(
        tl: &TimelineFile,
        hidden_slot_ids: &HashSet<String>,
        show_coverage_markers: bool,
        selected_mit_id: Option<&str>,
        colors: &AbilityColorConfig,
        alias_display: AliasDisplay,
        evaluation: Option<&TimelineEvaluation>,
    ) -> GridModel {
        GridModel::build_filtered(
            tl,
            hidden_slot_ids,
            show_coverage_markers,
            selected_mit_id,
            colors,
            alias_display,
            evaluation,
            None,
            None,
        )
    }

    fn boss_type(id: &str, name: &str) -> BossAbilityType {
        BossAbilityType {
            id: id.into(),
            name: name.into(),
            base_damage: 62000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    fn boss_instance(id: &str, type_id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.into(),
            type_id: type_id.into(),
            effect_time: t,
            target_slot_ids: Vec::new(),
            no_full_heal_slot_ids: Vec::new(),
            observed_damage: Vec::new(),
            overrides: Default::default(),
            label: None,
            series: None,
        }
    }

    #[test]
    fn rows_sort_by_time_with_phase_headers_and_prefixes() {
        let mut tl = new_timeline("t");
        tl.boss_ability_types = vec![boss_type("ty", "Void Cleave")];
        tl.boss_ability_instances = vec![
            boss_instance("late", "ty", 90.0),
            boss_instance("early", "ty", 10.0),
        ];
        tl.phases = vec![
            Phase {
                id: "p1".into(),
                start_time: 0.0,
                name: "Opener".into(),
                kind: Default::default(),
            },
            Phase {
                id: "p2".into(),
                start_time: 60.0,
                name: "Adds".into(),
                kind: Default::default(),
            },
        ];
        let model = build(
            &tl,
            &HashSet::new(),
            true,
            None,
            &AbilityColorConfig::default(),
            AliasDisplay::Official,
            None,
        );
        let kinds: Vec<String> = model
            .items
            .iter()
            .map(|i| match i {
                GridItem::Phase { text } => text.clone(),
                GridItem::Hit(r) => format!("{}{}", r.phase_prefix, r.instance_id),
            })
            .collect();
        assert_eq!(kinds, ["P1: Opener", "P1: early", "P2: Adds", "P2: late"]);
        assert_eq!(model.slots.len(), 8);
        assert!(matches!(&model.items[1], GridItem::Hit(r) if r.empty && r.cells.len() == 8));
    }

    #[test]
    fn rows_show_the_placements_own_values_and_the_alias_setting() {
        let mut tl = new_timeline("t");
        let mut ty = boss_type("ty", "Void Cleave");
        ty.alias = Some("Cleave".into());
        tl.boss_ability_types = vec![ty];
        let mut changed = boss_instance("b", "ty", 20.0);
        changed.overrides.base_damage = Some(99000.0);
        changed.overrides.damage_type = Some(DamageType::Physical);
        tl.boss_ability_instances = vec![boss_instance("a", "ty", 10.0), changed];
        let rows = |mode| {
            build(
                &tl,
                &HashSet::new(),
                true,
                None,
                &AbilityColorConfig::default(),
                mode,
                None,
            )
            .items
            .into_iter()
            .filter_map(|i| match i {
                GridItem::Hit(r) => r.ability,
                GridItem::Phase { .. } => None,
            })
            .collect::<Vec<_>>()
        };
        let aliased = rows(AliasDisplay::Alias);
        assert_eq!(aliased[0].name, "Cleave");
        assert_eq!(aliased[0].base_damage, format_number(62000.0));
        assert_eq!(aliased[1].base_damage, format_number(99000.0));
        assert_eq!(aliased[1].damage_type, DamageType::Physical);
        assert_eq!(rows(AliasDisplay::Official)[0].name, "Void Cleave");
        assert_eq!(
            rows(AliasDisplay::AliasWithOfficial)[0].name,
            "Cleave (Void Cleave)"
        );
    }

    #[test]
    fn hidden_slots_are_dropped_and_missing_types_have_no_ability() {
        let mut tl = new_timeline("t");
        tl.boss_ability_instances = vec![boss_instance("a", "gone", 5.0)];
        let hidden: HashSet<String> = [tl.roster[0].id.clone()].into();
        let model = build(
            &tl,
            &hidden,
            true,
            None,
            &AbilityColorConfig::default(),
            AliasDisplay::Official,
            None,
        );
        assert_eq!(model.slots.len(), 7);
        let GridItem::Hit(row) = &model.items[0] else {
            panic!("a hit row");
        };
        assert!(row.ability.is_none());
        assert_eq!(row.cells.len(), 7);
    }

    #[test]
    fn filtered_rows_keep_their_index_and_stripe_evenly() {
        let mut tl = new_timeline("t");
        tl.boss_ability_types = vec![boss_type("keep", "Keep"), boss_type("drop", "Drop")];
        tl.boss_ability_instances = vec![
            boss_instance("a", "keep", 10.0),
            boss_instance("b", "drop", 20.0),
            boss_instance("c", "keep", 30.0),
            boss_instance("d", "keep", 40.0),
        ];
        let hidden_types: HashSet<String> = ["drop".to_string()].into();
        let none = HashSet::new();
        let model = GridModel::build_filtered(
            &tl,
            &none,
            true,
            None,
            &AbilityColorConfig::default(),
            AliasDisplay::Official,
            None,
            None,
            Some(RowFilter {
                phase_position: None,
                hidden_type_ids: &hidden_types,
                hidden_mit_ids: &none,
                all_hits: true,
                expansion: &SeriesExpansion::default(),
            }),
        );
        let rows: Vec<(&str, usize, usize)> = model
            .items
            .iter()
            .filter_map(|i| match i {
                GridItem::Hit(r) => Some((r.instance_id.as_str(), r.row_index, r.stripe)),
                GridItem::Phase { .. } => None,
            })
            .collect();
        assert_eq!(rows, [("a", 0, 0), ("c", 2, 1), ("d", 3, 2)]);
    }

    #[test]
    fn a_phase_header_is_dropped_when_only_collapsed_hits_are_in_it() {
        use ffxiv_timeline_core::domain::types::{HitSeries, SeriesHit};
        let mut tl = new_timeline("t");
        tl.boss_ability_types = vec![boss_type("ty", "Void Cleave")];
        let mut inst = boss_instance("a", "ty", 58.0);
        inst.series = Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: ["a", "b", "c"]
                .into_iter()
                .map(|id| SeriesHit {
                    id: id.into(),
                    ..Default::default()
                })
                .collect(),
        });
        tl.boss_ability_instances = vec![inst];
        tl.phases = ["p1", "p2"]
            .iter()
            .enumerate()
            .map(|(i, id)| Phase {
                id: (*id).into(),
                start_time: 60.0 * i as f64,
                name: (*id).into(),
                kind: Default::default(),
            })
            .collect();
        let none = HashSet::new();
        let model = GridModel::build_filtered(
            &tl,
            &none,
            true,
            None,
            &AbilityColorConfig::default(),
            AliasDisplay::Official,
            None,
            None,
            Some(RowFilter {
                phase_position: Some(2),
                hidden_type_ids: &none,
                hidden_mit_ids: &none,
                all_hits: false,
                expansion: &SeriesExpansion::default(),
            }),
        );
        assert!(model.items.is_empty());
    }

    #[test]
    fn a_phase_id_is_its_position_or_nothing() {
        let phase = |id: &str| Phase {
            id: id.into(),
            start_time: 0.0,
            name: id.into(),
            kind: Default::default(),
        };
        let phases = [phase("a"), phase("b")];
        assert_eq!(phase_position_of(&phases, Some("b")), Some(2));
        assert_eq!(phase_position_of(&phases, Some("gone")), None);
        assert_eq!(phase_position_of(&phases, None), None);
    }

    #[test]
    fn a_series_is_one_row_with_its_count_and_interval_unless_every_hit_is_shown() {
        use ffxiv_timeline_core::domain::types::{HitSeries, SeriesHit};
        let mut tl = new_timeline("t");
        tl.boss_ability_types = vec![boss_type("ty", "Void Cleave")];
        let mut inst = boss_instance("a", "ty", 10.0);
        inst.series = Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: ["a", "b", "c"]
                .into_iter()
                .map(|id| SeriesHit {
                    id: id.into(),
                    ..Default::default()
                })
                .collect(),
        });
        tl.boss_ability_instances = vec![inst];
        let none = HashSet::new();
        let rows_with =
            |all_hits: bool, expansion: &SeriesExpansion| -> Vec<(String, Option<String>)> {
                GridModel::build_filtered(
                    &tl,
                    &none,
                    true,
                    None,
                    &AbilityColorConfig::default(),
                    AliasDisplay::Official,
                    None,
                    None,
                    Some(RowFilter {
                        phase_position: None,
                        hidden_type_ids: &none,
                        hidden_mit_ids: &none,
                        all_hits,
                        expansion,
                    }),
                )
                .items
                .iter()
                .filter_map(|i| match i {
                    GridItem::Hit(r) => Some((
                        r.instance_id.clone(),
                        r.ability.as_ref().and_then(|a| a.series_note.clone()),
                    )),
                    GridItem::Phase { .. } => None,
                })
                .collect()
            };
        let rows = |all_hits: bool| rows_with(all_hits, &SeriesExpansion::default());
        assert_eq!(
            rows(false),
            [("a".to_string(), Some("x3 / 3s".to_string()))]
        );
        let all = rows(true);
        assert_eq!(all.len(), 3);
        assert_eq!(all[2], ("c".to_string(), Some("3/3".to_string())));
        // One placement opened by hand while the toolbar says First.
        let mut opened = SeriesExpansion::default();
        opened.toggle("a", false);
        assert_eq!(rows_with(false, &opened).len(), 3);
        // And closed by hand while the toolbar says All.
        let mut closed = SeriesExpansion::default();
        closed.toggle("a", true);
        assert_eq!(rows_with(true, &closed).len(), 1);
    }
}
