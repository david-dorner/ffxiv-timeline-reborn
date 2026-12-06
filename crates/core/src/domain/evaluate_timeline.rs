//! The survival evaluation -- "will the party survive this timeline?" -- as one
//! pure domain interface. Composes the passes that decide the canvas's
//! damage/lethality math (the survival math, see CONTEXT.md), in this order.
//! "Blocked" = carries a blocking conflict found so far; a blocked mit is left
//! out of everything that follows.
//!
//!   1. Structural conflicts -- orphan mits and unset targets.
//!   2. Cast resolution -- per slot, in time order: each cast's window, form and
//!      primes; casts that are locked out or outside their parent's window are
//!      blocked.
//!   3. Gauges -- what the unblocked casts spend and gain; a cast that is short
//!      is flagged and still counts, except a card that is not in hand: that
//!      cast is blocked.
//!   4. Gating pass -- runs the damage walk over unblocked non-consumer mits, to
//!      get each consumed pool's absorbed_at without consumer interference.
//!   5. Consume check -- the absorbed-Coat-gates-Grassa rule, from the gating
//!      states.
//!   6. Display pass -- runs the damage walk over the unblocked mits, each with
//!      its resolved window, so a blocked mit exists on the canvas but does not
//!      influence the math until the user resolves it. Produces the per-hit damage map plus the per-instance state
//!      used to render effective cooldowns.
//!   7. Aggregation -- folds per-hit results into the per-time damage chips;
//!      lethality is settled here, with the death-trigger windows applied.
//!   8. Post-walk conflicts -- casts that found nothing to act on in the display
//!      pass (nothing to copy, nothing to remove, a follow-up after its parent's
//!      stacks ran out). Such a cast did nothing in the walk, so the conflict is
//!      appended without another run.
//!
//! Pure and library-agnostic: the mit-type lookup and the gauge table are
//! injected (mirrors `compute_damage_timeline` / `detect_conflicts`), so this
//! never imports the library and stays reusable by any surface.

use std::collections::{HashMap, HashSet};

use super::cast_resolution::{resolve_casts, CastResolution};
use super::conflicts::{
    blocked_mit_ids, cast_conflicts, consume_conflicts, structural_conflicts, Conflict,
};
use super::damage::{
    compute_damage_timeline_resolved, death_trigger_windows, fold_damage_by_time, DamageByTime,
    MitInstanceState, MitTypeLookup, PlayerResults,
};
use super::effects::{cast_effects, EffectSpan};
use super::hit_series::ordered_hits;
use super::mit_windows::{overwritten_by, precompute_mit_windows, MitWindows};
pub use super::resources::ResourceLookup;
use super::resources::{evaluate_resources, resource_conflicts, HandCheck, ResourceEvaluation};
use super::types::{
    BossAbilityInstance, BossAbilityType, MitigationInstance, Roster, TimelineFile,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimelineEvaluation {
    /// Per-instance state from the gating pass -- excludes consumer mits so that a
    /// consumed pool (e.g. Coat) runs its natural hit-vs-shield course without
    /// being dispelled prematurely by its consumer (Grassa). Read by the consume
    /// check to detect absorbed-Coat-gates-Grassa.
    pub gating_states: HashMap<String, MitInstanceState>,
    pub conflicts: Vec<Conflict>,
    /// Mit-instance ids that currently have any active conflict. Drives MitBar's
    /// "in conflict" outline.
    pub conflicted_ids: HashSet<String>,
    /// The conflicted mit instances that are left out of the display pass. A
    /// cast whose conflict was found after the display pass is not among them:
    /// it took part and did nothing.
    pub blocked_ids: HashSet<String>,
    /// What each cast resolved to: window, form, primes. Holds every instance
    /// that passed the structural checks, including the ones resolution blocked.
    pub resolution: CastResolution,
    /// The resolved windows of the display pass's mits (every unblocked one).
    /// Read an instance's active length from here with
    /// `mit_windows::resolved_active_seconds`; a blocked instance is absent and
    /// keeps its natural length.
    pub windows: MitWindows,
    /// Every gauge of every slot over time, with the casts that were short on
    /// one and the casts whose cost was waived.
    pub gauges: ResourceEvaluation,
    /// Boss instance id -> per-slot results (display pass).
    pub per_hit: HashMap<String, PlayerResults>,
    /// Display-pass per-instance state. MitBar reads this to compute the effective
    /// cooldown for each placement (CD-reduce-on-absorb + Grassa-mirrors-Coat).
    pub per_instance: HashMap<String, MitInstanceState>,
    /// effect_time -> per-player results of length 8. Damage from every boss hit
    /// landing at the same second is summed per player -- two simultaneous
    /// raidwides at t=30 produce one entry at t=30 whose per-player damage is
    /// their sum, and lethality is judged against that combined total (the
    /// damage-chip rendering rule, see Damage chip in CONTEXT.md). Players not
    /// touched by any hit at this time stay `None`. Blocked mits are excluded --
    /// they exist on the canvas but do not influence damage math until the user
    /// resolves the conflict.
    pub damage_by_time: DamageByTime,
    /// Instance id -> what each effect of the cast really does, with its own
    /// start and end (see [`EffectSpan`]). Holds every instance of a known type,
    /// blocked ones included: those get their natural spans.
    pub effects: HashMap<String, Vec<EffectSpan>>,
}

/// Gating pass: walk the damage timeline over the unblocked NON-CONSUMER mits
/// and return each pool's per-instance state (absorbed_at etc.) without consumer
/// interference. Runs the structural checks and the cast resolution on the list
/// it is given first, so a pool of a mit that cannot be cast is not walked. The
/// store's auto-spawn probe passes its committed mits plus the not-yet-committed
/// parent and reads only that parent's absorbed_at.
pub fn compute_gating_states(
    mits: &[MitigationInstance],
    boss_instances: &[BossAbilityInstance],
    boss_types: &[BossAbilityType],
    roster: &Roster,
    lookup_mit_type: MitTypeLookup<'_>,
) -> HashMap<String, MitInstanceState> {
    let structural =
        structural_conflicts(mits, lookup_mit_type, roster, boss_instances, boss_types);
    let mut blocked = blocked_mit_ids(&structural);
    let resolution = resolve_casts(mits, lookup_mit_type, roster, &blocked);
    blocked.extend(blocked_mit_ids(&cast_conflicts(
        mits,
        lookup_mit_type,
        &resolution,
    )));
    gating_walk(
        mits,
        boss_instances,
        boss_types,
        roster,
        lookup_mit_type,
        &resolution,
        &blocked,
    )
}

/// What a mit list resolves to without a damage walk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedMits {
    pub resolution: CastResolution,
    /// The resolved windows of the unblocked mits; a blocked instance is absent
    /// from `MitWindows::instance`.
    pub windows: MitWindows,
    /// The mits a structural check, the cast resolution or (for
    /// [`resolve_timeline_mits`]) the hand check blocked.
    pub blocked_ids: HashSet<String>,
    /// The casts of a card that is not in hand (only [`resolve_timeline_mits`]).
    pub cards_not_in_hand: HashSet<String>,
}

impl ResolvedMits {
    /// Whether the cast cannot be made where it sits: the cast resolution blocked
    /// it, or it is a card that is not in hand.
    pub fn is_blocked(&self, instance_id: &str) -> bool {
        self.resolution.is_blocked(instance_id) || self.cards_not_in_hand.contains(instance_id)
    }
}

/// Resolve a mit list for a surface that runs no damage walk: the structural
/// checks, the cast resolution and the window computation. None of them reads a
/// boss hit.
pub fn resolve_mits(
    mits: &[MitigationInstance],
    roster: &Roster,
    lookup_mit_type: MitTypeLookup<'_>,
) -> ResolvedMits {
    let structural = structural_conflicts(mits, lookup_mit_type, roster, &[], &[]);
    let mut blocked = blocked_mit_ids(&structural);
    let resolution = resolve_casts(mits, lookup_mit_type, roster, &blocked);
    blocked.extend(blocked_mit_ids(&cast_conflicts(
        mits,
        lookup_mit_type,
        &resolution,
    )));
    let usable: Vec<MitigationInstance> = mits
        .iter()
        .filter(|m| !blocked.contains(&m.id))
        .cloned()
        .collect();
    let windows = precompute_mit_windows(&usable, lookup_mit_type, roster, &resolution);
    ResolvedMits {
        resolution,
        windows,
        blocked_ids: blocked,
        cards_not_in_hand: HashSet::new(),
    }
}

/// [`resolve_mits`] plus the gauges and the hand check, for a surface that runs no
/// damage walk but must not count a card that is not in hand. The structural
/// checks and the cast resolution come first, then the gauges, then the windows of
/// what is left.
pub fn resolve_timeline_mits(
    timeline: &TimelineFile,
    lookup_mit_type: MitTypeLookup<'_>,
    lookup_resources: ResourceLookup<'_>,
) -> ResolvedMits {
    let mits = &timeline.mitigation_instances;
    let roster = &timeline.roster;
    let structural = structural_conflicts(mits, lookup_mit_type, roster, &[], &[]);
    let mut blocked = blocked_mit_ids(&structural);
    let resolution = resolve_casts(mits, lookup_mit_type, roster, &blocked);
    blocked.extend(blocked_mit_ids(&cast_conflicts(
        mits,
        lookup_mit_type,
        &resolution,
    )));
    let gauges = evaluate_resources(
        timeline,
        lookup_mit_type,
        lookup_resources,
        &resolution,
        &blocked,
    );
    let cards_not_in_hand = blocked_mit_ids(&resource_conflicts(&HandCheck {
        timeline,
        lookup_mit_type,
        lookup_resources,
        resolution: &resolution,
        gauges: &gauges,
        blocked: &blocked,
    }));
    blocked.extend(cards_not_in_hand.iter().cloned());
    let usable: Vec<MitigationInstance> = mits
        .iter()
        .filter(|m| !blocked.contains(&m.id))
        .cloned()
        .collect();
    let windows = precompute_mit_windows(&usable, lookup_mit_type, roster, &resolution);
    ResolvedMits {
        resolution,
        windows,
        blocked_ids: blocked,
        cards_not_in_hand,
    }
}

/// The damage walk over the non-consumer mits that are not in `blocked`.
fn gating_walk(
    mits: &[MitigationInstance],
    boss_instances: &[BossAbilityInstance],
    boss_types: &[BossAbilityType],
    roster: &Roster,
    lookup_mit_type: MitTypeLookup<'_>,
    resolution: &CastResolution,
    blocked: &HashSet<String>,
) -> HashMap<String, MitInstanceState> {
    let mut gating_states: HashMap<String, MitInstanceState> = HashMap::new();
    let non_consumers: Vec<MitigationInstance> = mits
        .iter()
        .filter(|m| !blocked.contains(&m.id))
        .filter(|m| lookup_mit_type(&m.type_id).is_some_and(|mt| mt.consumes.is_none()))
        .cloned()
        .collect();
    let windows = precompute_mit_windows(&non_consumers, lookup_mit_type, roster, resolution);
    compute_damage_timeline_resolved(
        boss_instances,
        boss_types,
        &non_consumers,
        lookup_mit_type,
        roster,
        resolution,
        &windows,
        Some(&mut gating_states),
    );
    gating_states
}

/// The conflicts of the casts that found nothing to act on in the display pass,
/// in the order of `mits` (the mits that pass walked): a cast that copies a pool
/// whose target holds none, a cast that ends pools where there are none, and a
/// follow-up placed after its parent's hit counter ran out.
fn post_walk_conflicts(
    mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    per_instance: &HashMap<String, MitInstanceState>,
) -> Vec<Conflict> {
    let mut conflicts: Vec<Conflict> = Vec::new();
    for m in mits {
        let Some(mt) = lookup_mit_type(&m.type_id) else {
            continue;
        };
        let acted = per_instance
            .get(&m.id)
            .is_some_and(|s| s.pool_action_count.is_some());
        if let Some(spread) = mt.spreads_pool.as_ref().filter(|_| !acted) {
            conflicts.push(Conflict::NothingToSpread {
                mit_instance_id: m.id.clone(),
                message: format!(
                    "{}: the target has no {} of this caster",
                    mt.name, spread.status.name
                ),
            });
        }
        if mt.removes_pools.is_some() && !acted {
            conflicts.push(Conflict::NothingToRemove {
                mit_instance_id: m.id.clone(),
                message: format!("{} finds no barrier of its caster to remove", mt.name),
            });
        }
        if !mt.ends_parent {
            continue;
        }
        let parent = m
            .parent_instance_id
            .as_deref()
            .and_then(|id| mits.iter().find(|p| p.id == id));
        let ran_out = parent
            .and_then(|p| per_instance.get(&p.id))
            .and_then(|s| s.counter_ended_at)
            .is_some_and(|ended| ended < m.effect_time);
        if let (true, Some(parent)) = (ran_out, parent) {
            let parent_name =
                lookup_mit_type(&parent.type_id).map_or("its parent", |t| t.name.as_str());
            conflicts.push(Conflict::OutsideParentWindow {
                mit_instance_id: m.id.clone(),
                message: format!(
                    "{} needs {} active: its stacks already ran out",
                    mt.name, parent_name
                ),
            });
        }
    }
    conflicts
}

pub fn evaluate_timeline(
    timeline: &TimelineFile,
    lookup_mit_type: MitTypeLookup<'_>,
    lookup_resources: ResourceLookup<'_>,
) -> TimelineEvaluation {
    let mits = &timeline.mitigation_instances;

    // 1. Structural conflicts.
    let mut conflicts = structural_conflicts(
        mits,
        lookup_mit_type,
        &timeline.roster,
        &timeline.boss_ability_instances,
        &timeline.boss_ability_types,
    );
    let mut blocked_ids = blocked_mit_ids(&conflicts);

    // 2. Cast resolution over what is left.
    let resolution = resolve_casts(mits, lookup_mit_type, &timeline.roster, &blocked_ids);
    let from_resolution = cast_conflicts(mits, lookup_mit_type, &resolution);
    blocked_ids.extend(blocked_mit_ids(&from_resolution));
    conflicts.extend(from_resolution);

    // 3. Gauges. A cast that is short stays in everything that follows.
    let gauges = evaluate_resources(
        timeline,
        lookup_mit_type,
        lookup_resources,
        &resolution,
        &blocked_ids,
    );
    let from_gauges = resource_conflicts(&HandCheck {
        timeline,
        lookup_mit_type,
        lookup_resources,
        resolution: &resolution,
        gauges: &gauges,
        blocked: &blocked_ids,
    });
    blocked_ids.extend(blocked_mit_ids(&from_gauges));
    conflicts.extend(from_gauges);

    // 4. Gating pass -- unblocked non-consumer mits only.
    let gating_states = gating_walk(
        mits,
        &timeline.boss_ability_instances,
        &timeline.boss_ability_types,
        &timeline.roster,
        lookup_mit_type,
        &resolution,
        &blocked_ids,
    );

    // 5. Consume check from the gating pass.
    let from_consume = consume_conflicts(mits, lookup_mit_type, &blocked_ids, &gating_states);
    blocked_ids.extend(blocked_mit_ids(&from_consume));
    conflicts.extend(from_consume);

    // 6. Display pass -- unblocked mits.
    let mut per_instance: HashMap<String, MitInstanceState> = HashMap::new();
    let usable: Vec<MitigationInstance> = mits
        .iter()
        .filter(|m| !blocked_ids.contains(&m.id))
        .cloned()
        .collect();
    let windows = precompute_mit_windows(&usable, lookup_mit_type, &timeline.roster, &resolution);
    let per_hit = compute_damage_timeline_resolved(
        &timeline.boss_ability_instances,
        &timeline.boss_ability_types,
        &usable,
        lookup_mit_type,
        &timeline.roster,
        &resolution,
        &windows,
        Some(&mut per_instance),
    );

    // 7. Per-time aggregation for the damage chips, where a hit that would kill
    //    can start a death-trigger window instead.
    let death_triggers =
        death_trigger_windows(&usable, lookup_mit_type, &timeline.roster, &windows);
    let (damage_by_time, triggered) = fold_damage_by_time(
        &ordered_hits(
            &timeline.boss_ability_instances,
            &timeline.boss_ability_types,
        ),
        &per_hit,
        &timeline.roster,
        &death_triggers,
    );
    for (instance_id, at) in triggered {
        per_instance
            .entry(instance_id)
            .or_default()
            .death_triggered_at = Some(at);
    }

    // 8. Conflicts only the display pass can show.
    conflicts.extend(post_walk_conflicts(&usable, lookup_mit_type, &per_instance));

    let conflicted_ids: HashSet<String> = conflicts
        .iter()
        .filter_map(|c| c.mit_instance_id().map(str::to_string))
        .collect();

    // 9. Effect spans of every cast. A cast the display pass left out gets its
    //    natural ones.
    let effects: HashMap<String, Vec<EffectSpan>> = mits
        .iter()
        .filter_map(|m| {
            let ty = lookup_mit_type(&m.type_id)?;
            let window = windows.instance.get(&m.id);
            let spans = cast_effects(
                m,
                ty,
                resolution.get(&m.id),
                window,
                per_instance.get(&m.id),
                window.map(|_| &damage_by_time),
                &timeline.roster,
                window.and_then(|_| {
                    overwritten_by(m, ty, &usable, lookup_mit_type, &timeline.roster, &windows)
                }),
            );
            Some((m.id.clone(), spans))
        })
        .collect();

    TimelineEvaluation {
        gating_states,
        conflicts,
        conflicted_ids,
        blocked_ids,
        resolution,
        windows,
        gauges,
        per_hit,
        per_instance,
        damage_by_time,
        effects,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::mit_library::get_mit_by_id;
    use crate::domain::test_support::{lookup_in, standard_roster, with_slot_job};
    use crate::domain::types::{
        Barrier, DamageType, Job, MitAffects, MitPerType, MitigationType, ResourceDef,
        TargetPattern, TimelineMetadata, TIMELINE_SCHEMA_VERSION,
    };

    fn no_gauges(_: Job) -> &'static [ResourceDef] {
        &[]
    }

    // s0 tank, s6 painter -- the two slots the tests below exercise.
    fn roster() -> Roster {
        with_slot_job(&standard_roster(), 6, Job::PCT.into())
    }

    fn rampart() -> MitigationType {
        MitigationType {
            id: "drk.rampart".into(),
            name: "Rampart".into(),
            job: Job::DRK,
            cooldown_seconds: 90.0,
            duration_seconds: 20.0,
            mitigation_per_type: MitPerType::with_all(20.0),
            affects: MitAffects::Self_,
            wiki_url: "https://example.com/rampart".into(),
            ..MitigationType::base()
        }
    }

    // Stand in for PCT Tempera Coat / Tempera Grassa (consumes pair) without
    // depending on the live library -- mirrors conflicts tests.
    fn coat() -> MitigationType {
        MitigationType {
            id: "synth.coat".into(),
            name: "Synth Coat".into(),
            job: Job::PCT,
            cooldown_seconds: 120.0,
            duration_seconds: 10.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Self_,
            barrier: Some(Barrier::max_hp_pct(20.0)),
            wiki_url: "https://example.com/coat".into(),
            ..MitigationType::base()
        }
    }

    fn grassa() -> MitigationType {
        MitigationType {
            id: "synth.grassa".into(),
            name: "Synth Grassa".into(),
            job: Job::PCT,
            cooldown_seconds: 120.0,
            duration_seconds: 10.0,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Party,
            barrier: Some(Barrier::max_hp_pct(10.0)),
            consumes: Some("synth.coat".into()),
            wiki_url: "https://example.com/grassa".into(),
            ..MitigationType::base()
        }
    }

    fn all_types() -> Vec<MitigationType> {
        vec![rampart(), coat(), grassa()]
    }

    fn raidwide(id: &str, base_damage: f64) -> BossAbilityType {
        BossAbilityType {
            id: id.into(),
            name: id.into(),
            base_damage,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    fn bi(id: &str, type_id: &str, effect_time: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: id.into(),
            type_id: type_id.into(),
            effect_time,
            ..Default::default()
        }
    }

    fn mit(id: &str, type_id: &str, player_slot_id: &str, effect_time: f64) -> MitigationInstance {
        MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: player_slot_id.into(),
            effect_time,
            ..Default::default()
        }
    }

    fn tl(
        roster: Roster,
        mits: Vec<MitigationInstance>,
        boss_instances: Vec<BossAbilityInstance>,
        boss_types: Vec<BossAbilityType>,
    ) -> TimelineFile {
        TimelineFile {
            schema_version: TIMELINE_SCHEMA_VERSION,
            kind: "timeline".into(),
            metadata: TimelineMetadata {
                name: "t".into(),
                boss_name: "b".into(),
                fight_duration_sec: 600.0,
                pre_pull_duration_sec: None,
                created_at: String::new(),
                updated_at: String::new(),
            },
            roster,
            boss_ability_types: boss_types,
            boss_ability_instances: boss_instances,
            mitigation_instances: mits,
            phases: vec![],
            freeform_notes: vec![],
        }
    }

    // ─── compute_gating_states ────────────────────────────────────────────────

    #[test]
    fn computes_absorbed_at_for_a_non_consumer_barrier_pool() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let heavy = raidwide("rw-heavy", 80_000.0); // drains Coat's 20%-max-HP (20k) shield
        let states = compute_gating_states(
            &[mit("c", "synth.coat", "s6", 10.0)],
            &[bi("h", &heavy.id, 15.0)],
            &[heavy],
            &roster(),
            &lk,
        );
        assert_eq!(states.get("c").and_then(|s| s.absorbed_at), Some(15.0));
    }

    #[test]
    fn excludes_consumer_mits_from_the_gating_walk() {
        // Grassa consumes Coat, so the gating pass must not walk it -- even though
        // its own barrier would be drained by the same hit if it were walked.
        let types = all_types();
        let lk = lookup_in!(&types);
        let heavy = raidwide("rw-heavy", 80_000.0);
        let states = compute_gating_states(
            &[mit("g", "synth.grassa", "s6", 10.0)],
            &[bi("h", &heavy.id, 15.0)],
            &[heavy],
            &roster(),
            &lk,
        );
        assert!(!states.contains_key("g"));
    }

    // ─── conflict excludes a mit from the display pass ──────────────────────

    #[test]
    fn keeps_a_conflicted_orphan_mit_out_of_the_damage_math_a_valid_one_mitigates() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let hit = raidwide("rw", 80_000.0);
        let mits = vec![mit("r", "drk.rampart", "s0", 20.0)]; // Rampart window [20,40] covers the hit
        let boss_instances = vec![bi("h", &hit.id, 30.0)];

        // Valid: s0 is DRK, so Rampart applies in the display pass.
        let valid = evaluate_timeline(
            &tl(
                roster(),
                mits.clone(),
                boss_instances.clone(),
                vec![hit.clone()],
            ),
            &lk,
            &no_gauges,
        );
        // Orphan: s0 is WAR, so Rampart is an orphan_mit and is excluded.
        let orphan = evaluate_timeline(
            &tl(
                with_slot_job(&roster(), 0, Job::WAR.into()),
                mits,
                boss_instances,
                vec![hit],
            ),
            &lk,
            &no_gauges,
        );

        assert_eq!(valid.conflicts.len(), 0);
        assert_eq!(valid.conflicted_ids.len(), 0);

        assert_eq!(orphan.conflicts.len(), 1);
        assert_eq!(orphan.conflicts[0].kind(), "orphan_mit");
        assert!(orphan.conflicted_ids.contains("r"));

        // The conflicted mit lets more damage through than the valid one.
        let dmg = |e: &TimelineEvaluation| {
            e.damage_by_time
                .get(30.0)
                .and_then(|r| r[0])
                .map(|r| r.damage_taken_to_hp)
                .unwrap_or(0.0)
        };
        assert!(dmg(&orphan) > dmg(&valid));
    }

    // ─── multi-hit placements ───────────────────────────────────────────────

    /// One placement of three hits, 4 s apart, the second hitting harder.
    fn series_placement(type_id: &str) -> BossAbilityInstance {
        use crate::domain::types::{BossInstanceOverrides, HitSeries, SeriesHit};
        let hit = |id: &str, base_damage: Option<f64>| SeriesHit {
            id: id.into(),
            overrides: BossInstanceOverrides {
                base_damage,
                ..Default::default()
            },
            ..SeriesHit::default()
        };
        BossAbilityInstance {
            series: Some(HitSeries {
                hit_spacing_sec: 4.0,
                hits: vec![hit("h", None), hit("h2", Some(70_000.0)), hit("h3", None)],
            }),
            ..bi("h", type_id, 12.0)
        }
    }

    #[test]
    fn a_series_evaluates_exactly_like_its_hits_placed_one_by_one() {
        use crate::domain::types::BossInstanceOverrides;
        let types = all_types();
        let lk = lookup_in!(&types);
        let hit = raidwide("rw", 30_000.0);
        let mits = vec![
            mit("r", "drk.rampart", "s0", 10.0),
            mit("c", "synth.coat", "s6", 11.0),
        ];
        let separate = vec![
            bi("h", &hit.id, 12.0),
            BossAbilityInstance {
                overrides: BossInstanceOverrides {
                    base_damage: Some(70_000.0),
                    ..Default::default()
                },
                ..bi("h2", &hit.id, 16.0)
            },
            bi("h3", &hit.id, 20.0),
        ];
        let one = evaluate_timeline(
            &tl(
                roster(),
                mits.clone(),
                vec![series_placement(&hit.id)],
                vec![hit.clone()],
            ),
            &lk,
            &no_gauges,
        );
        let three = evaluate_timeline(&tl(roster(), mits, separate, vec![hit]), &lk, &no_gauges);
        assert_eq!(one.per_hit, three.per_hit);
        assert_eq!(one.damage_by_time, three.damage_by_time);
        assert_eq!(one.per_instance, three.per_instance);
        assert_eq!(one.gating_states, three.gating_states);
        assert_eq!(one.per_hit.len(), 3);
        let at = |t: f64| {
            one.damage_by_time
                .get(t)
                .and_then(|r| r[1])
                .map(|r| r.damage_taken_to_hp)
        };
        assert!(at(16.0) > at(12.0));
    }

    #[test]
    fn a_series_missing_its_target_raises_one_conflict() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let targeted = BossAbilityType {
            target_pattern: TargetPattern::Targeted,
            ..raidwide("tb", 30_000.0)
        };
        let eval = evaluate_timeline(
            &tl(
                roster(),
                vec![],
                vec![series_placement(&targeted.id)],
                vec![targeted],
            ),
            &lk,
            &no_gauges,
        );
        let boss: Vec<_> = eval
            .conflicts
            .iter()
            .filter_map(Conflict::boss_instance_id)
            .collect();
        assert_eq!(boss, ["h"]);
    }

    #[test]
    fn the_third_hit_can_hit_someone_else() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let targeted = BossAbilityType {
            target_pattern: TargetPattern::Targeted,
            ..raidwide("tb", 30_000.0)
        };
        let mut placement = BossAbilityInstance {
            target_slot_ids: vec!["s0".into()],
            ..series_placement(&targeted.id)
        };
        placement.series.as_mut().unwrap().hits[2].target_slot_ids = Some(vec!["s6".into()]);
        let eval = evaluate_timeline(
            &tl(roster(), vec![], vec![placement], vec![targeted]),
            &lk,
            &no_gauges,
        );
        assert!(eval.conflicts.is_empty());
        let lands = |id: &str, slot: usize| eval.per_hit[id][slot].is_some();
        assert!(lands("h", 0) && !lands("h", 6));
        assert!(lands("h2", 0) && !lands("h2", 6));
        assert!(!lands("h3", 0) && lands("h3", 6));
    }

    #[test]
    fn a_hit_with_targets_of_its_own_is_checked_on_its_own() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let targeted = BossAbilityType {
            target_pattern: TargetPattern::Targeted,
            ..raidwide("tb", 30_000.0)
        };
        let conflicts = |placement: BossAbilityInstance| {
            evaluate_timeline(
                &tl(roster(), vec![], vec![placement], vec![targeted.clone()]),
                &lk,
                &no_gauges,
            )
            .conflicts
            .len()
        };
        // The placement has a target, but its second hit picked nobody.
        let mut one_empty = BossAbilityInstance {
            target_slot_ids: vec!["s0".into()],
            ..series_placement(&targeted.id)
        };
        one_empty.series.as_mut().unwrap().hits[1].target_slot_ids = Some(vec![]);
        assert_eq!(conflicts(one_empty), 1);
        // No target on the placement, but every hit has its own.
        let mut all_own = series_placement(&targeted.id);
        for hit in &mut all_own.series.as_mut().unwrap().hits {
            hit.target_slot_ids = Some(vec!["s6".into()]);
        }
        assert_eq!(conflicts(all_own), 0);
    }

    #[test]
    fn a_tank_buster_meets_the_tank_shield_before_party_damage_of_its_second() {
        use crate::domain::types::TankBuster;
        let shield = MitigationType {
            id: "drk.shield".into(),
            name: "Shield".into(),
            mitigation_per_type: MitPerType::NONE,
            barrier: Some(Barrier::max_hp_pct(20.0)),
            ..rampart()
        };
        let types = vec![shield];
        let lk = lookup_in!(&types);
        let aoe = raidwide("aoe", 20_000.0);
        let buster = BossAbilityType {
            target_pattern: TargetPattern::Targeted,
            tank_buster: Some(TankBuster::DEFAULT),
            ..raidwide("buster", 60_000.0)
        };
        let mits = vec![mit("sh", "drk.shield", "s0", 10.0)];
        let eval = |instances: Vec<BossAbilityInstance>| {
            evaluate_timeline(
                &tl(
                    roster(),
                    mits.clone(),
                    instances,
                    vec![aoe.clone(), buster.clone()],
                ),
                &lk,
                &no_gauges,
            )
        };
        let aoe_first = eval(vec![bi("a", "aoe", 15.0), bi("b", "buster", 15.0)]);
        let buster_first = eval(vec![bi("b", "buster", 15.0), bi("a", "aoe", 15.0)]);
        // The file order does not matter: the buster is walked first either way.
        assert_eq!(aoe_first.per_hit, buster_first.per_hit);
        assert_eq!(aoe_first.damage_by_time, buster_first.damage_by_time);
        let taken = |id: &str| aoe_first.per_hit[id][0].unwrap().damage_taken_to_hp;
        let full = |id: &str| aoe_first.per_hit[id][1].unwrap().damage_taken_to_hp;
        // The shield went into the buster; the party damage hit in full.
        assert!(taken("b") < full("b"));
        assert_eq!(taken("a"), full("a"));
    }

    // ─── gating pass feeds the absorbed-Coat-gates-Grassa rule ──────────────

    #[test]
    fn flags_grassa_as_missing_consumed_mit_when_a_hit_absorbs_coat_before_it() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let heavy = raidwide("rw-heavy", 80_000.0);
        let out = evaluate_timeline(
            &tl(
                roster(),
                // Coat at t=10 (window [10,20]); Grassa at t=18 (inside that window).
                vec![
                    mit("c", "synth.coat", "s6", 10.0),
                    mit("g", "synth.grassa", "s6", 18.0),
                ],
                vec![bi("h", &heavy.id, 15.0)], // drains Coat at t=15, before Grassa
                vec![heavy],
            ),
            &lk,
            &no_gauges,
        );
        assert!(out
            .conflicts
            .iter()
            .any(|c| c.kind() == "missing_consumed_mit"));
        assert!(out.conflicted_ids.contains("g"));
        assert!(!out.conflicted_ids.contains("c"));
    }

    #[test]
    fn does_not_flag_grassa_when_the_hit_leaves_coat_s_shield_intact() {
        let types = all_types();
        let lk = lookup_in!(&types);
        let light = raidwide("rw-light", 5_000.0); // below Coat's 20k shield -> not absorbed
        let out = evaluate_timeline(
            &tl(
                roster(),
                vec![
                    mit("c", "synth.coat", "s6", 10.0),
                    mit("g", "synth.grassa", "s6", 18.0),
                ],
                vec![bi("h", &light.id, 15.0)],
                vec![light],
            ),
            &lk,
            &no_gauges,
        );
        assert_eq!(out.conflicts.len(), 0);
        assert_eq!(out.conflicted_ids.len(), 0);
    }

    // ─── casts that cannot be made are blocked before any walk ──────────────

    // Oath (30s, needs a target) keeps Guard (20% for 20s) out; Guard has a
    // gated child worth another 10%.
    fn oath() -> MitigationType {
        MitigationType {
            id: "drk.oath".into(),
            name: "Oath".into(),
            job: Job::DRK,
            cooldown_seconds: 120.0,
            duration_seconds: 30.0,
            affects: MitAffects::Target,
            ..MitigationType::base()
        }
    }

    fn guard() -> MitigationType {
        MitigationType {
            id: "drk.guard".into(),
            name: "Guard".into(),
            locked_out_by: vec!["drk.oath".into()],
            ..rampart()
        }
    }

    fn guard_child() -> MitigationType {
        MitigationType {
            id: "drk.guard_child".into(),
            name: "Guard Child".into(),
            job: Job::DRK,
            cooldown_seconds: 1.0,
            duration_seconds: 10.0,
            mitigation_per_type: MitPerType::with_all(10.0),
            affects: MitAffects::Self_,
            gated_by: Some("drk.guard".into()),
            ..MitigationType::base()
        }
    }

    fn targeting(m: MitigationInstance, slot: &str) -> MitigationInstance {
        MitigationInstance {
            target_slot_ids: vec![slot.into()],
            ..m
        }
    }

    fn child_of(m: MitigationInstance, parent: &str) -> MitigationInstance {
        MitigationInstance {
            parent_instance_id: Some(parent.into()),
            ..m
        }
    }

    /// Evaluate `mits` against one raidwide of 80,000 at t=30 and return the
    /// evaluation with what the tank (s0) took.
    fn tank_damage_at_30(mits: Vec<MitigationInstance>) -> (TimelineEvaluation, f64) {
        let types = vec![oath(), guard(), guard_child()];
        let lk = lookup_in!(&types);
        let hit = raidwide("rw", 80_000.0);
        let out = evaluate_timeline(
            &tl(roster(), mits, vec![bi("h", &hit.id, 30.0)], vec![hit]),
            &lk,
            &no_gauges,
        );
        let dmg = out
            .damage_by_time
            .get(30.0)
            .and_then(|r| r[0])
            .map(|r| r.damage_taken_to_hp)
            .expect("the tank is hit");
        (out, dmg)
    }

    #[test]
    fn a_locked_out_cast_is_flagged_and_mitigates_nothing() {
        // Alone, Guard covers the hit: 80,000 x 0.8 (Guard) x 0.8 (Tank Mastery).
        let (free, dmg) = tank_damage_at_30(vec![mit("g", "drk.guard", "s0", 20.0)]);
        assert!(free.conflicts.is_empty());
        assert!(free.blocked_ids.is_empty());
        assert_eq!(dmg, 51_200.0);
        assert!(free.resolution.get("g").is_some());

        // Oath runs 15 to 45, so Guard at 20 cannot be cast: 80,000 x 0.8.
        let (locked, dmg) = tank_damage_at_30(vec![
            targeting(mit("o", "drk.oath", "s0", 15.0), "s1"),
            mit("g", "drk.guard", "s0", 20.0),
        ]);
        assert_eq!(dmg, 64_000.0);
        assert_eq!(locked.conflicts.len(), 1);
        assert_eq!(locked.conflicts[0].kind(), "locked_out");
        assert_eq!(locked.conflicts[0].mit_instance_id(), Some("g"));
        assert_eq!(
            locked.conflicts[0].message(),
            "Guard cannot be used during Oath"
        );
        assert!(locked.blocked_ids.contains("g"));
        assert!(locked.conflicted_ids.contains("g"));
        assert!(!locked.conflicted_ids.contains("o"));
        assert!(locked.resolution.is_blocked("g"));
        assert!(!locked.per_instance.contains_key("g"));
    }

    #[test]
    fn a_cast_blocked_by_a_structural_conflict_locks_nothing() {
        // Oath without a target is itself in conflict, so Guard is free again.
        let (out, dmg) = tank_damage_at_30(vec![
            mit("o", "drk.oath", "s0", 15.0),
            mit("g", "drk.guard", "s0", 20.0),
        ]);
        assert_eq!(dmg, 51_200.0);
        assert_eq!(out.conflicts.len(), 1);
        assert_eq!(out.conflicts[0].kind(), "unset_target");
        assert_eq!(out.blocked_ids.len(), 1);
        assert!(out.blocked_ids.contains("o"));
        // A mit that failed the structural checks is not resolved at all.
        assert!(out.resolution.get("o").is_none());
        assert!(out.resolution.get("g").is_some());
    }

    #[test]
    fn a_child_outside_its_parent_s_window_is_flagged_and_mitigates_nothing() {
        // Guard at 5 runs to 25; its child may sit from 6 to 24.
        // Inside: the child's own 10s cover the hit: 80,000 x 0.9 x 0.8.
        let (inside, dmg) = tank_damage_at_30(vec![
            mit("g", "drk.guard", "s0", 5.0),
            child_of(mit("c", "drk.guard_child", "s0", 24.0), "g"),
        ]);
        assert!(inside.conflicts.is_empty());
        assert_eq!(dmg, 57_600.0);

        let (outside, dmg) = tank_damage_at_30(vec![
            mit("g", "drk.guard", "s0", 5.0),
            child_of(mit("c", "drk.guard_child", "s0", 26.0), "g"),
        ]);
        assert_eq!(dmg, 64_000.0);
        assert_eq!(outside.conflicts.len(), 1);
        assert_eq!(outside.conflicts[0].kind(), "outside_parent_window");
        assert_eq!(outside.conflicts[0].mit_instance_id(), Some("c"));
        assert_eq!(
            outside.conflicts[0].message(),
            "Guard Child needs Guard active"
        );
        assert!(outside.blocked_ids.contains("c"));
        assert!(!outside.blocked_ids.contains("g"));

        let (no_parent, dmg) = tank_damage_at_30(vec![mit("c", "drk.guard_child", "s0", 26.0)]);
        assert_eq!(dmg, 64_000.0);
        assert_eq!(no_parent.conflicts.len(), 1);
        assert_eq!(no_parent.conflicts[0].kind(), "outside_parent_window");
        assert_eq!(no_parent.conflicts[0].message(), "Guard Child has no Guard");
    }

    #[test]
    fn a_child_of_a_locked_out_parent_is_blocked_with_it() {
        let (out, dmg) = tank_damage_at_30(vec![
            targeting(mit("o", "drk.oath", "s0", 15.0), "s1"),
            mit("g", "drk.guard", "s0", 20.0),
            child_of(mit("c", "drk.guard_child", "s0", 25.0), "g"),
        ]);
        assert_eq!(dmg, 64_000.0);
        let kinds: Vec<&str> = out.conflicts.iter().map(Conflict::kind).collect();
        assert_eq!(kinds, ["locked_out", "outside_parent_window"]);
        assert_eq!(out.conflicts[1].message(), "Guard Child needs Guard active");
        assert_eq!(out.blocked_ids.len(), 2);
    }

    // Ink (30s) keeps Coat out.
    fn types_with_a_locked_coat() -> Vec<MitigationType> {
        vec![
            MitigationType {
                id: "synth.ink".into(),
                name: "Synth Ink".into(),
                job: Job::PCT,
                cooldown_seconds: 60.0,
                duration_seconds: 30.0,
                ..MitigationType::base()
            },
            MitigationType {
                locked_out_by: vec!["synth.ink".into()],
                ..coat()
            },
            grassa(),
        ]
    }

    #[test]
    fn the_pool_of_a_blocked_cast_does_not_satisfy_its_consumer() {
        let types = types_with_a_locked_coat();
        let lk = lookup_in!(&types);
        let light = raidwide("rw-light", 5_000.0);
        let mits = vec![
            mit("i", "synth.ink", "s6", 0.0),
            mit("c", "synth.coat", "s6", 10.0),
            mit("g", "synth.grassa", "s6", 18.0),
        ];
        let boss_instances = vec![bi("h", &light.id, 15.0)];

        // The gating walk leaves the locked-out Coat out; without Ink it is walked.
        let gating = |mits: &[MitigationInstance]| {
            compute_gating_states(
                mits,
                &boss_instances,
                std::slice::from_ref(&light),
                &roster(),
                &lk,
            )
        };
        assert!(!gating(&mits).contains_key("c"));
        assert!(gating(&mits[1..]).contains_key("c"));

        let out = evaluate_timeline(
            &tl(roster(), mits, boss_instances, vec![light]),
            &lk,
            &no_gauges,
        );
        let kinds: Vec<(&str, Option<&str>)> = out
            .conflicts
            .iter()
            .map(|c| (c.kind(), c.mit_instance_id()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("locked_out", Some("c")),
                ("missing_consumed_mit", Some("g"))
            ]
        );
        assert!(!out.gating_states.contains_key("c"));
        assert!(out.blocked_ids.contains("c") && out.blocked_ids.contains("g"));
        // Neither barrier exists: the painter takes the whole 5,000.
        let dmg = out
            .damage_by_time
            .get(15.0)
            .and_then(|r| r[6])
            .map(|r| r.damage_taken_to_hp);
        assert_eq!(dmg, Some(5_000.0));
    }

    #[test]
    fn a_consumer_that_is_already_blocked_gets_no_second_conflict() {
        // s6 is no painter here: Grassa is an orphan, and that is all it is.
        let types = all_types();
        let lk = lookup_in!(&types);
        let out = evaluate_timeline(
            &tl(
                standard_roster(),
                vec![mit("g", "synth.grassa", "s6", 18.0)],
                vec![],
                vec![],
            ),
            &lk,
            &no_gauges,
        );
        assert_eq!(out.conflicts.len(), 1);
        assert_eq!(out.conflicts[0].kind(), "orphan_mit");
    }

    // ─── a cast that is short on a gauge is flagged and still counts ─────────

    #[test]
    fn a_cast_short_on_a_gauge_is_flagged_and_still_mitigates() {
        use crate::domain::types::{GaugeDisplay, GaugeTone, ResourceEffect, ResourceOp};

        let spend = |resource: &str| {
            vec![ResourceEffect {
                resource: resource.into(),
                op: ResourceOp::Spend(1),
                not_during: Vec::new(),
            }]
        };
        // A card: 10% on one target, needs the card held. A field: 10% on
        // everyone, needs a stack.
        let types = vec![
            MitigationType {
                id: "ast.card".into(),
                name: "Card".into(),
                job: Job::AST,
                cooldown_seconds: 1.0,
                duration_seconds: 15.0,
                mitigation_per_type: MitPerType::with_all(10.0),
                affects: MitAffects::Target,
                resource_effects: spend("ast.card_held"),
                ..MitigationType::base()
            },
            MitigationType {
                id: "sch.field".into(),
                name: "Field".into(),
                job: Job::SCH,
                cooldown_seconds: 30.0,
                duration_seconds: 15.0,
                mitigation_per_type: MitPerType::with_all(10.0),
                affects: MitAffects::Party,
                resource_effects: spend("sch.stacks"),
                ..MitigationType::base()
            },
        ];
        let lk = lookup_in!(&types);
        let gauge = |id: &str, name: &str, job: Job, display: GaugeDisplay| ResourceDef {
            id: id.into(),
            job,
            name: name.into(),
            max: 3,
            start: 0,
            start_alt: None,
            timer: None,
            display,
            required: false,
            tone: GaugeTone::Default,
            icon: String::new(),
            card_draw: None,
        };
        let ast_gauges = [gauge(
            "ast.card_held",
            "The Card",
            Job::AST,
            GaugeDisplay::Flag {
                group: "ast.cards".into(),
                letter: "C".into(),
            },
        )];
        let sch_gauges = [gauge("sch.stacks", "Stacks", Job::SCH, GaugeDisplay::Pips)];
        let gauges_of = |job: Job| -> &[ResourceDef] {
            match job {
                Job::AST => &ast_gauges,
                Job::SCH => &sch_gauges,
                _ => &[],
            }
        };

        // s2 is the scholar, s3 the astrologian; s4 and s5 carry no mitigation of their own.
        let roster = with_slot_job(&standard_roster(), 3, Job::AST.into());
        let hit = raidwide("rw", 100_000.0);
        let card = targeting(mit("card", "ast.card", "s3", 10.0), "s4");
        let evaluate = |mits: Vec<MitigationInstance>| {
            evaluate_timeline(
                &tl(
                    roster.clone(),
                    mits,
                    vec![bi("h", &hit.id, 12.0)],
                    vec![hit.clone()],
                ),
                &lk,
                &gauges_of,
            )
        };
        let taken = |e: &TimelineEvaluation, slot: usize| {
            e.damage_by_time
                .get(12.0)
                .and_then(|r| r[slot])
                .map(|r| r.damage_taken_to_hp)
                .expect("the slot is hit")
        };

        // The card alone: flagged, and its target still takes 100,000 x 0.9.
        let out = evaluate(vec![card.clone()]);
        assert_eq!(out.conflicts.len(), 1);
        assert_eq!(out.conflicts[0].kind(), "resource_short");
        assert_eq!(out.conflicts[0].mit_instance_id(), Some("card"));
        assert_eq!(out.conflicts[0].message(), "The Card is not held");
        assert!(out.conflicted_ids.contains("card"));
        assert!(out.blocked_ids.is_empty());
        assert!((taken(&out, 4) - 90_000.0).abs() < 1e-6);
        assert!((taken(&out, 5) - 100_000.0).abs() < 1e-6);
        assert!(out.gauges.short.contains_key("card"));

        // With the field at 5 on an empty gauge: both flagged, both count.
        let out = evaluate(vec![card, mit("field", "sch.field", "s2", 5.0)]);
        let flagged: Vec<(&str, Option<&str>, &str)> = out
            .conflicts
            .iter()
            .map(|c| (c.kind(), c.mit_instance_id(), c.message()))
            .collect();
        assert_eq!(
            flagged,
            [
                ("resource_short", Some("card"), "The Card is not held"),
                (
                    "resource_short",
                    Some("field"),
                    "Not enough Stacks: needs 1, has 0"
                ),
            ]
        );
        assert_eq!(out.conflicted_ids.len(), 2);
        assert!(out.blocked_ids.is_empty());
        assert!((taken(&out, 4) - 81_000.0).abs() < 1e-6);
        assert!((taken(&out, 5) - 90_000.0).abs() < 1e-6);
        // One track per gauge of each slot that has any; nothing moved.
        let tracks: Vec<(usize, &str, usize)> = out
            .gauges
            .tracks
            .iter()
            .map(|t| (t.slot_index, t.resource.as_str(), t.steps.len()))
            .collect();
        assert_eq!(tracks, [(2, "sch.stacks", 1), (3, "ast.card_held", 1)]);
    }

    #[test]
    fn a_blocked_cast_moves_no_gauge_and_is_not_short() {
        use crate::domain::types::{GaugeDisplay, GaugeTone, ResourceEffect, ResourceOp};

        // Guard spends a stack; under Oath it cannot be cast at all.
        let types = vec![
            oath(),
            MitigationType {
                resource_effects: vec![ResourceEffect {
                    resource: "drk.stacks".into(),
                    op: ResourceOp::Spend(1),
                    not_during: Vec::new(),
                }],
                ..guard()
            },
        ];
        let lk = lookup_in!(&types);
        let drk_gauges = [ResourceDef {
            id: "drk.stacks".into(),
            job: Job::DRK,
            name: "Stacks".into(),
            max: 2,
            start: 0,
            start_alt: None,
            timer: None,
            display: GaugeDisplay::Pips,
            required: false,
            tone: GaugeTone::Default,
            icon: String::new(),
            card_draw: None,
        }];
        let gauges_of = |job: Job| -> &[ResourceDef] {
            if job == Job::DRK {
                &drk_gauges
            } else {
                &[]
            }
        };
        let out = evaluate_timeline(
            &tl(
                roster(),
                vec![
                    targeting(mit("o", "drk.oath", "s0", 15.0), "s1"),
                    mit("g", "drk.guard", "s0", 20.0),
                    mit("g2", "drk.guard", "s0", 120.0),
                ],
                vec![],
                vec![],
            ),
            &lk,
            &gauges_of,
        );
        let kinds: Vec<(&str, Option<&str>)> = out
            .conflicts
            .iter()
            .map(|c| (c.kind(), c.mit_instance_id()))
            .collect();
        assert_eq!(
            kinds,
            [("locked_out", Some("g")), ("resource_short", Some("g2"))]
        );
        assert_eq!(out.blocked_ids, HashSet::from(["g".to_string()]));
        assert!(!out.gauges.short.contains_key("g"));
    }

    // ─── the real library works through the injected lookup ─────────────────

    #[test]
    fn evaluates_with_the_bundled_library_lookup() {
        let hit = raidwide("rw", 80_000.0);
        let timeline = tl(
            roster(),
            vec![mit("r", "drk.rampart", "s0", 20.0)],
            vec![bi("h", &hit.id, 30.0)],
            vec![hit],
        );
        let out = evaluate_timeline(&timeline, &|id| get_mit_by_id(id), &no_gauges);
        assert_eq!(out.conflicts.len(), 0);
        // DRK s0: 80_000 x 0.8 (Rampart) x 0.8 (Tank Mastery)
        let dmg = out
            .damage_by_time
            .get(30.0)
            .and_then(|r| r[0])
            .map(|r| r.damage_taken_to_hp);
        assert!(dmg.is_some_and(|d| (d - 51_200.0).abs() < 1e-6));
    }
}

#[cfg(test)]
#[path = "evaluate_timeline_walk_tests.rs"]
mod walk_tests;
