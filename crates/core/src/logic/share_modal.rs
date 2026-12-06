//! The pure parts of the Share modal: resolving the loaded timeline to the
//! scalars the Share renderer takes, the Discord length limit,
//! the phase quick-fill and the From / To range rules.

use std::collections::{HashMap, HashSet};

use super::mit_bar::bar_name;
use super::mit_display::{modifier_show, non_group_mit_ids, tank_buster_type_ids, ModifierShow};
use super::share_markdown::{
    escape_markdown, PhaseBoundary, ShareInput, ShareMit, ShareOptions, ShareRow, ShareSlice,
    ShareSlot,
};
use super::simple_grid::{
    cast_note, chip_receiver, lead_seconds, rising_rhythm_stacks, series_note, series_rows,
    UNUSED_MODIFIER_NOTE,
};
use crate::data::mit_library::get_mit_by_id;
use crate::data::resources::resources_for_job;
use crate::domain::boss_ability_name::labelled_name;
use crate::domain::coverage::damage_per_person;
use crate::domain::evaluate_timeline::resolve_timeline_mits;
use crate::domain::hit_series::flat_hits;
use crate::domain::mit_windows::resolved_presence_seconds;
use crate::domain::phases::phase_labels;
use crate::domain::types::{effective_type, Phase, TimelineFile};
use crate::util::utf16_len;

/// Discord's per-message character limit.
pub const CHAR_LIMIT: usize = 2000;

/// Length of the rendered digest, counted in UTF-16 units.
pub fn markdown_length(markdown: &str) -> usize {
    utf16_len(markdown)
}

/// Whether a digest of this length exceeds [`CHAR_LIMIT`].
pub fn is_over_limit(length: usize) -> bool {
    length > CHAR_LIMIT
}

/// The footer count text: `{length} / 2000`, plus the warning when over.
pub fn count_label(length: usize) -> String {
    let warn = if is_over_limit(length) {
        " \u{26A0} over Discord's per-message limit"
    } else {
        ""
    };
    format!("{length} / {CHAR_LIMIT}{warn}")
}

/// The initial slice: the whole fight.
pub fn whole_fight_slice(timeline: &TimelineFile) -> ShareSlice {
    ShareSlice {
        from_sec: 0.0,
        to_sec: timeline.metadata.fight_duration_sec,
    }
}

/// Slots / rows / mits resolved to scalars for the renderer. `hidden_slot_ids` is the
/// view's hidden lanes; they are dropped unless `options.include_hidden_slots`. Boss
/// ability names are shown as `options.alias_display` says; each row is one hit with
/// its placement's own damage, type and pattern. The options also leave out tank
/// busters and the casts that are not group mitigation. A cast on someone else (a
/// tank's cooldown) names its receiver, and with `options.show_lead_time` a cast made
/// more than `lead_threshold_sec` ahead of its first hit says how long.
pub fn build_share_input(
    timeline: &TimelineFile,
    hidden_slot_ids: &HashSet<String>,
    slice: ShareSlice,
    options: ShareOptions,
    lead_threshold_sec: f64,
) -> ShareInput {
    let alias_display = options.alias_display;
    let type_by_id: HashMap<&str, _> = timeline
        .boss_ability_types
        .iter()
        .map(|t| (t.id.as_str(), t))
        .collect();
    let displayed: Vec<_> = timeline
        .roster
        .iter()
        .filter(|s| options.include_hidden_slots || !hidden_slot_ids.contains(&s.id))
        .collect();
    let displayed_ids: HashSet<&str> = displayed.iter().map(|s| s.id.as_str()).collect();

    let hits = flat_hits(&timeline.boss_ability_instances);
    let series = series_rows(&timeline.boss_ability_instances);
    let busters = if options.hide_tank_busters {
        tank_buster_type_ids(&timeline.boss_ability_types)
    } else {
        HashSet::new()
    };
    // effect_time asc, insertion order as the tiebreak (a stable sort by time alone).
    let mut ordered: Vec<_> = hits
        .iter()
        .filter(|i| type_by_id.contains_key(i.type_id.as_str()) && !busters.contains(&i.type_id))
        .collect();
    ordered.sort_by(|a, b| a.effect_time.total_cmp(&b.effect_time));
    let row_of: HashMap<&str, usize> = ordered
        .iter()
        .enumerate()
        .map(|(row, inst)| (inst.id.as_str(), row))
        .collect();
    let rows = ordered
        .iter()
        .filter_map(|inst| {
            let declared = type_by_id.get(inst.type_id.as_str())?;
            let ty = effective_type(inst, declared);
            let info = series.get(&inst.id);
            Some(ShareRow {
                effect_time: inst.effect_time,
                name: labelled_name(
                    inst.label.as_deref(),
                    &ty.name,
                    ty.alias.as_deref(),
                    alias_display,
                ),
                damage_type: ty.damage_type.as_str().to_string(),
                target_pattern: if ty.tank_buster.is_some() {
                    format!("{} tank buster", ty.target_pattern.as_str())
                } else {
                    ty.target_pattern.as_str().to_string()
                },
                base_damage: damage_per_person(inst, declared, &timeline.roster),
                series_note: info.map(|i| series_note(i, options.all_hits)),
                folds_into: info
                    .filter(|i| i.hit_index > 0)
                    .and_then(|i| row_of.get(i.first_id.as_str()).copied()),
            })
        })
        .collect();

    // Only the listed rows count: a hidden tank buster is not a hit the digest shows.
    let hit_times: Vec<f64> = ordered.iter().map(|i| i.effect_time).collect();
    let non_group = if options.group_mitigation_only {
        non_group_mit_ids(&timeline.roster, &timeline.mitigation_instances)
    } else {
        HashSet::new()
    };
    let resolved = resolve_timeline_mits(timeline, &|id| get_mit_by_id(id), &|job| {
        resources_for_job(job)
    });
    // A modifier cast a cast used is named after that cast instead of listed itself.
    let mut modifiers_by_consumer: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut shows: HashMap<&str, ModifierShow> = HashMap::new();
    for m in &timeline.mitigation_instances {
        let Some(ty) = get_mit_by_id(&m.type_id).filter(|_| !resolved.is_blocked(&m.id)) else {
            continue;
        };
        let Some(show) = modifier_show(m, ty, &resolved.resolution, &timeline.mitigation_instances)
        else {
            continue;
        };
        if let ModifierShow::Badge(consumer_id) = show {
            modifiers_by_consumer
                .entry(consumer_id)
                .or_default()
                .push(bar_name(ty, resolved.resolution.get(&m.id)));
        }
        shows.insert(m.id.as_str(), show);
    }
    let mits = timeline
        .mitigation_instances
        .iter()
        .filter(|m| displayed_ids.contains(m.player_slot_id.as_str()))
        .filter(|m| !resolved.is_blocked(&m.id) && !non_group.contains(&m.id))
        .filter_map(|m| {
            let ty = get_mit_by_id(&m.type_id)?;
            let show = shows.get(m.id.as_str()).copied();
            if matches!(show, Some(ModifierShow::Badge(_) | ModifierShow::Hidden)) {
                return None;
            }
            let mut duration_sec = resolved_presence_seconds(&resolved.windows, m, ty);
            let first_hit = hit_times
                .iter()
                .copied()
                .filter(|&t| t >= m.effect_time && t <= m.effect_time + duration_sec)
                .min_by(f64::total_cmp);
            let mut note = cast_note(m, ty, resolved.windows.instance.get(&m.id));
            if show == Some(ModifierShow::Unused) {
                // Listed once: its window is cut back to the first hit it reaches.
                if let Some(first_hit) = first_hit {
                    duration_sec = first_hit - m.effect_time;
                }
                note.push_str(UNUSED_MODIFIER_NOTE);
            }
            if let Some(n) = rising_rhythm_stacks(
                m,
                ty,
                resolved.resolution.get(&m.id),
                &timeline.mitigation_instances,
            ) {
                note.push_str(&format!(
                    " ({n} {})",
                    if n == 1 { "stack" } else { "stacks" }
                ));
            }
            for name in modifiers_by_consumer
                .get(m.id.as_str())
                .into_iter()
                .flatten()
            {
                note.push_str(&format!(" (+{})", escape_markdown(name)));
            }
            match chip_receiver(m, ty, &timeline.roster) {
                (Some(r), _) => note.push_str(&format!(" \u{2192} {}", escape_markdown(&r.label))),
                (None, true) => note.push_str(" \u{2192} ?"),
                (None, false) => {}
            }
            let lead = (options.show_lead_time && m.parent_instance_id.is_none())
                .then_some(lead_threshold_sec)
                .and_then(|threshold| lead_seconds(m.effect_time, first_hit?, threshold));
            if let Some(lead) = lead {
                note.push_str(&format!(" (-{}s)", lead.round()));
            }
            Some(ShareMit {
                slot_id: m.player_slot_id.clone(),
                name: bar_name(ty, resolved.resolution.get(&m.id)).to_string(),
                note,
                effect_time: m.effect_time,
                duration_sec,
            })
        })
        .collect();

    ShareInput {
        fight_name: timeline.metadata.name.clone(),
        boss_name: timeline.metadata.boss_name.clone(),
        fight_duration_sec: timeline.metadata.fight_duration_sec,
        phase_boundaries: timeline
            .phases
            .iter()
            .zip(phase_labels(&timeline.phases))
            .map(|(p, label)| PhaseBoundary {
                start_time: p.start_time,
                label: label.prefix(),
                name: p.name.clone(),
            })
            .collect(),
        slots: displayed
            .iter()
            .map(|s| ShareSlot {
                id: s.id.clone(),
                job: s.job.as_str().to_string(),
                name_label: s.name_label.clone(),
            })
            .collect(),
        rows,
        mits,
        slice,
        options,
    }
}

/// The slice covering phase `n`, up to one second before the next phase (or
/// the fight end for the last one).
pub fn pick_phase_slice(phases: &[Phase], n: usize, fight_duration_sec: f64) -> ShareSlice {
    let start = phases.get(n).map_or(0.0, |p| p.start_time);
    let to = phases
        .get(n + 1)
        .map_or(fight_duration_sec, |next| next.start_time - 1.0);
    ShareSlice {
        from_sec: start,
        to_sec: to,
    }
}

/// The phase choice that shows `slice`: 0 for the whole fight, `n + 1` for phase `n`
/// (its [`pick_phase_slice`]), and `phases.len() + 1` for any other range.
pub fn phase_choice(phases: &[Phase], slice: ShareSlice, fight_duration_sec: f64) -> usize {
    if slice.from_sec <= 0.0 && slice.to_sec >= fight_duration_sec {
        return 0;
    }
    (0..phases.len())
        .find(|&n| pick_phase_slice(phases, n, fight_duration_sec) == slice)
        .map_or(phases.len() + 1, |n| n + 1)
}

/// The phase-pick button label of the phase at index `n`: `P2: {name}` / `I1: {name}`.
pub fn phase_pick_label(n: usize, phases: &[Phase]) -> String {
    format!("{}: {}", phase_labels(phases)[n].prefix(), phases[n].name)
}

/// From field validity: `n >= 0 && n <= slice.to_sec`.
pub fn validate_from(n: f64, slice: ShareSlice) -> bool {
    n >= 0.0 && n <= slice.to_sec
}

/// From field commit: `max(0, min(n, to_sec))`.
pub fn commit_from(n: f64, slice: ShareSlice) -> ShareSlice {
    ShareSlice {
        from_sec: n.min(slice.to_sec).max(0.0),
        to_sec: slice.to_sec,
    }
}

/// To field validity: `n <= fight_duration_sec && n >= slice.from_sec`.
pub fn validate_to(n: f64, slice: ShareSlice, fight_duration_sec: f64) -> bool {
    n <= fight_duration_sec && n >= slice.from_sec
}

/// To field commit: `min(fight_duration_sec, max(n, from_sec))`.
pub fn commit_to(n: f64, slice: ShareSlice, fight_duration_sec: f64) -> ShareSlice {
    ShareSlice {
        from_sec: slice.from_sec,
        to_sec: fight_duration_sec.min(n.max(slice.from_sec)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::boss_ability_name::AliasDisplay;

    /// The options with the official names and no lead time, as most tests want them.
    fn share_opts(options: ShareOptions) -> ShareOptions {
        ShareOptions {
            alias_display: AliasDisplay::Official,
            show_lead_time: false,
            ..options
        }
    }
    use crate::domain::types::{
        BossAbilityInstance, BossAbilityType, DamageType, Job, TargetPattern,
    };
    use crate::logic::share_markdown::render_share_markdown;
    use crate::persistence::serialize::new_timeline;

    fn phase(id: &str, start: f64, name: &str) -> Phase {
        Phase {
            id: id.into(),
            start_time: start,
            name: name.into(),
            kind: Default::default(),
        }
    }

    fn slice(from: f64, to: f64) -> ShareSlice {
        ShareSlice {
            from_sec: from,
            to_sec: to,
        }
    }

    fn boss_type(id: &str, name: &str) -> BossAbilityType {
        BossAbilityType {
            id: id.into(),
            name: name.into(),
            base_damage: 80000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    fn boss_inst(id: &str, type_id: &str, t: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.into(),
            type_id: type_id.into(),
            effect_time: t,
            target_slot_ids: vec![],
            no_full_heal_slot_ids: vec![],
            observed_damage: vec![],
            overrides: Default::default(),
            label: None,
            series: None,
        }
    }

    #[test]
    fn count_label_warns_only_over_the_limit() {
        assert_eq!(count_label(0), "0 / 2000");
        assert_eq!(count_label(2000), "2000 / 2000");
        assert_eq!(
            count_label(2001),
            "2001 / 2000 \u{26A0} over Discord's per-message limit"
        );
        assert!(!is_over_limit(2000) && is_over_limit(2001));
    }

    #[test]
    fn the_phase_choice_follows_the_slice() {
        let phases = [phase("a", 0.0, "One"), phase("b", 60.0, "Two")];
        let whole = slice(0.0, 300.0);
        assert_eq!(phase_choice(&phases, whole, 300.0), 0);
        assert_eq!(phase_choice(&phases, slice(0.0, 59.0), 300.0), 1);
        assert_eq!(phase_choice(&phases, slice(60.0, 300.0), 300.0), 2);
        assert_eq!(phase_choice(&phases, slice(10.0, 40.0), 300.0), 3);
    }

    #[test]
    fn markdown_length_counts_utf16_units() {
        assert_eq!(markdown_length("abc"), 3);
        // U+1F600 is two UTF-16 units.
        assert_eq!(markdown_length("\u{1F600}"), 2);
        assert_eq!(markdown_length("\u{26A0}"), 1);
    }

    #[test]
    fn pick_phase_runs_to_one_second_before_the_next_phase() {
        let phases = [
            phase("a", 0.0, "One"),
            phase("b", 60.0, "Two"),
            phase("c", 150.0, "Three"),
        ];
        assert_eq!(pick_phase_slice(&phases, 0, 300.0), slice(0.0, 59.0));
        assert_eq!(pick_phase_slice(&phases, 1, 300.0), slice(60.0, 149.0));
        assert_eq!(pick_phase_slice(&phases, 2, 300.0), slice(150.0, 300.0));
        assert_eq!(phase_pick_label(1, &phases), "P2: Two");
    }

    #[test]
    fn from_field_rules() {
        let s = slice(10.0, 100.0);
        assert!(validate_from(0.0, s) && validate_from(100.0, s));
        assert!(!validate_from(-1.0, s) && !validate_from(100.5, s));
        assert_eq!(commit_from(50.0, s), slice(50.0, 100.0));
        assert_eq!(commit_from(500.0, s), slice(100.0, 100.0));
        assert_eq!(commit_from(-5.0, s), slice(0.0, 100.0));
    }

    #[test]
    fn to_field_rules() {
        let s = slice(10.0, 100.0);
        assert!(validate_to(10.0, s, 300.0) && validate_to(300.0, s, 300.0));
        assert!(!validate_to(9.0, s, 300.0) && !validate_to(301.0, s, 300.0));
        assert_eq!(commit_to(200.0, s, 300.0), slice(10.0, 200.0));
        assert_eq!(commit_to(500.0, s, 300.0), slice(10.0, 300.0));
        assert_eq!(commit_to(2.0, s, 300.0), slice(10.0, 10.0));
    }

    #[test]
    fn rows_sort_by_time_then_insertion_and_drop_unknown_types() {
        let mut tl = new_timeline("Fight");
        tl.boss_ability_types = vec![boss_type("t1", "Alpha"), boss_type("t2", "Beta")];
        tl.boss_ability_instances = vec![
            boss_inst("i1", "t2", 30.0),
            boss_inst("i2", "t1", 10.0),
            boss_inst("i3", "missing", 15.0),
            boss_inst("i4", "t1", 30.0),
        ];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let names: Vec<_> = input
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.effect_time))
            .collect();
        assert_eq!(
            names,
            vec![("Alpha", 10.0), ("Beta", 30.0), ("Alpha", 30.0)]
        );
        assert_eq!(input.rows[0].damage_type, "magical");
        assert_eq!(input.rows[0].target_pattern, "raidwide");
    }

    #[test]
    fn hidden_slots_are_dropped_unless_included() {
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::PLD.into();
        tl.roster[1].job = Job::WHM.into();
        tl.roster[1].name_label = Some("Healer".into());
        let hidden: HashSet<String> = [tl.roster[0].id.clone()].into_iter().collect();

        let mut opts = ShareOptions::default();
        let input = build_share_input(&tl, &hidden, whole_fight_slice(&tl), share_opts(opts), 0.0);
        assert_eq!(input.slots.len(), 7);
        assert!(input.slots.iter().all(|s| s.id != tl.roster[0].id));
        assert_eq!(input.slots[0].job, "WHM");
        assert_eq!(input.slots[0].name_label.as_deref(), Some("Healer"));

        opts.include_hidden_slots = true;
        let input = build_share_input(&tl, &hidden, whole_fight_slice(&tl), share_opts(opts), 0.0);
        assert_eq!(input.slots.len(), 8);
        assert_eq!(input.slots[0].job, "PLD");
        assert_eq!(input.slots[0].name_label, None);
    }

    #[test]
    fn phases_and_metadata_carry_through_to_the_renderer() {
        let mut tl = new_timeline("My Fight");
        tl.metadata.boss_name = "Boss".into();
        tl.metadata.fight_duration_sec = 120.0;
        tl.phases = vec![phase("a", 0.0, "Intro"), phase("b", 60.0, "Burn")];
        tl.boss_ability_types = vec![boss_type("t1", "Alpha")];
        tl.boss_ability_instances = vec![boss_inst("i1", "t1", 10.0), boss_inst("i2", "t1", 70.0)];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        assert_eq!(input.fight_name, "My Fight");
        assert_eq!(input.fight_duration_sec, 120.0);
        assert_eq!(input.phase_boundaries.len(), 2);
        assert_eq!(input.phase_boundaries[1].name, "Burn");
        let md = render_share_markdown(&input);
        assert!(md.starts_with("**My Fight — Boss**"), "{md}");
    }

    #[test]
    fn mit_durations_use_the_active_window_and_hidden_slot_mits_are_dropped() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        tl.roster[1].job = Job::PLD.into();
        let mit = |id: &str, type_id: &str, slot: &str, held: Option<f64>| MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: slot.into(),
            effect_time: 12.0,
            held_duration_seconds: held,
            ..MitigationInstance::default()
        };
        let (s0, s1, s2) = (
            tl.roster[0].id.clone(),
            tl.roster[1].id.clone(),
            tl.roster[2].id.clone(),
        );
        tl.mitigation_instances = vec![
            mit("a", "sch.sacred_soil", &s0, None),
            // A held ability: the instance's held duration wins over the type's floor.
            mit("b", "pld.passage_of_arms", &s1, Some(9.0)),
            mit("c", "sch.sacred_soil", &s2, None),
            mit("d", "no.such_mit", &s0, None),
        ];
        let hidden: HashSet<String> = [s2.clone()].into_iter().collect();
        let input = build_share_input(
            &tl,
            &hidden,
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let got: Vec<_> = input
            .mits
            .iter()
            .map(|m| (m.slot_id.as_str(), m.name.as_str(), m.duration_sec))
            .collect();
        assert_eq!(
            got,
            vec![
                (s0.as_str(), "Sacred Soil", 15.0),
                (s1.as_str(), "Passage of Arms", 9.0)
            ]
        );
    }

    #[test]
    fn a_cast_on_someone_else_names_its_receiver_and_a_long_lead_its_seconds() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::WAR.into();
        tl.roster[1].job = Job::PLD.into();
        let (s0, s1) = (tl.roster[0].id.clone(), tl.roster[1].id.clone());
        tl.boss_ability_types = vec![boss_type("t1", "Alpha")];
        tl.boss_ability_instances = vec![boss_inst("i1", "t1", 26.0)];
        let cast = |id: &str, type_id: &str, t: f64, targets: &[&String]| MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: s1.clone(),
            effect_time: t,
            target_slot_ids: targets.iter().map(|s| s.to_string()).collect(),
            ..MitigationInstance::default()
        };
        tl.mitigation_instances = vec![
            cast("a", "pld.intervention", 20.0, &[&s0]),
            cast("b", "pld.intervention", 28.0, &[]),
            cast("c", "pld.rampart", 25.0, &[]),
        ];
        let notes = |threshold: Option<f64>| -> Vec<String> {
            build_share_input(
                &tl,
                &HashSet::new(),
                whole_fight_slice(&tl),
                ShareOptions {
                    show_lead_time: threshold.is_some(),
                    ..share_opts(ShareOptions::default())
                },
                threshold.unwrap_or(0.0),
            )
            .mits
            .into_iter()
            .map(|m| m.note)
            .collect()
        };
        assert_eq!(notes(None), [" \u{2192} WAR", " \u{2192} ?", ""]);
        assert_eq!(notes(Some(5.0)), [" \u{2192} WAR (-6s)", " \u{2192} ?", ""]);
        assert_eq!(notes(Some(6.0)), [" \u{2192} WAR", " \u{2192} ?", ""]);
    }

    #[test]
    fn a_gcd_shield_is_listed_for_its_whole_window_also_when_cast_again() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        let cast = |id: &str, t: f64| MitigationInstance {
            id: id.into(),
            type_id: "sch.concitation".into(),
            player_slot_id: s0.clone(),
            effect_time: t,
            ..MitigationInstance::default()
        };
        tl.mitigation_instances = vec![cast("a", 20.0), cast("b", 25.0)];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let durations: Vec<f64> = input.mits.iter().map(|m| m.duration_sec).collect();
        assert_eq!(durations, vec![30.0, 30.0]);
    }

    #[test]
    fn a_cast_that_ends_early_is_listed_up_to_its_early_end() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        tl.mitigation_instances = vec![MitigationInstance {
            id: "a".into(),
            type_id: "sch.sacred_soil".into(),
            player_slot_id: s0,
            effect_time: 20.0,
            end_after_seconds: Some(6.0),
            ..MitigationInstance::default()
        }];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        // Just short of 6 s: a hit at 26 is no longer covered.
        let duration = input.mits[0].duration_sec;
        assert!(duration < 6.0 && duration > 5.99, "{duration}");
    }

    fn sch_cast(
        id: &str,
        type_id: &str,
        slot: &str,
        t: f64,
    ) -> crate::domain::types::MitigationInstance {
        crate::domain::types::MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: slot.into(),
            effect_time: t,
            ..Default::default()
        }
    }

    #[test]
    fn an_early_end_adds_its_time_to_the_listed_name() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.metadata.fight_duration_sec = 120.0;
        tl.boss_ability_types = vec![boss_type("t", "Hit")];
        tl.boss_ability_instances = vec![boss_inst("h", "t", 24.0)];
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        tl.mitigation_instances = vec![MitigationInstance {
            end_after_seconds: Some(6.0),
            ..sch_cast("a", "sch.sacred_soil", &s0, 20.0)
        }];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        assert_eq!(input.mits[0].note, " (until 0:26)");
        let md = render_share_markdown(&input);
        assert!(md.contains("Sacred Soil (until 0:26)"), "{md}");
    }

    #[test]
    fn a_cast_under_seraphism_is_listed_by_its_form_name() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        tl.mitigation_instances = vec![
            sch_cast("a", "sch.seraphism", &s0, 20.0),
            MitigationInstance {
                target_slot_ids: vec![s0.clone()],
                ..sch_cast("b", "sch.adloquium", &s0, 25.0)
            },
        ];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let names: Vec<&str> = input.mits.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["Seraphism", "Manifestation"]);
    }

    #[test]
    fn a_blocked_cast_is_not_listed() {
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        tl.mitigation_instances = vec![
            sch_cast("a", "sch.seraphism", &s0, 20.0),
            sch_cast("b", "sch.dissipation", &s0, 25.0),
        ];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let names: Vec<&str> = input.mits.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["Seraphism"]);
    }

    #[test]
    fn a_cast_limited_to_some_slots_says_how_many() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        let only = vec![tl.roster[1].id.clone(), tl.roster[2].id.clone()];
        tl.mitigation_instances = vec![MitigationInstance {
            only_slot_ids: Some(only),
            ..sch_cast("a", "sch.sacred_soil", &s0, 20.0)
        }];
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        assert_eq!(input.mits[0].note, " (2 slots)");
    }

    #[test]
    fn rows_use_the_placements_own_values_and_the_alias_setting() {
        let mut tl = new_timeline("Fight");
        let mut ty = boss_type("t1", "Hyperstellar Annihilation");
        ty.alias = Some("Hyper".into());
        tl.boss_ability_types = vec![ty];
        let mut changed = boss_inst("i2", "t1", 30.0);
        changed.overrides.base_damage = Some(123_000.0);
        changed.overrides.damage_type = Some(DamageType::Physical);
        tl.boss_ability_instances = vec![boss_inst("i1", "t1", 10.0), changed];
        let rows = |mode| {
            build_share_input(
                &tl,
                &HashSet::new(),
                whole_fight_slice(&tl),
                ShareOptions {
                    alias_display: mode,
                    ..ShareOptions::default()
                },
                0.0,
            )
            .rows
        };
        let alias = rows(AliasDisplay::Alias);
        assert_eq!(alias[0].name, "Hyper");
        assert_eq!(
            (alias[0].base_damage, alias[0].damage_type.as_str()),
            (80_000.0, "magical")
        );
        assert_eq!(
            (alias[1].base_damage, alias[1].damage_type.as_str()),
            (123_000.0, "physical")
        );
        assert_eq!(
            rows(AliasDisplay::AliasWithOfficial)[0].name,
            "Hyper (Hyperstellar Annihilation)"
        );
        assert_eq!(
            rows(AliasDisplay::Official)[0].name,
            "Hyperstellar Annihilation"
        );
    }

    #[test]
    fn a_placement_or_hit_label_names_its_rows() {
        use crate::domain::types::{HitSeries, SeriesHit};
        let mut tl = new_timeline("Fight");
        let mut ty = boss_type("t1", "Aether Pulse");
        ty.alias = Some("Pulse".into());
        tl.boss_ability_types = vec![ty];
        let hit = |id: &str, label: Option<&str>| SeriesHit {
            id: id.into(),
            label: label.map(String::from),
            ..SeriesHit::default()
        };
        let mut series = boss_inst("i1", "t1", 10.0);
        series.label = Some("Combo".into());
        series.series = Some(HitSeries {
            hit_spacing_sec: 1.0,
            hits: vec![hit("i1", None), hit("h2", Some("Third"))],
        });
        tl.boss_ability_instances = vec![series, boss_inst("i2", "t1", 30.0)];
        let rows = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            ShareOptions {
                all_hits: true,
                ..ShareOptions::default()
            },
            0.0,
        )
        .rows;
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Combo", "Third", "Pulse"]);
    }

    #[test]
    fn intermissions_are_labelled_separately_from_phases() {
        use crate::domain::types::PhaseKind;
        let mut phases = vec![
            phase("a", 0.0, "Opener"),
            phase("b", 60.0, "Adds"),
            phase("c", 120.0, "Burn"),
        ];
        phases[1].kind = PhaseKind::Intermission;
        assert_eq!(phase_pick_label(1, &phases), "I1: Adds");
        assert_eq!(phase_pick_label(2, &phases), "P2: Burn");
        let mut tl = new_timeline("Fight");
        tl.phases = phases;
        let input = build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        );
        let labels: Vec<&str> = input
            .phase_boundaries
            .iter()
            .map(|b| b.label.as_str())
            .collect();
        assert_eq!(labels, ["P1", "I1", "P2"]);
    }
    fn sge_share(mits: &[(&str, &str, f64)], hits: &[f64]) -> ShareInput {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.metadata.fight_duration_sec = 120.0;
        tl.boss_ability_types = vec![boss_type("t", "Hit")];
        tl.boss_ability_instances = hits
            .iter()
            .enumerate()
            .map(|(i, &t)| boss_inst(&format!("h{i}"), "t", t))
            .collect();
        tl.roster[0].job = Job::SGE.into();
        let s0 = tl.roster[0].id.clone();
        tl.mitigation_instances = mits
            .iter()
            .map(|&(id, type_id, t)| MitigationInstance {
                target_slot_ids: vec![s0.clone()],
                ..sch_cast(id, type_id, &s0, t)
            })
            .collect();
        build_share_input(
            &tl,
            &HashSet::new(),
            whole_fight_slice(&tl),
            share_opts(ShareOptions::default()),
            0.0,
        )
    }

    #[test]
    fn a_used_zoe_is_named_after_its_shield_instead_of_listed() {
        let input = sge_share(
            &[
                ("zoe", "sge.zoe", 10.0),
                ("ed", "sge.eukrasian_diagnosis", 20.0),
            ],
            &[12.0, 21.0],
        );
        let names: Vec<&str> = input.mits.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Eukrasian Diagnosis"]);
        assert_eq!(input.mits[0].note, " (+Zoe)");
        let md = render_share_markdown(&input);
        assert!(md.contains("Eukrasian Diagnosis (+Zoe)"), "{md}");
    }

    #[test]
    fn a_zoe_used_by_pneuma_is_not_listed() {
        let input = sge_share(
            &[("zoe", "sge.zoe", 10.0), ("pn", "sge.pneuma", 20.0)],
            &[20.0],
        );
        let notes: Vec<(&str, &str)> = input
            .mits
            .iter()
            .map(|m| (m.name.as_str(), m.note.as_str()))
            .collect();
        assert_eq!(notes, [("Pneuma", "")]);
    }

    #[test]
    fn an_unused_zoe_is_listed_once() {
        let input = sge_share(&[("zoe", "sge.zoe", 10.0)], &[12.0, 20.0]);
        assert_eq!(input.mits[0].note, UNUSED_MODIFIER_NOTE);
        let md = render_share_markdown(&input);
        assert_eq!(md.matches("Zoe (not used by a cast)").count(), 1, "{md}");
    }

    // ─── The filters ────────────────────────────────────────────────────────

    fn md(tl: &TimelineFile, options: ShareOptions) -> String {
        render_share_markdown(&build_share_input(
            tl,
            &HashSet::new(),
            whole_fight_slice(tl),
            share_opts(options),
            0.0,
        ))
    }

    fn series_timeline() -> TimelineFile {
        use crate::domain::types::{HitSeries, MitigationInstance, SeriesHit};
        let mut tl = new_timeline("Fight");
        tl.metadata.fight_duration_sec = 120.0;
        tl.roster[0].job = Job::SCH.into();
        let s0 = tl.roster[0].id.clone();
        tl.boss_ability_types = vec![boss_type("t1", "Triple")];
        let mut inst = boss_inst("i1", "t1", 10.0);
        let hit = |id: &str| SeriesHit {
            id: id.into(),
            ..SeriesHit::default()
        };
        inst.series = Some(HitSeries {
            hit_spacing_sec: 3.0,
            hits: vec![hit("i1"), hit("i2"), hit("i3")],
        });
        tl.boss_ability_instances = vec![inst];
        // Covers the last hit only.
        tl.mitigation_instances = vec![MitigationInstance {
            id: "m".into(),
            type_id: "sch.sacred_soil".into(),
            player_slot_id: s0,
            effect_time: 15.0,
            ..MitigationInstance::default()
        }];
        tl
    }

    #[test]
    fn a_series_lists_its_first_hit_with_the_count_and_takes_the_mitigation_of_later_hits() {
        let tl = series_timeline();
        let out = md(&tl, ShareOptions::default());
        assert!(out.contains("`0:10` **Triple** x3 / 3s"), "{out}");
        assert!(!out.contains("`0:13`") && !out.contains("`0:16`"), "{out}");
        assert!(out.contains("Sacred Soil (SCH)"), "{out}");
    }

    #[test]
    fn all_hits_lists_every_hit_of_a_series_with_its_place() {
        let tl = series_timeline();
        let out = md(
            &tl,
            ShareOptions {
                all_hits: true,
                show_uncovered: true,
                ..ShareOptions::default()
            },
        );
        assert!(out.contains("`0:10` **Triple** 1/3"), "{out}");
        assert!(out.contains("`0:13` **Triple** 2/3"), "{out}");
        assert!(out.contains("`0:16` **Triple** 3/3"), "{out}");
        assert_eq!(out.matches("_(no mits)_").count(), 2, "{out}");
    }

    #[test]
    fn hide_tank_busters_leaves_the_buster_rows_out() {
        use crate::domain::types::TankBuster;
        let mut tl = new_timeline("Fight");
        tl.metadata.fight_duration_sec = 120.0;
        let mut buster = boss_type("tb", "Buster");
        buster.tank_buster = Some(TankBuster {
            all_tanks: true,
            hits: 1,
            hit_spacing_sec: 3.0,
        });
        tl.boss_ability_types = vec![boss_type("t1", "Raid"), buster];
        tl.boss_ability_instances = vec![boss_inst("a", "t1", 10.0), boss_inst("b", "tb", 20.0)];
        let opts = ShareOptions {
            show_uncovered: true,
            ..ShareOptions::default()
        };
        let all = md(&tl, opts);
        assert!(
            all.contains("**Buster**") && all.contains("**Raid**"),
            "{all}"
        );
        let hidden = md(
            &tl,
            ShareOptions {
                hide_tank_busters: true,
                ..opts
            },
        );
        assert!(
            !hidden.contains("Buster") && hidden.contains("**Raid**"),
            "{hidden}"
        );
    }

    #[test]
    fn group_mitigation_only_leaves_the_self_cooldowns_out() {
        use crate::domain::types::MitigationInstance;
        let mut tl = new_timeline("Fight");
        tl.metadata.fight_duration_sec = 120.0;
        tl.roster[0].job = Job::SCH.into();
        tl.roster[1].job = Job::PLD.into();
        let (s0, s1) = (tl.roster[0].id.clone(), tl.roster[1].id.clone());
        tl.boss_ability_types = vec![boss_type("t1", "Raid")];
        tl.boss_ability_instances = vec![boss_inst("a", "t1", 12.0)];
        let cast = |id: &str, type_id: &str, slot: &String| MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: slot.clone(),
            effect_time: 10.0,
            ..MitigationInstance::default()
        };
        tl.mitigation_instances = vec![
            cast("a", "sch.sacred_soil", &s0),
            cast("b", "pld.rampart", &s1),
        ];
        let all = md(&tl, ShareOptions::default());
        assert!(
            all.contains("Sacred Soil") && all.contains("Rampart"),
            "{all}"
        );
        let group = md(
            &tl,
            ShareOptions {
                group_mitigation_only: true,
                ..ShareOptions::default()
            },
        );
        assert!(
            group.contains("Sacred Soil") && !group.contains("Rampart"),
            "{group}"
        );
    }

    #[test]
    fn the_alias_mode_of_the_options_names_the_rows() {
        let mut tl = new_timeline("Fight");
        let mut ty = boss_type("t1", "Hyperstellar");
        ty.alias = Some("Hyper".into());
        tl.boss_ability_types = vec![ty];
        tl.boss_ability_instances = vec![boss_inst("a", "t1", 10.0)];
        tl.mitigation_instances = vec![];
        let with = |mode| {
            let mut options = ShareOptions {
                show_uncovered: true,
                ..ShareOptions::default()
            };
            options.alias_display = mode;
            build_share_input(&tl, &HashSet::new(), whole_fight_slice(&tl), options, 0.0)
        };
        let name = |mode| with(mode).rows[0].name.clone();
        assert_eq!(name(AliasDisplay::Alias), "Hyper");
        assert_eq!(name(AliasDisplay::Official), "Hyperstellar");
        assert_eq!(
            name(AliasDisplay::OfficialWithAlias),
            "Hyperstellar (Hyper)"
        );
        assert_eq!(
            name(AliasDisplay::AliasWithOfficial),
            "Hyper (Hyperstellar)"
        );
    }
}
