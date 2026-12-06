//! Store tests, grouped in one module per area, plus a section
//! pinning the `Arc` identity / no-op / rejected-action contracts.
//!
//! Each test builds a fresh `TimelineStore`. Where a test seeds state, it
//! mutates the private `timeline` field through `seed` (this module is a child
//! of `timeline_store`).

use super::*;
use crate::domain::phases::phase_ordinal_for;
use crate::domain::types::{Job, MitAffects, ObservedDamageEntry, TIMELINE_SCHEMA_VERSION};
use crate::state::history::History;
use crate::util::utf16_len;

const RAMPART: &str = "drk.rampart"; // cooldown 90s, duration 20s

fn defaults() -> JobHpDefaults {
    JobHpDefaults::new()
}

fn fresh_timeline_for_job(job: Job) -> TimelineStore {
    let mut s = TimelineStore::new();
    s.new_timeline("test");
    s.set_slot_job(0, JobOrUnset::Job(job), &defaults());
    s
}

fn fresh_timeline() -> TimelineStore {
    fresh_timeline_for_job(Job::DRK)
}

fn tl(s: &TimelineStore) -> &TimelineFile {
    s.timeline().map(|a| &**a).expect("a timeline is loaded")
}

fn roster_slot_id(s: &TimelineStore, idx: usize) -> String {
    tl(s).roster[idx].id.clone()
}

fn mits_of_type(s: &TimelineStore, type_id: &str) -> Vec<MitigationInstance> {
    tl(s)
        .mitigation_instances
        .iter()
        .filter(|m| m.type_id == type_id)
        .cloned()
        .collect()
}

/// Replaces the document without `touch` and without clearing the selection.
fn seed(s: &mut TimelineStore, f: impl FnOnce(&mut TimelineFile)) {
    let mut doc = tl(s).clone();
    f(&mut doc);
    s.timeline = Some(Arc::new(doc));
}

fn boss_type_input(name: &str, base_damage: f64) -> BossTypeInput {
    BossTypeInput {
        name: name.to_string(),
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

fn add_type(s: &mut TimelineStore, name: &str, base_damage: f64) -> String {
    s.add_boss_ability_type(boss_type_input(name, base_damage))
        .expect("type added")
}

fn boss_instance_input(type_id: &str, effect_time: f64) -> BossInstanceInput {
    BossInstanceInput {
        type_id: type_id.to_string(),
        effect_time,
        target_slot_ids: Vec::new(),
        ..Default::default()
    }
}

fn add_instance(s: &mut TimelineStore, type_id: &str, effect_time: f64) -> String {
    s.add_boss_ability_instance(boss_instance_input(type_id, effect_time))
        .expect("instance added")
}

fn mit_input(type_id: &str, player_slot_id: &str, effect_time: f64) -> MitInstanceInput {
    MitInstanceInput {
        type_id: type_id.to_string(),
        player_slot_id: player_slot_id.to_string(),
        effect_time,
        target_slot_ids: Vec::new(),
        ..Default::default()
    }
}

fn add_mit(s: &mut TimelineStore, type_id: &str, slot_id: &str, effect_time: f64) -> String {
    s.add_mitigation_instance(mit_input(type_id, slot_id, effect_time))
        .expect("mit added")
}

// Seed a raidwide boss hit at `time` (unique type per call to dodge the
// duplicate-name guard). Used to populate a parent's active zone so multi-charge
// overwriting children (SCH Consolation) auto-spawn one charge per hit.
fn add_boss_hit_at(s: &mut TimelineStore, time: f64) {
    let type_id = add_type(s, &format!("Hit@{time}"), 1000.0);
    add_instance(s, &type_id, time);
}

fn phases(s: &TimelineStore) -> Vec<Phase> {
    s.timeline().map(|a| a.phases.clone()).unwrap_or_default()
}

fn phase_add(s: &mut TimelineStore, start_time: f64, name: &str) -> Result<(), StoreError> {
    s.add_phase(PhaseInput {
        start_time,
        name: name.to_string(),
        kind: Default::default(),
    })
}

fn is_phase_rejected<T>(r: &Result<T, StoreError>) -> bool {
    matches!(r, Err(StoreError::PhaseRejected(_)))
}

fn is_limit_exceeded<T>(r: &Result<T, StoreError>) -> bool {
    matches!(r, Err(StoreError::LimitExceeded { .. }))
}

fn sel(kind: SelectedKind, id: &str) -> Option<SelectedInstance> {
    Some(SelectedInstance {
        kind,
        id: id.to_string(),
    })
}

fn boss_inst_raw(id: &str, type_id: &str, effect_time: f64) -> BossAbilityInstance {
    BossAbilityInstance {
        id: id.to_string(),
        type_id: type_id.to_string(),
        effect_time,
        target_slot_ids: Vec::new(),
        no_full_heal_slot_ids: Vec::new(),
        observed_damage: Vec::new(),
        overrides: Default::default(),
        label: None,
        series: None,
    }
}

fn boss_type_raw(id: &str, name: &str) -> BossAbilityType {
    BossAbilityType {
        id: id.to_string(),
        name: name.to_string(),
        base_damage: 0.0,
        damage_type: DamageType::Magical,
        target_pattern: TargetPattern::Raidwide,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    }
}

mod set_fight_duration_cascade {
    use super::*;

    #[test]
    fn keeps_a_mit_whose_footprint_extends_past_the_new_end_as_long_as_effect_time_fits() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, RAMPART, &slot_id, 50.0);
        // 50 + 90 = 140 footprint, but effect_time=50 is within 60.
        s.set_fight_duration(60.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 1);
    }

    #[test]
    fn drops_a_mit_whose_effect_time_falls_past_the_new_end() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, RAMPART, &slot_id, 100.0);
        s.set_fight_duration(60.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 0);
    }
}

mod set_pre_pull_duration {
    use super::*;

    fn add_rampart_at(s: &mut TimelineStore, effect_time: f64) -> String {
        let slot_id = roster_slot_id(s, 0);
        add_mit(s, RAMPART, &slot_id, effect_time)
    }

    #[test]
    fn stores_the_clamped_value_and_rounds_to_whole_seconds() {
        let mut s = fresh_timeline();
        s.set_pre_pull_duration(5.4);
        assert_eq!(tl(&s).metadata.pre_pull_duration_sec, Some(5.0));
        s.set_pre_pull_duration(999.0);
        assert_eq!(tl(&s).metadata.pre_pull_duration_sec, Some(30.0));
        s.set_pre_pull_duration(-3.0);
        assert_eq!(tl(&s).metadata.pre_pull_duration_sec, Some(0.0));
    }

    #[test]
    fn keeps_a_pre_pull_mit_that_still_fits_the_new_start() {
        let mut s = fresh_timeline();
        s.set_pre_pull_duration(15.0);
        add_rampart_at(&mut s, -10.0);
        s.set_pre_pull_duration(10.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 1);
    }

    #[test]
    fn culls_mits_left_of_the_new_start_mirroring_set_fight_durations_right_edge_cull() {
        let mut s = fresh_timeline();
        s.set_pre_pull_duration(15.0);
        add_rampart_at(&mut s, -10.0);
        s.set_pre_pull_duration(5.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 0);
    }

    #[test]
    fn clears_selection_when_the_selected_mit_is_culled() {
        let mut s = fresh_timeline();
        s.set_pre_pull_duration(15.0);
        let id = add_rampart_at(&mut s, -10.0);
        s.select_mit_instance(&id);
        s.set_pre_pull_duration(0.0);
        assert_eq!(s.selected_instance(), None);
    }

    #[test]
    fn leaves_boss_instances_and_t_gte_0_mits_untouched() {
        let mut s = fresh_timeline();
        add_boss_hit_at(&mut s, 30.0);
        add_rampart_at(&mut s, 0.0);
        s.set_pre_pull_duration(15.0);
        s.set_pre_pull_duration(0.0);
        assert_eq!(tl(&s).boss_ability_instances.len(), 1);
        assert_eq!(tl(&s).mitigation_instances.len(), 1);
    }
}

mod selection_mutex {
    use super::*;

    #[test]
    fn selecting_a_mit_clears_a_prior_boss_selection() {
        let mut s = fresh_timeline();
        s.select_boss_instance("boss-a");
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, "boss-a").as_ref()
        );
        s.select_mit_instance("mit-a");
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Mit, "mit-a").as_ref()
        );
    }

    #[test]
    fn removing_the_selected_mit_clears_selection() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        let m = add_mit(&mut s, RAMPART, &slot_id, 0.0);
        s.select_mit_instance(&m);
        s.remove_mitigation_instance(&m);
        assert_eq!(s.selected_instance(), None);
    }

    #[test]
    fn deselect_instance_clears_the_field() {
        let mut s = fresh_timeline();
        s.select_mit_instance("x");
        s.deselect_instance();
        assert_eq!(s.selected_instance(), None);
    }

    #[test]
    fn selecting_a_boss_instance_clears_a_prior_mit_selection() {
        let mut s = fresh_timeline();
        s.select_mit_instance("mit-a");
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Mit, "mit-a").as_ref()
        );
        s.select_boss_instance("boss-a");
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, "boss-a").as_ref()
        );
    }

    #[test]
    fn deselect_instance_on_already_null_selection_is_a_no_op() {
        let mut s = fresh_timeline();
        assert_eq!(s.selected_instance(), None);
        s.deselect_instance();
        assert_eq!(s.selected_instance(), None);
    }
}

mod s7_spam_add {
    use super::*;

    #[test]
    fn mints_unique_ids_across_rapid_add_boss_ability_instance_calls() {
        let mut s = fresh_timeline();
        let boss_type_id = add_type(&mut s, "Spam Hit", 0.0);
        let mut ids: Vec<String> = Vec::new();
        for i in 0..200 {
            ids.push(add_instance(&mut s, &boss_type_id, f64::from(i)));
        }
        let unique: HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
        // Survives in storage with the same uniqueness.
        let stored = &tl(&s).boss_ability_instances;
        let stored_unique: HashSet<&String> = stored.iter().map(|i| &i.id).collect();
        assert_eq!(stored_unique.len(), stored.len());
    }

    #[test]
    fn mints_unique_ids_across_rapid_add_mitigation_instance_calls() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        // RAMPART cooldown blocks legal placement at the same slot, but the store
        // trusts the caller (gating lives in `logic::mit_sub_lane`). The point of
        // this test is the ID-mint guarantee, not the legality.
        let mut ids: Vec<String> = Vec::new();
        for i in 0..100 {
            ids.push(add_mit(&mut s, RAMPART, &slot_id, f64::from(i) * 100.0));
        }
        let unique: HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
    }
}

mod auto_spawn_gated_children {
    use super::*;

    #[test]
    fn tempera_coat_spawns_grassa_2s_after_coats_cast() {
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, 0.0);
        let grassa = mits_of_type(&s, "pct.tempera_grassa");
        assert_eq!(grassa.len(), 1);
        // Single charge anchored 2s after the parent's cast.
        assert_eq!(grassa[0].effect_time, 2.0);
        assert_eq!(
            grassa[0].parent_instance_id.as_deref(),
            Some(mits_of_type(&s, "pct.tempera_coat")[0].id.as_str())
        );
    }

    #[test]
    fn summon_seraph_spawns_consolation_1_and_2_at_plus_2_and_plus_4_when_2_hits_are_in_the_zone() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        // Two hits inside the [2, 22] active zone -> both charges spawn.
        add_boss_hit_at(&mut s, 5.0);
        add_boss_hit_at(&mut s, 15.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        let mut consolations = mits_of_type(&s, "sch.consolation");
        consolations.sort_by(|a, b| a.effect_time.total_cmp(&b.effect_time));
        assert_eq!(consolations.len(), 2);
        // Anchored 2s after the cast, stepped by the 2s charge gap: 2 and 4.
        let times: Vec<f64> = consolations.iter().map(|c| c.effect_time).collect();
        assert_eq!(times, vec![2.0, 4.0]);
        let rows: Vec<Option<f64>> = consolations.iter().map(|c| c.charge_row).collect();
        assert_eq!(rows, vec![Some(0.0), Some(1.0)]);
    }

    #[test]
    fn summon_seraph_spawns_only_one_consolation_when_a_single_hit_is_in_the_zone() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        add_boss_hit_at(&mut s, 10.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        let consolations = mits_of_type(&s, "sch.consolation");
        assert_eq!(consolations.len(), 1);
        assert_eq!(consolations[0].effect_time, 2.0);
        assert_eq!(consolations[0].charge_row, Some(0.0));
    }

    #[test]
    fn summon_seraph_spawns_no_consolations_when_no_hit_is_in_the_zone() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        // Hits outside [2, 22]: one before the zone, one after.
        add_boss_hit_at(&mut s, 1.0);
        add_boss_hit_at(&mut s, 30.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        assert_eq!(mits_of_type(&s, "sch.consolation").len(), 0);
    }

    #[test]
    fn neutral_sect_spawns_sun_sign_2s_after_the_cast() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "ast.neutral_sect", &slot_id, 0.0);
        let sun_sign = mits_of_type(&s, "ast.sun_sign");
        assert_eq!(sun_sign.len(), 1);
        // Single charge anchored 2s after the cast.
        assert_eq!(sun_sign[0].effect_time, 2.0);
    }

    #[test]
    fn neutral_sect_spawns_sun_sign_only() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "ast.neutral_sect", &slot_id, 0.0);
        assert_eq!(mits_of_type(&s, "ast.sun_sign").len(), 1);
        assert!(mits_of_type(&s, "ast.helios_conjunction").is_empty());
        assert!(mits_of_type(&s, "ast.aspected_benefic").is_empty());
    }

    #[test]
    fn seraphism_spawns_no_children() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "sch.seraphism", &slot_id, 0.0);
        assert_eq!(
            s.timeline().expect("timeline").mitigation_instances.len(),
            1
        );
    }

    #[test]
    fn spawned_children_of_one_parent_never_share_a_second() {
        let a = synthetic_gated("synth.a", MitAffects::Party, 1);
        let b = synthetic_gated("synth.b", MitAffects::Party, 1);
        let c = synthetic_gated("synth.c", MitAffects::Party, 1);
        let times: Vec<f64> = spawn_from(&[&a, &b, &c])
            .iter()
            .map(|m| m.effect_time)
            .collect();
        // Parent at 10: every child wants 12 and takes the next free second pair.
        assert_eq!(times, vec![12.0, 14.0, 16.0]);
    }

    #[test]
    fn temperance_spawns_divine_caress_2s_after_the_cast() {
        let mut s = fresh_timeline_for_job(Job::WHM);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "whm.temperance", &slot_id, 0.0);
        let dc = mits_of_type(&s, "whm.divine_caress");
        assert_eq!(dc.len(), 1);
        // Single charge anchored 2s after the cast.
        assert_eq!(dc[0].effect_time, 2.0);
    }

    fn synthetic_gated(id: &str, affects: MitAffects, max_charges: u32) -> MitigationType {
        MitigationType {
            id: id.to_string(),
            name: id.to_string(),
            job: Job::SCH,
            cooldown_seconds: 60.0,
            duration_seconds: 10.0,
            affects,
            max_charges,
            gated_by: Some("synth.parent".to_string()),
            ..MitigationType::base()
        }
    }

    fn spawn_from(children: &[&MitigationType]) -> Vec<MitigationInstance> {
        let s = fresh_timeline_for_job(Job::SCH);
        let parent_type = MitigationType {
            id: "synth.parent".to_string(),
            job: Job::SCH,
            cooldown_seconds: 180.0,
            duration_seconds: 20.0,
            ..MitigationType::base()
        };
        let parent = MitigationInstance {
            id: "parent-1".to_string(),
            type_id: "synth.parent".to_string(),
            player_slot_id: roster_slot_id(&s, 0),
            effect_time: 10.0,
            target_slot_ids: Vec::new(),
            charge_row: Some(0.0),
            coverage_overrides: Vec::new(),
            parent_instance_id: None,
            held_duration_seconds: None,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        };
        auto_spawn_children(&parent, &parent_type, children.to_vec(), tl(&s))
    }

    #[test]
    fn a_child_that_needs_a_target_is_not_auto_spawned() {
        let party = synthetic_gated("synth.child_party", MitAffects::Party, 1);
        let targeted = synthetic_gated("synth.child_target", MitAffects::TargetOrSelf, 2);
        let spawned = spawn_from(&[&party, &targeted]);
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].type_id, "synth.child_party");
        assert_eq!(spawned[0].effect_time, 12.0);
        assert_eq!(spawned[0].parent_instance_id.as_deref(), Some("parent-1"));
    }

    #[test]
    fn a_parent_with_only_targeted_children_spawns_nothing() {
        let single = synthetic_gated("synth.child_single", MitAffects::Target, 1);
        let either = synthetic_gated("synth.child_either", MitAffects::TargetOrSelf, 1);
        assert!(spawn_from(&[&single, &either]).is_empty());
    }

    #[test]
    fn self_and_party_children_still_spawn() {
        let own = synthetic_gated("synth.child_self", MitAffects::Self_, 1);
        let party = synthetic_gated("synth.child_party", MitAffects::Party, 1);
        let types: Vec<String> = spawn_from(&[&own, &party])
            .into_iter()
            .map(|m| m.type_id)
            .collect();
        assert_eq!(types, vec!["synth.child_self", "synth.child_party"]);
    }

    #[test]
    fn pct_special_case_coat_absorbed_before_default_grassa_position_skips_auto_spawn() {
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        // Boss hit big enough to fully drain Coat's 20% max-HP barrier (20k @ default
        // PLAYER_MAX_HP=100k). Raidwide so the caster is targeted.
        let boss_type_id = add_type(&mut s, "Big Hit", 50_000.0);
        // absorbs Coat at t=1, before default Grassa at t=2
        add_instance(&mut s, &boss_type_id, 1.0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, 0.0);
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa").len(), 0);
    }
}

// The Simple view's gated-child re-anchor/remove drives this: a precomputed
// batch of effect_times applied WITHOUT the parent->child
// glue, optionally deleting the moved-out child.
mod apply_gated_restack {
    use super::*;

    fn seed_seraph() -> TimelineStore {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        add_boss_hit_at(&mut s, 5.0);
        add_boss_hit_at(&mut s, 15.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        s
    }

    fn upd(id: &str, effect_time: f64) -> GatedRestackUpdate {
        GatedRestackUpdate {
            id: id.to_string(),
            effect_time,
        }
    }

    #[test]
    fn applies_the_batch_without_dragging_unlisted_children_no_parent_cascade() {
        let mut s = seed_seraph();
        let parent = mits_of_type(&s, "sch.summon_seraph")[0].clone();
        let child = mits_of_type(&s, "sch.consolation")[0].clone();
        let child_time = child.effect_time;
        // Move only the parent. update_mitigation_instance would offset-glue the child;
        // apply_gated_restack must leave it where it is.
        s.apply_gated_restack(&[upd(&parent.id, 10.0)], None);
        assert_eq!(mits_of_type(&s, "sch.summon_seraph")[0].effect_time, 10.0);
        let child_now = mits_of_type(&s, "sch.consolation")
            .into_iter()
            .find(|c| c.id == child.id)
            .map(|c| c.effect_time);
        assert_eq!(child_now, Some(child_time));
    }

    #[test]
    fn remove_id_deletes_the_moved_out_child_and_clears_its_selection() {
        let mut s = seed_seraph();
        let parent = mits_of_type(&s, "sch.summon_seraph")[0].clone();
        let mut consolations = mits_of_type(&s, "sch.consolation");
        consolations.sort_by(|a, b| a.effect_time.total_cmp(&b.effect_time));
        let (c1, c2) = (consolations[0].clone(), consolations[1].clone());
        s.select_mit_instance(&c1.id);
        s.apply_gated_restack(&[upd(&parent.id, 2.0), upd(&c2.id, 4.0)], Some(&c1.id));
        let ids: Vec<String> = mits_of_type(&s, "sch.consolation")
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, vec![c2.id.clone()]);
        assert_eq!(s.selected_instance(), None);
        assert_eq!(mits_of_type(&s, "sch.summon_seraph")[0].effect_time, 2.0);
        assert_eq!(mits_of_type(&s, "sch.consolation")[0].effect_time, 4.0);
    }
}

mod cascade_delete_of_gated_children {
    use super::*;

    #[test]
    fn removing_tempera_coat_removes_the_auto_spawned_grassa() {
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, 0.0);
        let coat_id = mits_of_type(&s, "pct.tempera_coat")[0].id.clone();
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa").len(), 1);
        s.remove_mitigation_instance(&coat_id);
        assert_eq!(mits_of_type(&s, "pct.tempera_coat").len(), 0);
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa").len(), 0);
    }

    #[test]
    fn removing_summon_seraph_cascade_removes_both_consolations() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        add_boss_hit_at(&mut s, 5.0);
        add_boss_hit_at(&mut s, 15.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        assert_eq!(mits_of_type(&s, "sch.consolation").len(), 2);
        let seraph_id = mits_of_type(&s, "sch.summon_seraph")[0].id.clone();
        s.remove_mitigation_instance(&seraph_id);
        assert_eq!(mits_of_type(&s, "sch.consolation").len(), 0);
    }
}

mod replace_boss_timeline {
    use super::*;

    fn import_payload() -> BossTimelineFile {
        BossTimelineFile {
            schema_version: TIMELINE_SCHEMA_VERSION,
            kind: "boss_timeline".to_string(),
            boss_name: "Lindwurm".to_string(),
            fight_duration_sec: 600.0,
            boss_ability_types: vec![BossAbilityType {
                id: "imp-type-1".to_string(),
                name: "Imported Sentence".to_string(),
                base_damage: 100_000.0,
                damage_type: DamageType::Magical,
                target_pattern: TargetPattern::Raidwide,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            }],
            boss_ability_instances: vec![
                boss_inst_raw("imp-inst-1", "imp-type-1", 30.0),
                boss_inst_raw("imp-inst-2", "imp-type-1", 90.0),
            ],
            phases: Vec::new(),
        }
    }

    #[test]
    fn the_fight_grows_to_fit_the_last_hit_of_an_imported_series() {
        use crate::domain::types::{HitSeries, SeriesHit};
        let mut s = fresh_timeline();
        s.set_fight_duration(300.0);
        let mut payload = import_payload();
        let mut late = boss_inst_raw("late", "imp-type-1", 595.0);
        late.series = Some(HitSeries {
            hit_spacing_sec: 2.0,
            hits: (0..3)
                .map(|i| SeriesHit {
                    id: if i == 0 {
                        "late".into()
                    } else {
                        format!("late{i}")
                    },
                    ..Default::default()
                })
                .collect(),
        });
        payload.boss_ability_instances.push(late);
        s.replace_boss_timeline(&payload).unwrap();
        assert_eq!(tl(&s).metadata.fight_duration_sec, 599.0);
        let late = tl(&s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == "late")
            .unwrap();
        assert_eq!(late.series.as_ref().unwrap().hits.len(), 3);
    }

    fn sorted_instance_ids(s: &TimelineStore) -> Vec<String> {
        let mut ids: Vec<String> = tl(s)
            .boss_ability_instances
            .iter()
            .map(|i| i.id.clone())
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn replaces_boss_types_and_instances() {
        let mut s = fresh_timeline();
        let boss_type_id = add_type(&mut s, "Old Hit", 50_000.0);
        add_instance(&mut s, &boss_type_id, 10.0);
        s.replace_boss_timeline(&import_payload()).unwrap();
        let type_ids: Vec<String> = tl(&s)
            .boss_ability_types
            .iter()
            .map(|t| t.id.clone())
            .collect();
        assert_eq!(type_ids, vec!["imp-type-1".to_string()]);
        assert_eq!(
            sorted_instance_ids(&s),
            vec!["imp-inst-1".to_string(), "imp-inst-2".to_string()]
        );
    }

    #[test]
    fn wipes_mitigation_instances() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, RAMPART, &slot_id, 5.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 1);
        s.replace_boss_timeline(&import_payload()).unwrap();
        assert_eq!(
            tl(&s).mitigation_instances,
            Vec::<MitigationInstance>::new()
        );
    }

    #[test]
    fn extends_fight_duration_sec_upward_never_shrinks() {
        let mut s = fresh_timeline();
        // Default fight length is 600s; the import_payload max effect_time is 90s,
        // so duration should stay at 600.
        s.replace_boss_timeline(&import_payload()).unwrap();
        assert_eq!(tl(&s).metadata.fight_duration_sec, 600.0);

        // Now an import that exceeds the current duration -> extends.
        s.set_fight_duration(60.0);
        s.replace_boss_timeline(&import_payload()).unwrap();
        assert_eq!(tl(&s).metadata.fight_duration_sec, 90.0);
    }

    #[test]
    fn clears_selected_instance() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        let mit_id = add_mit(&mut s, RAMPART, &slot_id, 0.0);
        s.select_mit_instance(&mit_id);
        assert!(s.selected_instance().is_some());
        s.replace_boss_timeline(&import_payload()).unwrap();
        assert_eq!(s.selected_instance(), None);
    }

    #[test]
    fn updates_metadata_boss_name_from_the_import() {
        let mut s = fresh_timeline();
        s.set_boss_name("OriginalBoss");
        let mut payload = import_payload();
        payload.boss_name = "NewBoss".to_string();
        s.replace_boss_timeline(&payload).unwrap();
        assert_eq!(tl(&s).metadata.boss_name, "NewBoss");
    }

    #[test]
    fn caps_fight_duration_sec_at_max_fight_duration_sec_and_drops_out_of_bounds_instances() {
        let mut s = fresh_timeline();
        let mut payload = import_payload();
        payload.fight_duration_sec = 99_999.0;
        payload.boss_ability_instances = vec![
            boss_inst_raw("in-range", "imp-type-1", 1000.0),
            boss_inst_raw("at-cap", "imp-type-1", 1800.0),
            boss_inst_raw("past-cap", "imp-type-1", 5000.0),
        ];
        s.replace_boss_timeline(&payload).unwrap();
        assert_eq!(tl(&s).metadata.fight_duration_sec, 1800.0);
        assert_eq!(
            sorted_instance_ids(&s),
            vec!["at-cap".to_string(), "in-range".to_string()]
        );
    }

    #[test]
    fn collapses_imported_phases_to_empty_when_culling_leaves_fewer_than_2_inside_the_cap() {
        let mut s = fresh_timeline();
        let mut payload = import_payload();
        payload.fight_duration_sec = 99_999.0;
        payload.boss_ability_instances = Vec::new();
        payload.phases = vec![
            Phase {
                id: "p1".to_string(),
                start_time: 0.0,
                name: "Imported 1".to_string(),
                kind: Default::default(),
            },
            Phase {
                id: "p2".to_string(),
                start_time: 5000.0,
                name: "Past cap".to_string(),
                kind: Default::default(),
            },
        ];
        s.replace_boss_timeline(&payload).unwrap();
        assert_eq!(tl(&s).phases, Vec::<Phase>::new());
    }
}

mod offset_glued_parent_drag {
    use super::*;

    #[test]
    fn dragging_coat_by_plus_10s_shifts_the_attached_grassa_by_plus_10s() {
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, 10.0);
        let coat_id = mits_of_type(&s, "pct.tempera_coat")[0].id.clone();
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa")[0].effect_time, 12.0); // 10 + 2
        s.update_mitigation_instance(
            &coat_id,
            MitInstancePatch {
                effect_time: Some(20.0),
                ..Default::default()
            },
        );
        assert_eq!(mits_of_type(&s, "pct.tempera_coat")[0].effect_time, 20.0);
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa")[0].effect_time, 22.0);
        // shifted +10
    }

    #[test]
    fn non_effect_time_patches_do_not_cascade_to_children() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot_id = roster_slot_id(&s, 0);
        add_boss_hit_at(&mut s, 5.0);
        add_boss_hit_at(&mut s, 15.0);
        add_mit(&mut s, "sch.summon_seraph", &slot_id, 0.0);
        let seraph_id = mits_of_type(&s, "sch.summon_seraph")[0].id.clone();
        let before: Vec<f64> = mits_of_type(&s, "sch.consolation")
            .iter()
            .map(|c| c.effect_time)
            .collect();
        s.update_mitigation_instance(
            &seraph_id,
            MitInstancePatch {
                target_slot_ids: Some(vec![slot_id.clone()]),
                ..Default::default()
            },
        );
        let after: Vec<f64> = mits_of_type(&s, "sch.consolation")
            .iter()
            .map(|c| c.effect_time)
            .collect();
        assert_eq!(after, before);
    }
}

// ─── Phases ─────────────────────────────────────────────────────────────────

mod phases_tests {
    use super::*;

    fn fresh() -> TimelineStore {
        let mut s = TimelineStore::new();
        s.new_timeline("phases-test");
        s
    }

    fn start_times(s: &TimelineStore) -> Vec<f64> {
        phases(s).iter().map(|p| p.start_time).collect()
    }

    #[test]
    fn starts_with_no_phases_ui_hidden() {
        let s = fresh();
        assert_eq!(phases(&s), Vec::<Phase>::new());
    }

    #[test]
    fn first_add_phase_materializes_implicit_phase_1_at_0() {
        let mut s = fresh();
        phase_add(&mut s, 105.0, "Adds").unwrap();
        let got = phases(&s);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].start_time, 0.0);
        assert_eq!(got[0].name, "Phase 1");
        assert_eq!(got[1].start_time, 105.0);
        assert_eq!(got[1].name, "Adds");
    }

    #[test]
    fn add_phase_rejects_start_time_at_the_boundary_or_outside_the_fight() {
        let mut s = fresh();
        assert!(is_phase_rejected(&phase_add(&mut s, 0.0, "x")));
        let duration = tl(&s).metadata.fight_duration_sec;
        assert!(is_phase_rejected(&phase_add(&mut s, duration, "x")));
    }

    #[test]
    fn add_phase_rejects_a_duplicate_boundary() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        assert!(is_phase_rejected(&phase_add(&mut s, 100.0, "B")));
    }

    #[test]
    fn add_phase_keeps_the_phases_sorted_by_start_time() {
        let mut s = fresh();
        phase_add(&mut s, 200.0, "B").unwrap();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 300.0, "C").unwrap();
        assert_eq!(start_times(&s), vec![0.0, 100.0, 200.0, 300.0]);
    }

    #[test]
    fn rename_phase_updates_only_the_name() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "Adds").unwrap();
        let id = phases(&s)[1].id.clone();
        s.rename_phase(&id, "Heat 2");
        assert_eq!(phases(&s)[1].name, "Heat 2");
        assert_eq!(phases(&s)[1].start_time, 100.0);
    }

    #[test]
    fn set_phase_start_time_accepts_a_value_strictly_between_neighbors() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        let a_id = phases(&s)[1].id.clone();
        s.set_phase_start_time(&a_id, 150.0).unwrap();
        assert_eq!(phases(&s)[1].start_time, 150.0);
    }

    #[test]
    fn set_phase_start_time_rejects_values_that_meet_or_cross_a_neighbor() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        let a_id = phases(&s)[1].id.clone();
        assert!(is_phase_rejected(&s.set_phase_start_time(&a_id, 0.0)));
        assert!(is_phase_rejected(&s.set_phase_start_time(&a_id, 200.0)));
    }

    #[test]
    fn set_phase_start_time_refuses_to_move_the_first_phase_off_0() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        let first_id = phases(&s)[0].id.clone();
        assert!(is_phase_rejected(&s.set_phase_start_time(&first_id, 30.0)));
    }

    #[test]
    fn delete_phase_on_the_first_phase_is_a_no_op() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        let before = phases(&s);
        s.delete_phase(&before[0].id);
        assert_eq!(phases(&s), before);
    }

    #[test]
    fn delete_phase_removes_a_middle_phase_and_merges_its_range_into_the_previous() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        let middle_id = phases(&s)[1].id.clone();
        s.delete_phase(&middle_id);
        assert_eq!(start_times(&s), vec![0.0, 200.0]);
    }

    #[test]
    fn delete_phase_from_2_to_1_collapses_back_to_empty_phase_ui_hides() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        assert_eq!(phases(&s).len(), 2);
        let id = phases(&s)[1].id.clone();
        s.delete_phase(&id);
        assert_eq!(phases(&s), Vec::<Phase>::new());
    }

    #[test]
    fn set_fight_duration_drops_phases_past_the_new_end_and_collapses_survivors() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        phase_add(&mut s, 300.0, "C").unwrap();
        s.set_fight_duration(250.0);
        assert_eq!(start_times(&s), vec![0.0, 100.0, 200.0]);
    }

    #[test]
    fn set_fight_duration_that_leaves_only_the_implicit_phase_1_clears_phases_entirely() {
        let mut s = fresh();
        phase_add(&mut s, 200.0, "A").unwrap();
        s.set_fight_duration(100.0);
        assert_eq!(phases(&s), Vec::<Phase>::new());
    }

    fn imported_with_phases(phases: Vec<Phase>) -> BossTimelineFile {
        BossTimelineFile {
            schema_version: TIMELINE_SCHEMA_VERSION,
            kind: "boss_timeline".to_string(),
            boss_name: "New".to_string(),
            fight_duration_sec: 400.0,
            boss_ability_types: Vec::new(),
            boss_ability_instances: Vec::new(),
            phases,
        }
    }

    #[test]
    fn replace_boss_timeline_replaces_phases_with_imported_list() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "Existing").unwrap();
        let imported = imported_with_phases(vec![
            Phase {
                id: "p1".to_string(),
                start_time: 0.0,
                name: "Imported 1".to_string(),
                kind: Default::default(),
            },
            Phase {
                id: "p2".to_string(),
                start_time: 220.0,
                name: "Imported 2".to_string(),
                kind: Default::default(),
            },
        ]);
        s.replace_boss_timeline(&imported).unwrap();
        let names: Vec<String> = phases(&s).iter().map(|p| p.name.clone()).collect();
        assert_eq!(
            names,
            vec!["Imported 1".to_string(), "Imported 2".to_string()]
        );
    }

    #[test]
    fn replace_boss_timeline_with_empty_phases_clears_the_recipients_phases() {
        let mut s = fresh();
        phase_add(&mut s, 100.0, "A").unwrap();
        s.replace_boss_timeline(&imported_with_phases(Vec::new()))
            .unwrap();
        assert_eq!(phases(&s), Vec::<Phase>::new());
    }
}

mod set_name_length_cap {
    use super::*;

    #[test]
    fn truncates_a_pasted_name_to_max_name_len() {
        let mut s = fresh_timeline();
        s.set_name(&"x".repeat(MAX_NAME_LEN + 500));
        assert_eq!(utf16_len(&tl(&s).metadata.name), MAX_NAME_LEN);
    }

    #[test]
    fn leaves_a_name_at_exactly_max_name_len_untouched() {
        let mut s = fresh_timeline();
        let exact = "y".repeat(MAX_NAME_LEN);
        s.set_name(&exact);
        assert_eq!(tl(&s).metadata.name, exact);
    }

    #[test]
    fn truncates_a_pasted_boss_name_to_max_name_len() {
        let mut s = fresh_timeline();
        s.set_boss_name(&"b".repeat(MAX_NAME_LEN + 500));
        assert_eq!(utf16_len(&tl(&s).metadata.boss_name), MAX_NAME_LEN);
    }

    fn type_named<'a>(s: &'a TimelineStore, id: &str) -> Option<&'a BossAbilityType> {
        tl(s).boss_ability_types.iter().find(|t| t.id == id)
    }

    #[test]
    fn truncates_add_boss_ability_type_name_to_max_name_len() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, &"a".repeat(MAX_NAME_LEN + 500), 0.0);
        let ty = type_named(&s, &id).expect("type exists");
        assert_eq!(utf16_len(&ty.name), MAX_NAME_LEN);
    }

    #[test]
    fn truncates_update_boss_ability_type_name_to_max_name_len() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "short", 0.0);
        s.update_boss_ability_type(
            &id,
            BossTypePatch {
                name: Some("c".repeat(MAX_NAME_LEN + 500)),
                ..Default::default()
            },
        )
        .unwrap();
        let ty = type_named(&s, &id).expect("type exists");
        assert_eq!(utf16_len(&ty.name), MAX_NAME_LEN);
    }

    #[test]
    fn detects_duplicate_type_names_after_truncation_collapses_them() {
        let mut s = fresh_timeline();
        // exactly MAX_NAME_LEN chars
        let base_name = format!("{:x<width$}", "Death", width = MAX_NAME_LEN);
        add_type(&mut s, &base_name, 0.0);
        // Different input, same truncated form -> must collide
        let longer = format!("{base_name}yyyyy");
        let err = s
            .add_boss_ability_type(boss_type_input(&longer, 0.0))
            .unwrap_err();
        assert!(err.to_string().contains("Death"), "{err}");
    }

    #[test]
    fn truncates_type_description_to_max_desc_len_on_add() {
        let mut s = fresh_timeline();
        let mut input = boss_type_input("with-desc", 0.0);
        input.description = Some("d".repeat(MAX_DESC_LEN + 500));
        let id = s.add_boss_ability_type(input).unwrap();
        let ty = type_named(&s, &id).expect("type exists");
        assert_eq!(ty.description.as_deref().map(utf16_len), Some(MAX_DESC_LEN));
    }

    #[test]
    fn truncates_type_description_to_max_desc_len_on_update() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "edit-desc", 0.0);
        s.update_boss_ability_type(
            &id,
            BossTypePatch {
                description: Some("e".repeat(MAX_DESC_LEN + 500)),
                ..Default::default()
            },
        )
        .unwrap();
        let ty = type_named(&s, &id).expect("type exists");
        assert_eq!(ty.description.as_deref().map(utf16_len), Some(MAX_DESC_LEN));
    }

    #[test]
    fn truncates_add_phase_name_to_max_name_len() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, &"p".repeat(MAX_NAME_LEN + 500)).unwrap();
        let added = phases(&s).into_iter().find(|p| p.start_time == 100.0);
        assert_eq!(added.map(|p| utf16_len(&p.name)), Some(MAX_NAME_LEN));
    }

    #[test]
    fn truncates_set_slot_label_to_max_name_len() {
        let mut s = fresh_timeline();
        s.set_slot_label(0, Some(&"s".repeat(MAX_NAME_LEN + 500)));
        let label = tl(&s).roster[0].name_label.as_deref().map(utf16_len);
        assert_eq!(label, Some(MAX_NAME_LEN));
    }

    #[test]
    fn truncates_rename_phase_name_to_max_name_len() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, "short").unwrap();
        let phase_id = phases(&s)
            .into_iter()
            .find(|p| p.start_time == 100.0)
            .map(|p| p.id)
            .unwrap_or_default();
        s.rename_phase(&phase_id, &"r".repeat(MAX_NAME_LEN + 500));
        let phase = phases(&s).into_iter().find(|p| p.id == phase_id);
        assert_eq!(phase.map(|p| utf16_len(&p.name)), Some(MAX_NAME_LEN));
    }

    #[test]
    fn add_boss_ability_type_rejects_a_whitespace_only_name() {
        let mut s = fresh_timeline();
        let err = s
            .add_boss_ability_type(boss_type_input("   \t  ", 0.0))
            .unwrap_err();
        assert_eq!(err, StoreError::EmptyName);
    }

    #[test]
    fn update_boss_ability_type_rejects_a_whitespace_only_name() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "real", 0.0);
        let err = s
            .update_boss_ability_type(
                &id,
                BossTypePatch {
                    name: Some("   ".to_string()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(err, StoreError::EmptyName);
    }

    fn is_phase_n(name: &str) -> bool {
        name.strip_prefix("Phase ")
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    }

    #[test]
    fn rename_phase_falls_back_to_phase_n_when_given_whitespace() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, "Initial").unwrap();
        let phase_id = phases(&s)
            .into_iter()
            .find(|p| p.start_time == 100.0)
            .map(|p| p.id)
            .unwrap_or_default();
        s.rename_phase(&phase_id, "   ");
        let phase = phases(&s)
            .into_iter()
            .find(|p| p.id == phase_id)
            .expect("phase exists");
        assert!(is_phase_n(&phase.name), "{}", phase.name);
    }

    #[test]
    fn add_phase_falls_back_to_phase_n_when_given_whitespace() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, "   ").unwrap();
        let phase = phases(&s)
            .into_iter()
            .find(|p| p.start_time == 100.0)
            .expect("phase exists");
        assert!(is_phase_n(&phase.name), "{}", phase.name);
    }

    #[test]
    fn set_slot_label_clears_the_label_when_given_whitespace() {
        let mut s = fresh_timeline();
        s.set_slot_label(0, Some("Real Label"));
        assert_eq!(tl(&s).roster[0].name_label.as_deref(), Some("Real Label"));
        s.set_slot_label(0, Some("   "));
        assert_eq!(tl(&s).roster[0].name_label, None);
    }

    #[test]
    fn preserves_newlines_inside_a_description_only_the_length_is_capped() {
        let mut s = fresh_timeline();
        let mut input = boss_type_input("multiline", 0.0);
        input.description = Some("line 1\nline 2\nline 3".to_string());
        let id = s.add_boss_ability_type(input).unwrap();
        let ty = type_named(&s, &id).expect("type exists");
        assert_eq!(ty.description.as_deref(), Some("line 1\nline 2\nline 3"));
    }
}

mod dangerous_unicode_sanitization {
    use super::*;

    fn type_name(s: &TimelineStore, id: &str) -> Option<String> {
        tl(s)
            .boss_ability_types
            .iter()
            .find(|x| x.id == id)
            .map(|t| t.name.clone())
    }

    #[test]
    fn strips_an_rlo_inside_a_pasted_boss_name() {
        let mut s = fresh_timeline();
        // U+202E RLO would flip rendering direction; must not survive into storage.
        s.set_boss_name("Boss\u{202e}Name");
        assert_eq!(tl(&s).metadata.boss_name, "BossName");
    }

    #[test]
    fn strips_a_bom_and_zero_width_space_inside_a_fight_name() {
        let mut s = fresh_timeline();
        s.set_name("\u{feff}My\u{200b}Fight");
        assert_eq!(tl(&s).metadata.name, "MyFight");
    }

    #[test]
    fn converts_nbsp_inside_a_type_name_to_a_regular_space() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Death\u{a0}Sentence", 0.0);
        assert_eq!(type_name(&s, &id).as_deref(), Some("Death Sentence"));
    }

    #[test]
    fn rejects_an_nbsp_padded_duplicate_of_an_existing_type_name() {
        let mut s = fresh_timeline();
        add_type(&mut s, "Death Sentence", 0.0);
        // "Death<NBSP>Sentence" must collide with "Death Sentence"
        let err = s
            .add_boss_ability_type(boss_type_input("Death\u{a0}Sentence", 0.0))
            .unwrap_err();
        assert!(err.to_string().to_lowercase().contains("already exists"));
    }

    #[test]
    fn rejects_a_zwj_padded_duplicate_of_an_existing_type_name() {
        let mut s = fresh_timeline();
        add_type(&mut s, "DeathSentence", 0.0);
        let err = s
            .add_boss_ability_type(boss_type_input("Death\u{200d}Sentence", 0.0))
            .unwrap_err();
        assert!(err.to_string().to_lowercase().contains("already exists"));
    }

    #[test]
    fn strips_c0_controls_from_a_type_name_on_add() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Boss\u{7}Name\u{1b}", 0.0);
        assert_eq!(type_name(&s, &id).as_deref(), Some("BossName"));
    }

    #[test]
    fn preserves_a_zwj_inside_an_emoji_family_in_a_phase_name() {
        let mut s = fresh_timeline();
        // Family emoji must survive intact
        let family = "Phase \u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467}\u{200d}\u{1F466}";
        phase_add(&mut s, 100.0, family).unwrap();
        let phase = phases(&s)
            .into_iter()
            .find(|p| p.start_time == 100.0)
            .expect("phase exists");
        assert_eq!(phase.name, family);
    }
}

mod quantity_caps {
    use super::*;

    #[test]
    fn rejects_add_boss_ability_type_past_max_boss_ability_types() {
        let mut s = fresh_timeline();
        // Seed the array up to the cap directly to keep the test cheap.
        seed(&mut s, |d| {
            d.boss_ability_types = (0..MAX_BOSS_ABILITY_TYPES)
                .map(|i| boss_type_raw(&format!("t{i}"), &format!("T{i}")))
                .collect();
        });
        let res = s.add_boss_ability_type(boss_type_input("One Too Many", 0.0));
        assert_eq!(
            res,
            Err(StoreError::LimitExceeded {
                collection: LimitCollection::BossAbilityTypes,
                cap: MAX_BOSS_ABILITY_TYPES,
            })
        );
    }

    #[test]
    fn rejects_add_boss_ability_instance_past_max_boss_ability_instances() {
        let mut s = fresh_timeline();
        seed(&mut s, |d| {
            d.boss_ability_types = vec![boss_type_raw("t0", "T0")];
            d.boss_ability_instances = (0..MAX_BOSS_ABILITY_INSTANCES)
                .map(|i| boss_inst_raw(&format!("i{i}"), "t0", i as f64))
                .collect();
        });
        let res = s.add_boss_ability_instance(boss_instance_input("t0", 0.0));
        assert_eq!(
            res,
            Err(StoreError::LimitExceeded {
                collection: LimitCollection::BossAbilityInstances,
                cap: MAX_BOSS_ABILITY_INSTANCES,
            })
        );
    }

    #[test]
    fn rejects_add_mitigation_instance_past_max_mitigation_instances() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        seed(&mut s, |d| {
            d.mitigation_instances = (0..MAX_MITIGATION_INSTANCES)
                .map(|i| MitigationInstance {
                    id: format!("m{i}"),
                    type_id: RAMPART.to_string(),
                    player_slot_id: slot_id.clone(),
                    effect_time: i as f64,
                    ..Default::default()
                })
                .collect();
        });
        let res = s.add_mitigation_instance(mit_input(RAMPART, &slot_id, 0.0));
        assert_eq!(
            res,
            Err(StoreError::LimitExceeded {
                collection: LimitCollection::MitigationInstances,
                cap: MAX_MITIGATION_INSTANCES,
            })
        );
    }

    #[test]
    fn rejects_add_phase_past_max_phases() {
        let mut s = fresh_timeline();
        // First add_phase seeds an implicit Phase 1, so MAX_PHASES - 1 adds reach
        // the cap and the next throws.
        for i in 1..MAX_PHASES {
            phase_add(&mut s, i as f64, &format!("Phase {}", i + 1)).unwrap();
        }
        assert_eq!(tl(&s).phases.len(), MAX_PHASES);
        let res = phase_add(&mut s, (MAX_PHASES + 1) as f64, "overflow");
        assert!(is_limit_exceeded(&res));
    }

    #[test]
    fn replace_boss_timeline_rejects_payloads_past_any_cap() {
        let mut s = fresh_timeline();
        let oversized_types = BossTimelineFile {
            schema_version: TIMELINE_SCHEMA_VERSION,
            kind: "boss_timeline".to_string(),
            boss_name: "B".to_string(),
            fight_duration_sec: 600.0,
            boss_ability_types: (0..=MAX_BOSS_ABILITY_TYPES)
                .map(|i| boss_type_raw(&format!("t{i}"), &format!("T{i}")))
                .collect(),
            boss_ability_instances: Vec::new(),
            phases: Vec::new(),
        };
        let res = s.replace_boss_timeline(&oversized_types);
        assert!(is_limit_exceeded(&res));
    }
}

// ─── State-coupling cascades ───────────────────────────────────────────────
// Per CONTEXT.md the boss timeline anchors mits -- re-import wipes them; trimming
// fight_duration_sec culls instances past the cut; deleting a type cascades to
// its instances; offset-glued children follow parent drags. These tests pin the
// invariants when many records sit on either side of the boundary.

mod s5_1_trim_fight_duration_with_many_records {
    use super::*;

    #[test]
    fn drops_every_boss_instance_past_the_cut_and_keeps_every_one_at_or_before() {
        let mut s = fresh_timeline();
        let boss_type_id = add_type(&mut s, "Pulse", 10_000.0);
        // 500 instances spread 0..499s; 1300 above the cut at the cap is impractical
        // so we sit comfortably under MAX_BOSS_ABILITY_INSTANCES (1000).
        for t in 0..500 {
            add_instance(&mut s, &boss_type_id, f64::from(t));
        }
        s.set_fight_duration(60.0);
        let survivors = &tl(&s).boss_ability_instances;
        assert_eq!(survivors.len(), 61); // 0..60 inclusive
        assert!(survivors.iter().all(|i| i.effect_time <= 60.0));
        assert!(survivors.iter().any(|i| i.effect_time == 60.0));
    }

    #[test]
    fn drops_mits_whose_effect_time_is_past_the_cut_regardless_of_footprint() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        // 50 mits, every 5s up to 245s. With Rampart's 90s cooldown, the last
        // surviving placement at 60 has a footprint reaching to 150 -- well past
        // the new end. set_fight_duration must keep it (footprint may overflow,
        // effect_time may not).
        for t in (0..=245).step_by(5) {
            seed(&mut s, |d| {
                d.mitigation_instances.push(MitigationInstance {
                    id: format!("m-{t}"),
                    type_id: RAMPART.to_string(),
                    player_slot_id: slot_id.clone(),
                    effect_time: f64::from(t),
                    ..Default::default()
                });
            });
        }
        assert_eq!(tl(&s).mitigation_instances.len(), 50);
        s.set_fight_duration(60.0);
        let survivors = &tl(&s).mitigation_instances;
        // 0,5,10,15,20,25,30,35,40,45,50,55,60 = 13 placements at effect_time <= 60
        assert_eq!(survivors.len(), 13);
        assert!(survivors.iter().all(|m| m.effect_time <= 60.0));
    }

    #[test]
    fn clears_a_stale_selection_when_the_trimmed_cut_removes_the_selected_instance() {
        let mut s = fresh_timeline();
        let boss_type_id = add_type(&mut s, "Pulse", 0.0);
        let inst_id = add_instance(&mut s, &boss_type_id, 120.0);
        s.select_boss_instance(&inst_id);
        s.set_fight_duration(60.0);
        assert_eq!(s.selected_instance(), None);
    }
}

mod s5_2_delete_type_cascades_but_preserves_mits {
    use super::*;

    #[test]
    fn removing_a_type_drops_every_instance_referencing_it_mits_untouched() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        let doomed_type = add_type(&mut s, "Doomed", 0.0);
        let survivor_type = add_type(&mut s, "Survivor", 0.0);
        for t in 0..200 {
            add_instance(&mut s, &doomed_type, f64::from(t));
        }
        add_instance(&mut s, &survivor_type, 500.0);
        // Mit placed independently of any boss type -- must survive the cascade.
        add_mit(&mut s, RAMPART, &slot_id, 30.0);
        s.remove_boss_ability_type(&doomed_type);
        let d = tl(&s);
        let type_ids: Vec<String> = d.boss_ability_types.iter().map(|t| t.id.clone()).collect();
        assert_eq!(type_ids, vec![survivor_type.clone()]);
        assert_eq!(d.boss_ability_instances.len(), 1);
        assert_eq!(d.boss_ability_instances[0].type_id, survivor_type);
        // Mits are not tied to boss types, so the count is unchanged.
        assert_eq!(d.mitigation_instances.len(), 1);
    }

    #[test]
    fn clears_a_selection_that_pointed_at_one_of_the_cascaded_instances() {
        let mut s = fresh_timeline();
        let doomed_type = add_type(&mut s, "Doomed", 0.0);
        let inst_id = add_instance(&mut s, &doomed_type, 10.0);
        s.select_boss_instance(&inst_id);
        s.remove_boss_ability_type(&doomed_type);
        assert_eq!(s.selected_instance(), None);
    }
}

// The domain rule in phase_ordinal_for (`effect_time < phases[i].start_time`)
// is unit-tested in domain/phases.rs. This test confirms the same rule holds
// when a boss instance lands on the exact start_time of a user-added phase.
mod s5_3_phase_boundary_collision_next_phase_claims_it {
    use super::*;

    #[test]
    fn a_boss_instance_at_effect_time_eq_phase_start_time_lives_in_the_new_phase() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, "Adds").unwrap();
        let type_id = add_type(&mut s, "Tower", 0.0);
        add_instance(&mut s, &type_id, 100.0);
        let d = tl(&s);
        assert_eq!(d.boss_ability_instances.len(), 1);
        // Phase ordinal lookup: t=100 sits in the second phase (the Adds phase),
        // not the implicit Phase 1.
        assert_eq!(phase_ordinal_for(100.0, &d.phases), Some(2));
        assert_eq!(phase_ordinal_for(99.0, &d.phases), Some(1));
    }
}

mod s5_7_offset_glue_preserves_child_zone_membership {
    use super::*;

    #[test]
    fn dragging_sun_signs_parent_to_t_0_keeps_the_child_inside_the_new_exec_zone() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "ast.neutral_sect", &slot_id, 200.0);
        let parent_id = mits_of_type(&s, "ast.neutral_sect")[0].id.clone();
        // Default Sun Sign auto-spawn position: parent + 2.
        let before = mits_of_type(&s, "ast.sun_sign")[0].clone();
        assert_eq!(before.effect_time, 202.0);
        // Drag the parent all the way to 0. The child must move by the same delta.
        s.update_mitigation_instance(
            &parent_id,
            MitInstancePatch {
                effect_time: Some(0.0),
                ..Default::default()
            },
        );
        let after = mits_of_type(&s, "ast.sun_sign")[0].clone();
        assert_eq!(after.effect_time, 2.0);
        // Zone membership preserved: child sits at parent+2 inside parent..parent+30.
        let parent_now = mits_of_type(&s, "ast.neutral_sect")[0].clone();
        assert!(after.effect_time > parent_now.effect_time);
        assert!(after.effect_time < parent_now.effect_time + 30.0);
    }

    #[test]
    fn dragging_the_parent_past_fight_duration_is_not_a_store_concern_ui_clamps() {
        // The store accepts whatever the mit bar delivers; offset-glue is pure.
        // Pinned here so a future refactor doesn't accidentally start clamping in
        // the store -- UI is the right place because clamp inputs (px/sec, lane
        // width, neighbor footprints) are view-layer concerns.
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, 0.0);
        let coat_id = mits_of_type(&s, "pct.tempera_coat")[0].id.clone();
        // Set parent to 10_000 -- silly value, but the store should not silently
        // discard it: clamping is the UI's job at the drag boundary.
        s.update_mitigation_instance(
            &coat_id,
            MitInstancePatch {
                effect_time: Some(10_000.0),
                ..Default::default()
            },
        );
        let grassa = mits_of_type(&s, "pct.tempera_grassa")[0].clone();
        // Child rides the same delta (10_000); the rendering layer is what would
        // hide it past the lane edge.
        assert_eq!(grassa.effect_time, 10_002.0);
    }
}

mod full_heal_flag_toggle_chip_no_full_heal {
    use super::*;

    // Raidwide hit at `time`; unique type per call to dodge the duplicate-name guard.
    fn add_raidwide_at(s: &mut TimelineStore, time: f64) -> String {
        let n = s.timeline().map_or(0, |d| d.boss_ability_types.len());
        let type_id = add_type(s, &format!("RW@{time}-{n}"), 50_000.0);
        add_instance(s, &type_id, time)
    }

    fn flags_of(s: &TimelineStore, inst_id: &str) -> Vec<String> {
        tl(s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == inst_id)
            .map(|i| i.no_full_heal_slot_ids.clone())
            .unwrap_or_default()
    }

    #[test]
    fn toggle_marks_then_clears_the_slot_on_the_hitting_raidwide_instance() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let inst_id = add_raidwide_at(&mut s, 10.0);
        s.toggle_chip_no_full_heal(10.0, &s0);
        assert_eq!(flags_of(&s, &inst_id), vec![s0.clone()]);
        s.toggle_chip_no_full_heal(10.0, &s0);
        assert_eq!(flags_of(&s, &inst_id), Vec::<String>::new());
    }

    #[test]
    fn a_targeted_hit_only_accepts_the_toggle_on_a_slot_it_actually_hits() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let s2 = roster_slot_id(&s, 2);
        let type_id = s
            .add_boss_ability_type(BossTypeInput {
                name: "TB".to_string(),
                base_damage: 80_000.0,
                damage_type: DamageType::Physical,
                target_pattern: TargetPattern::Targeted,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            })
            .unwrap();
        let inst_id = s
            .add_boss_ability_instance(BossInstanceInput {
                type_id,
                effect_time: 20.0,
                target_slot_ids: vec![s0.clone()],
                ..Default::default()
            })
            .unwrap();
        // s2 isn't hit -> no-op.
        s.toggle_chip_no_full_heal(20.0, &s2);
        assert_eq!(flags_of(&s, &inst_id), Vec::<String>::new());
        // s0 is hit -> flagged.
        s.toggle_chip_no_full_heal(20.0, &s0);
        assert_eq!(flags_of(&s, &inst_id), vec![s0.clone()]);
    }

    #[test]
    fn writes_the_flag_to_every_instance_in_a_simultaneous_bucket_or_merge_consistency() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let a = add_raidwide_at(&mut s, 30.0);
        let b = add_raidwide_at(&mut s, 30.0);
        s.toggle_chip_no_full_heal(30.0, &s0);
        assert_eq!(flags_of(&s, &a), vec![s0.clone()]);
        assert_eq!(flags_of(&s, &b), vec![s0.clone()]);
        // Toggling again clears both.
        s.toggle_chip_no_full_heal(30.0, &s0);
        assert_eq!(flags_of(&s, &a), Vec::<String>::new());
        assert_eq!(flags_of(&s, &b), Vec::<String>::new());
    }

    #[test]
    fn toggling_a_time_slot_with_no_hitting_instance_is_a_no_op() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let inst_id = add_raidwide_at(&mut s, 10.0);
        let before = s.timeline().cloned().expect("timeline");
        s.toggle_chip_no_full_heal(999.0, &s0);
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
        assert_eq!(flags_of(&s, &inst_id), Vec::<String>::new());
    }
}

mod reorder_slot {
    use super::*;

    fn slot_ids(s: &TimelineStore) -> Vec<String> {
        tl(s).roster.iter().map(|sl| sl.id.clone()).collect()
    }

    fn permuted(ids: &[String], order: [usize; 8]) -> Vec<String> {
        order.iter().map(|&i| ids[i].clone()).collect()
    }

    #[test]
    fn permutes_the_roster_for_an_adjacent_move() {
        let mut s = fresh_timeline();
        let ids = slot_ids(&s);
        s.reorder_slot(0, 1);
        assert_eq!(slot_ids(&s), permuted(&ids, [1, 0, 2, 3, 4, 5, 6, 7]));
    }

    #[test]
    fn permutes_the_roster_for_a_far_move_last_to_first() {
        let mut s = fresh_timeline();
        let ids = slot_ids(&s);
        s.reorder_slot(7, 0);
        assert_eq!(slot_ids(&s), permuted(&ids, [7, 0, 1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn permutes_damage_per_player_in_lockstep_with_the_roster() {
        let mut s = fresh_timeline();
        let type_id = add_type(&mut s, "RW", 1000.0);
        let inst_id = add_instance(&mut s, &type_id, 10.0);
        // Seed a position-keyed observed_damage entry directly (no public action yet).
        seed(&mut s, |d| {
            for i in d
                .boss_ability_instances
                .iter_mut()
                .filter(|i| i.id == inst_id)
            {
                i.observed_damage = vec![ObservedDamageEntry {
                    source_label: "Sample".to_string(),
                    imported_at: "2026-01-01T00:00:00.000Z".to_string(),
                    damage_per_player: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
                }];
            }
        });

        s.reorder_slot(0, 2);

        let inst = tl(&s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == inst_id)
            .expect("instance exists");
        // move([0..7], 0 -> 2): drop index 0, reinsert at 2.
        assert_eq!(
            inst.observed_damage[0].damage_per_player,
            vec![1.0, 2.0, 0.0, 3.0, 4.0, 5.0, 6.0, 7.0]
        );
    }

    #[test]
    fn permutes_a_short_damage_per_player_with_splice_semantics() {
        // The loader only requires an array of numbers (no length check); `to` is
        // clamped to the array end: [1,2,3] with 0 -> 5 is
        // [2,3,1].
        let mut s = fresh_timeline();
        let type_id = add_type(&mut s, "RW", 1000.0);
        let inst_id = add_instance(&mut s, &type_id, 10.0);
        seed(&mut s, |d| {
            for i in d
                .boss_ability_instances
                .iter_mut()
                .filter(|i| i.id == inst_id)
            {
                i.observed_damage = vec![ObservedDamageEntry {
                    source_label: "Sample".to_string(),
                    imported_at: "2026-01-01T00:00:00.000Z".to_string(),
                    damage_per_player: vec![1.0, 2.0, 3.0],
                }];
            }
        });

        s.reorder_slot(0, 5);

        let inst = tl(&s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == inst_id)
            .expect("instance exists");
        assert_eq!(
            inst.observed_damage[0].damage_per_player,
            vec![2.0, 3.0, 1.0]
        );
    }

    #[test]
    fn leaves_mits_selection_and_hp_labels_untouched() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        s.set_slot_hp(0, Some(180_000.0), &defaults());
        s.set_slot_label(0, Some("MT"));
        let mit_id = add_mit(&mut s, RAMPART, &s0, 10.0);
        s.select_mit_instance(&mit_id);
        let mits_before = tl(&s).mitigation_instances.clone();

        s.reorder_slot(0, 3);

        let d = tl(&s);
        // Mit array is identical (binds by slot ID, not position). A Rust Vec has
        // no shared identity, so value equality is asserted.
        assert_eq!(d.mitigation_instances, mits_before);
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Mit, &mit_id).as_ref()
        );
        // The slot's HP/label travels with it to index 3.
        let moved = d.roster.iter().find(|sl| sl.id == s0).expect("slot exists");
        assert_eq!(moved.hp, Some(180_000.0));
        assert_eq!(moved.name_label.as_deref(), Some("MT"));
        assert_eq!(d.roster[3].id, s0);
    }

    #[test]
    fn is_a_no_op_for_from_eq_to_and_out_of_range_indices() {
        let mut s = fresh_timeline();
        let before = s.timeline().cloned().expect("timeline");
        s.reorder_slot(2, 2);
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
        // A usize index cannot be negative; the nearest unrepresentable case is
        // the largest index.
        s.reorder_slot(usize::MAX, 3);
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
        s.reorder_slot(0, 8);
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
    }

    #[test]
    fn undo_restores_the_prior_order_in_one_step_redo_re_applies() {
        let mut s = fresh_timeline();
        let mut history = History::new();
        history.sync(s.timeline()); // the recorder starts after the fixture
        let ids = slot_ids(&s);
        let swapped = permuted(&ids, [1, 0, 2, 3, 4, 5, 6, 7]);

        s.reorder_slot(0, 1);
        history.sync(s.timeline());
        assert_eq!(slot_ids(&s), swapped);
        assert_eq!(history.past().len(), 1);

        history.undo(&mut s);
        history.sync(s.timeline());
        assert_eq!(slot_ids(&s), ids);

        history.redo(&mut s);
        history.sync(s.timeline());
        assert_eq!(slot_ids(&s), swapped);
    }
}

// ─── The Arc identity / touch / rejected-action contracts ────────────────────

mod arc_contracts {
    use super::*;

    fn same_arc(a: &TimelineStore, b: &Arc<TimelineFile>) -> bool {
        a.timeline().is_some_and(|t| Arc::ptr_eq(t, b))
    }

    #[test]
    fn actions_without_a_timeline_do_nothing() {
        let mut s = TimelineStore::new();
        s.clear_timeline();
        s.set_name("x");
        s.set_fight_duration(10.0);
        s.reorder_slot(0, 1);
        s.remove_mitigation_instance("m");
        s.deselect_instance();
        assert!(s.timeline().is_none());
        assert_eq!(phase_add(&mut s, 5.0, "x"), Ok(()));
        // A fresh id is returned even though nothing was added.
        let id = s.add_boss_ability_instance(boss_instance_input("t", 1.0));
        assert!(id.is_ok_and(|i| !i.is_empty()));
        assert!(s.timeline().is_none());
        // Selection works without a timeline.
        s.select_boss_instance("b");
        assert_eq!(s.selected_instance(), sel(SelectedKind::Boss, "b").as_ref());
    }

    #[test]
    fn a_document_change_installs_a_new_arc_and_stamps_updated_at() {
        let mut s = fresh_timeline();
        let before = s.timeline().cloned().expect("timeline");
        // updated_at has millisecond precision; make sure the clock moves on.
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.set_name("renamed");
        assert!(!same_arc(&s, &before));
        // The previous snapshot is untouched (structural sharing for undo).
        assert_eq!(before.metadata.name, "test");
        assert_eq!(tl(&s).metadata.name, "renamed");
        assert_eq!(tl(&s).metadata.created_at, before.metadata.created_at);
        assert!(tl(&s).metadata.updated_at > before.metadata.updated_at);
    }

    #[test]
    fn load_timeline_keeps_the_given_arc_and_does_not_stamp() {
        let mut s = TimelineStore::new();
        let doc = Arc::new(crate::persistence::serialize::new_timeline("loaded"));
        s.select_mit_instance("stale");
        s.load_timeline(doc.clone());
        assert!(same_arc(&s, &doc));
        assert_eq!(s.selected_instance(), None);
        s.close_timeline();
        assert!(s.timeline().is_none());
    }

    #[test]
    fn no_op_actions_leave_the_same_arc_in_place() {
        let mut s = fresh_timeline();
        add_boss_hit_at(&mut s, 5.0);
        let before = s.timeline().cloned().expect("timeline");
        // same job, out-of-range slot, unknown phase id, first-phase delete
        s.set_slot_job(0, JobOrUnset::Job(Job::DRK), &defaults());
        s.set_slot_job(8, JobOrUnset::Job(Job::DRK), &defaults());
        s.rename_phase("nope", "x");
        s.delete_phase("nope");
        assert_eq!(s.set_phase_start_time("nope", 5.0), Ok(()));
        s.reorder_slot(3, 3);
        s.toggle_chip_no_full_heal(999.0, "nope");
        assert!(same_arc(&s, &before));
    }

    #[test]
    fn actions_that_always_touch_install_a_new_arc_even_when_nothing_changed() {
        let mut s = fresh_timeline();
        let mut check = |f: &mut dyn FnMut(&mut TimelineStore)| {
            let before = s.timeline().cloned().expect("timeline");
            f(&mut s);
            assert!(!same_arc(&s, &before));
        };
        check(&mut |s| s.clear_timeline());
        check(&mut |s| s.set_slot_label(99, Some("x")));
        check(&mut |s| s.set_slot_hp(99, Some(5.0), &defaults()));
        check(&mut |s| s.remove_boss_ability_type("nope"));
        check(&mut |s| s.remove_boss_ability_instance("nope"));
        check(&mut |s| s.remove_mitigation_instance("nope"));
        check(&mut |s| s.update_boss_ability_instance("nope", BossInstancePatch::default()));
        check(&mut |s| s.update_mitigation_instance("nope", MitInstancePatch::default()));
        check(&mut |s| s.apply_gated_restack(&[], None));
        check(&mut |s| s.apply_job_defaults_to_roster(&defaults()));
        check(&mut |s| s.set_pre_pull_duration(0.0));
        check(&mut |s| s.set_fight_duration(600.0));
        check(&mut |s| {
            s.update_boss_ability_type("nope", BossTypePatch::default())
                .unwrap();
        });
    }

    #[test]
    fn rejected_actions_leave_the_store_untouched() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Alpha", 0.0);
        add_type(&mut s, "Beta", 0.0);
        phase_add(&mut s, 100.0, "A").unwrap();
        s.select_boss_instance("sel");
        let before = s.timeline().cloned().expect("timeline");

        // duplicate / empty names (add and update)
        assert_eq!(
            s.add_boss_ability_type(boss_type_input(" beta ", 0.0)),
            Err(StoreError::DuplicateName {
                name: "beta".to_string(),
                tank_buster: false
            })
        );
        assert_eq!(
            s.update_boss_ability_type(
                &id,
                BossTypePatch {
                    name: Some("BETA".to_string()),
                    base_damage: Some(5.0), // must not be applied either
                    ..Default::default()
                }
            ),
            Err(StoreError::DuplicateName {
                name: "BETA".to_string(),
                tank_buster: false
            })
        );
        assert_eq!(
            s.add_boss_ability_type(boss_type_input("", 0.0)),
            Err(StoreError::EmptyName)
        );
        // phase rejections
        assert!(is_phase_rejected(&phase_add(&mut s, 100.0, "dup")));
        assert!(is_phase_rejected(&phase_add(&mut s, 5000.0, "far")));
        assert!(is_phase_rejected(&phase_add(&mut s, f64::NAN, "nan")));
        let first = phases(&s)[0].id.clone();
        assert!(is_phase_rejected(&s.set_phase_start_time(&first, 5.0)));

        assert!(same_arc(&s, &before));
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, "sel").as_ref()
        );
    }

    #[test]
    fn updating_a_type_with_its_own_name_is_not_a_duplicate() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Alpha", 0.0);
        s.update_boss_ability_type(
            &id,
            BossTypePatch {
                name: Some("  ALPHA ".to_string()),
                base_damage: Some(12_345.6),
                ..Default::default()
            },
        )
        .unwrap();
        let ty = &tl(&s).boss_ability_types[0];
        assert_eq!(ty.name, "ALPHA");
        assert_eq!(ty.base_damage, 12_346.0);
    }

    #[test]
    fn base_damage_is_rounded_and_clamped_on_add_and_update() {
        let mut s = fresh_timeline();
        let a = add_type(&mut s, "A", -50.0);
        let b = add_type(&mut s, "B", 99_999_999.0);
        let c = add_type(&mut s, "C", 2.5);
        let dmg = |s: &TimelineStore, id: &str| {
            tl(s)
                .boss_ability_types
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.base_damage)
        };
        assert_eq!(dmg(&s, &a), Some(0.0));
        assert_eq!(dmg(&s, &b), Some(MAX_BASE_DAMAGE));
        assert_eq!(dmg(&s, &c), Some(3.0));
        s.update_boss_ability_type(
            &c,
            BossTypePatch {
                base_damage: Some(-1.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(dmg(&s, &c), Some(0.0));
    }

    #[test]
    fn store_error_messages_have_the_expected_text() {
        let duplicate = |tank_buster| {
            StoreError::DuplicateName {
                name: "Cleave".to_string(),
                tank_buster,
            }
            .to_string()
        };
        assert_eq!(
            duplicate(false),
            "A boss ability named \"Cleave\" already exists in this timeline."
        );
        assert_eq!(
            duplicate(true),
            "A tank buster named \"Cleave\" already exists in this timeline."
        );
        assert_eq!(StoreError::EmptyName.to_string(), "Name is required.");
        let limit = |collection, cap| StoreError::LimitExceeded { collection, cap }.to_string();
        assert_eq!(
            limit(LimitCollection::BossAbilityTypes, 200),
            "Cannot add more than 200 boss ability types to a single timeline."
        );
        assert_eq!(
            limit(LimitCollection::BossAbilityInstances, 1000),
            "Cannot add more than 1000 boss ability instances to a single timeline."
        );
        assert_eq!(
            limit(LimitCollection::MitigationInstances, 2000),
            "Cannot add more than 2000 mitigation instances to a single timeline."
        );
        assert_eq!(
            limit(LimitCollection::Phases, 50),
            "Cannot add more than 50 phases to a single timeline."
        );
        let msg = |r: Result<(), StoreError>| r.unwrap_err().to_string();
        let mut s = fresh_timeline();
        assert_eq!(
            msg(phase_add(&mut s, 0.0, "x")),
            "Start time must be between 0 and 599 seconds (exclusive)."
        );
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        assert_eq!(
            msg(phase_add(&mut s, 100.0, "x")),
            "A phase already starts at that time."
        );
        let first = phases(&s)[0].id.clone();
        let a = phases(&s)[1].id.clone();
        assert_eq!(
            msg(s.set_phase_start_time(&first, 5.0)),
            "The first phase is pinned to 0:00 and cannot be moved."
        );
        assert_eq!(
            msg(s.set_phase_start_time(&a, 200.0)),
            "Start time must be strictly between 0 and 200 seconds."
        );
    }

    #[test]
    fn add_phase_rounds_start_time_and_uses_ordinal_fallback_names() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 99.6, "  ").unwrap();
        let got = phases(&s);
        assert_eq!(got[1].start_time, 100.0);
        assert_eq!(got[1].name, "Phase 2");
        phase_add(&mut s, 300.0, "").unwrap();
        assert_eq!(phases(&s)[2].name, "Phase 3");
    }

    #[test]
    fn rename_phase_whitespace_fallback_uses_the_position() {
        let mut s = fresh_timeline();
        phase_add(&mut s, 100.0, "A").unwrap();
        phase_add(&mut s, 200.0, "B").unwrap();
        let second = phases(&s)[1].id.clone();
        s.rename_phase(&second, "  ");
        assert_eq!(phases(&s)[1].name, "Phase 2");
    }

    #[test]
    fn set_slot_job_reseeds_hp_clears_manual_and_cascades_mits_but_keeps_selection() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        s.set_slot_hp(0, Some(180_000.0), &defaults());
        s.set_slot_label(0, Some("MT"));
        assert_eq!(tl(&s).roster[0].hp_manual, Some(true));
        let mit_id = add_mit(&mut s, RAMPART, &s0, 10.0);
        s.select_mit_instance(&mit_id);
        let mut hp_defaults = defaults();
        hp_defaults.hp.insert(Job::WAR, 150_000.0);

        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &hp_defaults);
        let slot = &tl(&s).roster[0];
        assert_eq!(slot.job, JobOrUnset::Job(Job::WAR));
        assert_eq!(slot.hp, Some(150_000.0));
        assert_eq!(slot.hp_manual, Some(false));
        assert_eq!(slot.name_label.as_deref(), Some("MT"));
        assert_eq!(tl(&s).mitigation_instances.len(), 0);
        // The (now dangling) selection is not cleared.
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Mit, &mit_id).as_ref()
        );

        s.set_slot_job(0, JobOrUnset::Unset, &hp_defaults);
        let slot = &tl(&s).roster[0];
        assert_eq!((slot.hp, slot.hp_manual), (None, None));
    }

    #[test]
    fn set_slot_hp_clamps_marks_manual_and_none_resets_to_the_default() {
        let mut s = fresh_timeline();
        let mut hp_defaults = defaults();
        hp_defaults.hp.insert(Job::DRK, 140_000.0);
        s.set_slot_hp(0, Some(5.0), &hp_defaults);
        assert_eq!(tl(&s).roster[0].hp, Some(SLOT_HP_MIN));
        assert_eq!(tl(&s).roster[0].hp_manual, Some(true));
        s.set_slot_hp(0, Some(9_999_999.0), &hp_defaults);
        assert_eq!(tl(&s).roster[0].hp, Some(SLOT_HP_MAX));
        s.set_slot_hp(0, None, &hp_defaults);
        assert_eq!(tl(&s).roster[0].hp, Some(140_000.0));
        assert_eq!(tl(&s).roster[0].hp_manual, Some(false));
        // unset slot + None drops HP entirely; unset slot + Some keeps the typed value
        s.set_slot_hp(1, None, &hp_defaults);
        assert_eq!(
            (tl(&s).roster[1].hp, tl(&s).roster[1].hp_manual),
            (None, None)
        );
        s.set_slot_hp(1, Some(120_000.0), &hp_defaults);
        assert_eq!(
            (tl(&s).roster[1].hp, tl(&s).roster[1].hp_manual),
            (Some(120_000.0), Some(true))
        );
    }

    #[test]
    fn apply_job_defaults_to_roster_skips_manual_and_unset_slots() {
        let mut s = fresh_timeline();
        s.set_slot_job(1, JobOrUnset::Job(Job::WAR), &defaults());
        s.set_slot_job(2, JobOrUnset::Job(Job::SCH), &defaults());
        s.set_slot_hp(2, Some(130_000.0), &defaults());
        let mut hp_defaults = defaults();
        hp_defaults.hp.insert(Job::DRK, 145_000.0);
        hp_defaults.hp.insert(Job::WAR, 150_000.0);
        hp_defaults.hp.insert(Job::SCH, 120_000.0);
        s.apply_job_defaults_to_roster(&hp_defaults);
        let d = tl(&s);
        assert_eq!(d.roster[0].hp, Some(145_000.0));
        assert_eq!(d.roster[1].hp, Some(150_000.0));
        assert_eq!(d.roster[2].hp, Some(130_000.0)); // hand-tuned: untouched
        assert_eq!((d.roster[3].hp, d.roster[3].hp_manual), (None, None)); // unset
    }

    #[test]
    fn set_slot_label_trims_and_leaves_other_slots_alone() {
        let mut s = fresh_timeline();
        let ids: Vec<String> = tl(&s).roster.iter().map(|sl| sl.id.clone()).collect();
        s.set_slot_label(3, Some("  Healer  "));
        assert_eq!(tl(&s).roster[3].name_label.as_deref(), Some("Healer"));
        assert_eq!(tl(&s).roster[2].name_label, None);
        let after: Vec<String> = tl(&s).roster.iter().map(|sl| sl.id.clone()).collect();
        assert_eq!(after, ids);
        s.set_slot_label(3, None);
        assert_eq!(tl(&s).roster[3].name_label, None);
    }

    #[test]
    fn set_fight_duration_clamps_and_keeps_a_valid_selection() {
        let mut s = fresh_timeline();
        let type_id = add_type(&mut s, "Pulse", 0.0);
        let early = add_instance(&mut s, &type_id, 10.0);
        s.select_boss_instance(&early);
        s.set_fight_duration(0.4);
        assert_eq!(tl(&s).metadata.fight_duration_sec, 1.0);
        // the selected instance at t=10 was culled
        assert_eq!(s.selected_instance(), None);
        s.set_fight_duration(99_999.0);
        assert_eq!(tl(&s).metadata.fight_duration_sec, MAX_FIGHT_DURATION_SEC);

        let keep = add_instance(&mut s, &type_id, 20.0);
        s.select_boss_instance(&keep);
        s.set_fight_duration(100.0);
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, &keep).as_ref()
        );
    }

    #[test]
    fn set_pre_pull_duration_culls_orphaned_gated_children_and_keeps_boss_selection() {
        let mut s = fresh_timeline_for_job(Job::PCT);
        let slot_id = roster_slot_id(&s, 0);
        s.set_pre_pull_duration(30.0);
        add_mit(&mut s, "pct.tempera_coat", &slot_id, -10.0);
        // Grassa is the child at -8.
        assert_eq!(mits_of_type(&s, "pct.tempera_grassa").len(), 1);
        s.select_boss_instance("some-boss");
        // Start -9: the coat (-10) is culled, the child (-8) passes the time filter
        // but goes with its parent.
        s.set_pre_pull_duration(9.0);
        assert_eq!(tl(&s).mitigation_instances.len(), 0);
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, "some-boss").as_ref()
        );
    }

    #[test]
    fn add_mitigation_instance_keeps_optional_fields_and_unknown_types_spawn_nothing() {
        let mut s = fresh_timeline();
        let slot_id = roster_slot_id(&s, 0);
        let id = s
            .add_mitigation_instance(MitInstanceInput {
                type_id: "does.not_exist".to_string(),
                player_slot_id: slot_id,
                effect_time: 7.0,
                target_slot_ids: Vec::new(),
                charge_row: Some(1),
                parent_instance_id: None,
                held_duration_seconds: Some(9.0),
            })
            .unwrap();
        assert_eq!(tl(&s).mitigation_instances.len(), 1);
        let m = &tl(&s).mitigation_instances[0];
        assert_eq!(m.id, id);
        assert_eq!(m.charge_row, Some(1.0));
        assert_eq!(m.held_duration_seconds, Some(9.0));
        assert!(m.coverage_overrides.is_empty());
    }

    #[test]
    fn default_child_positions_steps_by_two_seconds_after_the_parent() {
        assert_eq!(default_child_positions(10.0, 1), vec![12.0]);
        assert_eq!(default_child_positions(10.0, 2), vec![12.0, 14.0]);
        assert_eq!(default_child_positions(-4.0, 3), vec![-2.0, 0.0, 2.0]);
        assert_eq!(default_child_positions(0.0, 0), Vec::<f64>::new());
    }

    #[test]
    fn move_within_matches_splice_semantics() {
        let mut v = vec![0, 1, 2, 3, 4];
        move_within(&mut v, 1, 3);
        assert_eq!(v, vec![0, 2, 3, 1, 4]);
        move_within(&mut v, 4, 0);
        assert_eq!(v, vec![4, 0, 2, 3, 1]);
        move_within(&mut v, 9, 0); // out of range: untouched
        assert_eq!(v, vec![4, 0, 2, 3, 1]);
    }
}

// ─── Mind ────────────────────────────────────────────────────────────────────

mod mind {
    use super::*;
    use crate::domain::barrier_size::{MIND_DEFAULT, MIND_MAX, MIND_MIN};

    fn mind_defaults(pairs: &[(Job, f64)]) -> JobHpDefaults {
        let mut d = JobHpDefaults::new();
        d.mind = pairs.iter().copied().collect();
        d
    }

    #[test]
    fn set_slot_mind_stores_a_clamped_whole_number_on_a_healer_slot() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        s.set_slot_mind(0, Some(7_000.4), &defaults());
        assert_eq!(tl(&s).roster[0].mind, Some(7_000.0));
        s.set_slot_mind(0, Some(5.0), &defaults());
        assert_eq!(tl(&s).roster[0].mind, Some(MIND_MIN));
        s.set_slot_mind(0, Some(1e9), &defaults());
        assert_eq!(tl(&s).roster[0].mind, Some(MIND_MAX));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(true));
    }

    #[test]
    fn clearing_the_mind_reverts_to_the_job_default_as_default_derived() {
        let d = mind_defaults(&[(Job::SCH, 7_200.0)]);
        let mut s = fresh_timeline_for_job(Job::SCH);
        s.set_slot_mind(0, Some(7_000.0), &d);
        s.set_slot_mind(0, None, &d);
        assert_eq!(tl(&s).roster[0].mind, Some(7_200.0));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(false));
        // With no configured default it is the stock Mind.
        s.set_slot_mind(0, Some(7_000.0), &defaults());
        s.set_slot_mind(0, None, &defaults());
        assert_eq!(tl(&s).roster[0].mind, Some(MIND_DEFAULT));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(false));
    }

    #[test]
    fn set_slot_mind_reverts_a_non_finite_value_to_the_default() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        s.set_slot_mind(0, Some(7_000.0), &defaults());
        s.set_slot_mind(0, Some(f64::NAN), &defaults());
        assert_eq!(tl(&s).roster[0].mind, Some(MIND_DEFAULT));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(false));
    }

    #[test]
    fn set_slot_mind_ignores_non_healer_unset_and_out_of_range_slots() {
        let mut s = fresh_timeline_for_job(Job::DRK);
        let before = s.timeline().cloned().expect("timeline");
        s.set_slot_mind(0, Some(7_000.0), &defaults()); // tank
        s.set_slot_mind(1, Some(7_000.0), &defaults()); // unset
        s.set_slot_mind(8, Some(7_000.0), &defaults()); // out of range
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
        assert_eq!(tl(&s).roster[0].mind, None);
    }

    #[test]
    fn set_slot_mind_leaves_other_slots_alone() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        s.set_slot_job(1, JobOrUnset::Job(Job::WHM), &defaults());
        s.set_slot_mind(0, Some(7_000.0), &defaults());
        assert_eq!(tl(&s).roster[1].mind, Some(MIND_DEFAULT));
        assert_eq!(tl(&s).roster[1].mind_manual, Some(false));
    }

    #[test]
    fn a_healer_slot_takes_the_job_default_mind_when_it_gets_its_job() {
        let d = mind_defaults(&[(Job::WHM, 7_100.0)]);
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WHM), &d);
        s.set_slot_job(1, JobOrUnset::Job(Job::SCH), &d);
        s.set_slot_job(2, JobOrUnset::Job(Job::WAR), &d);
        let roster = &tl(&s).roster;
        assert_eq!(
            (roster[0].mind, roster[0].mind_manual),
            (Some(7_100.0), Some(false))
        );
        // Another healer without a configured default gets the stock Mind.
        assert_eq!(
            (roster[1].mind, roster[1].mind_manual),
            (Some(MIND_DEFAULT), Some(false))
        );
        // A non-healer carries no Mind.
        assert_eq!((roster[2].mind, roster[2].mind_manual), (None, None));
    }

    #[test]
    fn a_later_change_of_the_defaults_does_not_touch_a_seeded_slot_until_applied() {
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(
            0,
            JobOrUnset::Job(Job::WHM),
            &mind_defaults(&[(Job::WHM, 7_100.0)]),
        );
        s.set_slot_job(
            0,
            JobOrUnset::Job(Job::WHM),
            &mind_defaults(&[(Job::WHM, 8_000.0)]),
        );
        assert_eq!(tl(&s).roster[0].mind, Some(7_100.0), "same job: no re-seed");
    }

    #[test]
    fn set_slot_job_reseeds_mind_and_clears_the_hand_tuned_flag() {
        let d = mind_defaults(&[(Job::WHM, 7_100.0)]);
        let mut s = fresh_timeline_for_job(Job::SCH);
        s.set_slot_mind(0, Some(7_000.0), &d);
        s.set_slot_job(0, JobOrUnset::Job(Job::WHM), &d);
        assert_eq!(tl(&s).roster[0].mind, Some(7_100.0));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(false));
        s.set_slot_mind(0, Some(7_000.0), &d);
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &d);
        assert_eq!(
            (tl(&s).roster[0].mind, tl(&s).roster[0].mind_manual),
            (None, None)
        );
        s.set_slot_job(0, JobOrUnset::Unset, &d);
        assert_eq!(
            (tl(&s).roster[0].mind, tl(&s).roster[0].mind_manual),
            (None, None)
        );
    }

    #[test]
    fn applying_the_defaults_reseeds_default_derived_minds_only() {
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WHM), &defaults());
        s.set_slot_job(1, JobOrUnset::Job(Job::SCH), &defaults());
        s.set_slot_job(2, JobOrUnset::Job(Job::WAR), &defaults());
        s.set_slot_mind(1, Some(6_000.0), &defaults());
        let d = mind_defaults(&[(Job::WHM, 7_100.0), (Job::SCH, 7_100.0)]);
        s.apply_job_defaults_to_roster(&d);
        let roster = &tl(&s).roster;
        assert_eq!(roster[0].mind, Some(7_100.0));
        assert_eq!(
            (roster[1].mind, roster[1].mind_manual),
            (Some(6_000.0), Some(true))
        );
        assert_eq!(roster[2].mind, None);
    }

    #[test]
    fn applying_the_defaults_seeds_a_legacy_healer_with_no_mind_and_keeps_a_typed_legacy_one() {
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WHM), &defaults());
        s.set_slot_job(1, JobOrUnset::Job(Job::SCH), &defaults());
        let mut legacy = tl(&s).clone();
        legacy.roster[0].mind = None;
        legacy.roster[0].mind_manual = None;
        legacy.roster[1].mind = Some(6_000.0);
        legacy.roster[1].mind_manual = None;
        s.load_timeline(legacy);
        s.apply_job_defaults_to_roster(&mind_defaults(&[(Job::WHM, 7_100.0), (Job::SCH, 7_100.0)]));
        let roster = &tl(&s).roster;
        assert_eq!(
            (roster[0].mind, roster[0].mind_manual),
            (Some(7_100.0), Some(false))
        );
        assert_eq!(roster[1].mind, Some(6_000.0));
    }

    #[test]
    fn mind_and_hp_manual_flags_are_independent() {
        let mut s = fresh_timeline_for_job(Job::WHM);
        s.set_slot_hp(0, Some(120_000.0), &defaults());
        s.apply_job_defaults_to_roster(&mind_defaults(&[(Job::WHM, 7_100.0)]));
        assert_eq!(tl(&s).roster[0].hp, Some(120_000.0), "typed HP stays");
        assert_eq!(
            tl(&s).roster[0].mind,
            Some(7_100.0),
            "default-derived Mind updates"
        );
        s.set_slot_mind(0, Some(6_500.0), &defaults());
        s.set_slot_hp(0, None, &defaults());
        s.apply_job_defaults_to_roster(&mind_defaults(&[(Job::WHM, 7_300.0)]));
        assert_eq!(tl(&s).roster[0].mind, Some(6_500.0), "typed Mind stays");
    }

    #[test]
    fn set_slot_mind_is_undoable() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let mut history = History::new();
        history.sync(s.timeline());
        s.set_slot_mind(0, Some(7_000.0), &defaults());
        history.sync(s.timeline());
        assert_eq!(tl(&s).roster[0].mind, Some(7_000.0));
        history.undo(&mut s);
        assert_eq!(tl(&s).roster[0].mind, Some(MIND_DEFAULT));
        assert_eq!(tl(&s).roster[0].mind_manual, Some(false));
        history.redo(&mut s);
        assert_eq!(tl(&s).roster[0].mind, Some(7_000.0));
    }

    #[test]
    fn a_patch_leaves_the_fields_it_does_not_name_alone() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        seed(&mut s, |doc| {
            doc.mitigation_instances[0].end_after_seconds = Some(3.0);
        });
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                effect_time: Some(12.0),
                ..Default::default()
            },
        );
        assert_eq!(mits_of_type(&s, RAMPART)[0].end_after_seconds, Some(3.0));
    }
}

// The per-instance overrides: set, clear, clamp against the instance's type and
// undo. Library-dependent cases use real entries; rules that need a type the
// library does not have yet run `normalise_overrides` on synthetic ones.
mod instance_overrides {
    use super::*;
    use crate::domain::evaluate_timeline::evaluate_timeline;
    use crate::domain::test_support::lookup_in;
    use crate::domain::types::{
        AmountRule, Barrier, BarrierStatus, CritRule, ResourceDef, SpreadsPool, WindowExtension,
    };

    const SACRED_SOIL: &str = "sch.sacred_soil"; // party, 15 s
    const PASSAGE_OF_ARMS: &str = "pld.passage_of_arms"; // held
    const DEPLOYMENT_TACTICS: &str = "sch.deployment_tactics"; // zero length

    fn set_end(s: &mut TimelineStore, id: &str, end: Option<f64>) {
        s.update_mitigation_instance(
            id,
            MitInstancePatch {
                end_after_seconds: Some(end),
                ..Default::default()
            },
        );
    }

    fn end_of(s: &TimelineStore, id: &str) -> Option<f64> {
        tl(s)
            .mitigation_instances
            .iter()
            .find(|m| m.id == id)
            .and_then(|m| m.end_after_seconds)
    }

    fn set_slots(s: &mut TimelineStore, id: &str, slots: Option<Vec<String>>) {
        s.update_mitigation_instance(
            id,
            MitInstancePatch {
                only_slot_ids: Some(slots),
                ..Default::default()
            },
        );
    }

    fn set_slot_idxs(s: &mut TimelineStore, id: &str, idxs: &[usize]) {
        let ids = slot_ids(s, idxs);
        set_slots(s, id, Some(ids));
    }

    fn slots_of(s: &TimelineStore, id: &str) -> Option<Vec<String>> {
        tl(s)
            .mitigation_instances
            .iter()
            .find(|m| m.id == id)
            .and_then(|m| m.only_slot_ids.clone())
    }

    fn slot_ids(s: &TimelineStore, idxs: &[usize]) -> Vec<String> {
        idxs.iter().map(|&i| roster_slot_id(s, i)).collect()
    }

    fn all_fields() -> OverrideScope {
        OverrideScope {
            end_after: true,
            only_slots: true,
            crit: true,
            amount: true,
        }
    }

    #[test]
    fn an_early_end_is_stored_and_cleared() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        set_end(&mut s, &id, Some(6.0));
        assert_eq!(end_of(&s, &id), Some(6.0));
        set_end(&mut s, &id, Some(19.5));
        assert_eq!(end_of(&s, &id), Some(19.5));
        set_end(&mut s, &id, None);
        assert_eq!(end_of(&s, &id), None);
    }

    #[test]
    fn an_early_end_that_reaches_the_natural_end_or_is_not_positive_clears_the_field() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0); // 20 s
        for bad in [
            20.0,
            20.5,
            0.0,
            -3.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            set_end(&mut s, &id, Some(6.0));
            set_end(&mut s, &id, Some(bad));
            assert_eq!(end_of(&s, &id), None, "{bad}");
        }
    }

    #[test]
    fn a_held_ability_and_a_zero_length_entry_take_no_early_end() {
        let mut s = fresh_timeline_for_job(Job::PLD);
        let s0 = roster_slot_id(&s, 0);
        let held = add_mit(&mut s, PASSAGE_OF_ARMS, &s0, 10.0);
        set_end(&mut s, &held, Some(2.0));
        assert_eq!(end_of(&s, &held), None);

        let mut s = fresh_timeline_for_job(Job::SCH);
        let s0 = roster_slot_id(&s, 0);
        let utility = add_mit(&mut s, DEPLOYMENT_TACTICS, &s0, 10.0);
        set_end(&mut s, &utility, Some(2.0));
        assert_eq!(end_of(&s, &utility), None);
    }

    #[test]
    fn an_early_end_is_judged_against_the_extended_window_without_the_instances_own_cut() {
        let window = MitigationType {
            id: "synth.window".into(),
            job: Job::DRK,
            duration_seconds: 10.0,
            extended_by: Some(WindowExtension {
                triggers: vec!["synth.trigger".into()],
                seconds: 20.0,
                name: "Extended".into(),
            }),
            ..MitigationType::base()
        };
        let trigger = MitigationType {
            id: "synth.trigger".into(),
            job: Job::DRK,
            duration_seconds: 1.0,
            ..MitigationType::base()
        };
        let types = [window, trigger];
        let lookup = lookup_in!(&types);
        let mut s = fresh_timeline();
        let slot = roster_slot_id(&s, 0);
        let inst = |id: &str, type_id: &str, t: f64| MitigationInstance {
            id: id.into(),
            type_id: type_id.into(),
            player_slot_id: slot.clone(),
            effect_time: t,
            ..Default::default()
        };
        let mut doc = tl(&s).clone();
        doc.mitigation_instances = vec![inst("w", "synth.window", 0.0)];
        // Without the trigger the window is 10 s: 15 is past it.
        doc.mitigation_instances[0].end_after_seconds = Some(15.0);
        normalise_overrides(&mut doc, "w", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].end_after_seconds, None);
        // The trigger at 5 moves the end to 25: 15 is inside.
        doc.mitigation_instances
            .push(inst("t", "synth.trigger", 5.0));
        doc.mitigation_instances[0].end_after_seconds = Some(15.0);
        normalise_overrides(&mut doc, "w", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].end_after_seconds, Some(15.0));
        assert_eq!(
            {
                doc.mitigation_instances[0].end_after_seconds = Some(25.0);
                normalise_overrides(&mut doc, "w", all_fields(), &lookup);
                doc.mitigation_instances[0].end_after_seconds
            },
            None,
            "the extended end itself is not an early end"
        );
        // An early end at 4 closes the window before the trigger, so the trigger
        // does not extend it; replacing 4 by 15 is judged without the old cut.
        doc.mitigation_instances[0].end_after_seconds = Some(4.0);
        normalise_overrides(&mut doc, "w", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].end_after_seconds, Some(4.0));
        doc.mitigation_instances[0].end_after_seconds = Some(15.0);
        normalise_overrides(&mut doc, "w", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].end_after_seconds, Some(15.0));
        s.load_timeline(doc);
    }

    #[test]
    fn a_later_follow_up_does_not_shorten_the_range_of_the_early_end() {
        // The follow-up at 8 ends the window at 8, but an early end of 9 is
        // still a legal value for the instance (it applies if the follow-up goes).
        let parent = MitigationType {
            id: "synth.parent".into(),
            job: Job::DRK,
            duration_seconds: 15.0,
            ..MitigationType::base()
        };
        let follow_up = MitigationType {
            id: "synth.follow_up".into(),
            job: Job::DRK,
            duration_seconds: 1.0,
            gated_by: Some("synth.parent".into()),
            ends_parent: true,
            ..MitigationType::base()
        };
        let types = [parent, follow_up];
        let lookup = lookup_in!(&types);
        let s = fresh_timeline();
        let slot = roster_slot_id(&s, 0);
        let mut doc = tl(&s).clone();
        doc.mitigation_instances = vec![
            MitigationInstance {
                id: "p".into(),
                type_id: "synth.parent".into(),
                player_slot_id: slot.clone(),
                effect_time: 0.0,
                end_after_seconds: Some(9.0),
                ..Default::default()
            },
            MitigationInstance {
                id: "f".into(),
                type_id: "synth.follow_up".into(),
                player_slot_id: slot,
                effect_time: 8.0,
                parent_instance_id: Some("p".into()),
                ..Default::default()
            },
        ];
        normalise_overrides(&mut doc, "p", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].end_after_seconds, Some(9.0));
    }

    #[test]
    fn moving_an_instance_keeps_its_early_end_relative() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        set_end(&mut s, &id, Some(6.0));
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                effect_time: Some(30.0),
                ..Default::default()
            },
        );
        assert_eq!(end_of(&s, &id), Some(6.0));
        assert_eq!(mits_of_type(&s, RAMPART)[0].effect_time, 30.0);
    }

    #[test]
    fn an_early_end_before_a_child_keeps_the_child_in_place_and_the_engine_blocks_it() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let s0 = roster_slot_id(&s, 0);
        let parent = add_mit(&mut s, "ast.neutral_sect", &s0, 0.0);
        let sun_sign_before = mits_of_type(&s, "ast.sun_sign");
        assert_eq!(sun_sign_before.len(), 1);
        assert_eq!(sun_sign_before[0].effect_time, 2.0);
        let child_id = sun_sign_before[0].id.clone();

        set_end(&mut s, &parent, Some(1.0));

        let sun_sign_after = mits_of_type(&s, "ast.sun_sign");
        assert_eq!(sun_sign_after.len(), 1, "the child is not deleted");
        assert_eq!(sun_sign_after[0].id, child_id);
        assert_eq!(sun_sign_after[0].effect_time, 2.0, "and not moved");
        fn no_gauges(_: Job) -> &'static [ResourceDef] {
            &[]
        }
        let evaluation = evaluate_timeline(tl(&s), &|id| get_mit_by_id(id), &no_gauges);
        assert!(evaluation.blocked_ids.contains(&child_id));
        assert!(!evaluation.blocked_ids.contains(&parent));
    }

    #[test]
    fn an_early_end_edit_is_one_undo_step() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        let mut history = History::new();
        history.sync(s.timeline());
        set_end(&mut s, &id, Some(6.0));
        history.sync(s.timeline());
        assert_eq!(end_of(&s, &id), Some(6.0));
        history.undo(&mut s);
        assert_eq!(end_of(&s, &id), None);
        history.redo(&mut s);
        assert_eq!(end_of(&s, &id), Some(6.0));
    }

    #[test]
    fn a_slot_limit_is_stored_without_repeats_and_unknown_ids() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, SACRED_SOIL, &s0, 10.0);
        let mut want = slot_ids(&s, &[3, 1]);
        set_slots(&mut s, &id, Some(want.clone()));
        assert_eq!(slots_of(&s, &id), Some(want.clone()), "order is kept");
        let mut messy = want.clone();
        messy.push(want[0].clone());
        messy.push("not-a-slot".into());
        set_slots(&mut s, &id, Some(messy));
        assert_eq!(slots_of(&s, &id), Some(want.clone()));
        want.truncate(1);
        set_slots(&mut s, &id, Some(want.clone()));
        assert_eq!(slots_of(&s, &id), Some(want));
        set_slots(&mut s, &id, None);
        assert_eq!(slots_of(&s, &id), None);
    }

    #[test]
    fn a_slot_limit_that_limits_nothing_clears_the_field() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, SACRED_SOIL, &s0, 10.0);
        set_slot_idxs(&mut s, &id, &[0, 1]);
        let everyone = slot_ids(&s, &[0, 1, 2, 3, 4, 5, 6, 7]);
        set_slots(&mut s, &id, Some(everyone));
        assert_eq!(slots_of(&s, &id), None, "all slots named");
        set_slot_idxs(&mut s, &id, &[2]);
        set_slots(&mut s, &id, Some(Vec::new()));
        assert_eq!(slots_of(&s, &id), None, "empty list");
        set_slot_idxs(&mut s, &id, &[2]);
        set_slots(&mut s, &id, Some(vec!["not-a-slot".into()]));
        assert_eq!(slots_of(&s, &id), None, "only unknown ids");
    }

    #[test]
    fn a_slot_limit_needs_a_type_that_reaches_every_slot() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let own = add_mit(&mut s, RAMPART, &s0, 10.0); // self
        let target = add_mit(&mut s, "drk.the_blackest_night", &s0, 40.0); // target or self
        for id in [&own, &target] {
            set_slot_idxs(&mut s, id, &[1, 2]);
            assert_eq!(slots_of(&s, id), None);
        }
    }

    #[test]
    fn a_type_that_spreads_a_pool_takes_a_slot_limit() {
        let spreader = MitigationType {
            id: "synth.spread".into(),
            duration_seconds: 5.0,
            affects: MitAffects::Target,
            spreads_pool: Some(SpreadsPool {
                status: BarrierStatus {
                    key: "synth.status".into(),
                    name: "Synth".into(),
                    priority: 1,
                    slot: None,
                    dominance: 0,
                },
            }),
            ..MitigationType::base()
        };
        let plain_target = MitigationType {
            id: "synth.plain".into(),
            duration_seconds: 5.0,
            affects: MitAffects::Target,
            ..MitigationType::base()
        };
        let types = [spreader, plain_target];
        let lookup = lookup_in!(&types);
        let s = fresh_timeline();
        let limit = Some(slot_ids(&s, &[1, 2]));
        let mut doc = tl(&s).clone();
        let slot = roster_slot_id(&s, 0);
        doc.mitigation_instances = ["synth.spread", "synth.plain"]
            .iter()
            .map(|t| MitigationInstance {
                id: (*t).into(),
                type_id: (*t).into(),
                player_slot_id: slot.clone(),
                only_slot_ids: limit.clone(),
                ..Default::default()
            })
            .collect();
        normalise_overrides(&mut doc, "synth.spread", all_fields(), &lookup);
        normalise_overrides(&mut doc, "synth.plain", all_fields(), &lookup);
        assert_eq!(doc.mitigation_instances[0].only_slot_ids, limit);
        assert_eq!(doc.mitigation_instances[1].only_slot_ids, None);
    }

    #[test]
    fn crit_and_amount_are_dropped_on_a_type_without_the_rule() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                crit: Some(true),
                amount: Some(Some(30)),
                ..Default::default()
            },
        );
        let m = &mits_of_type(&s, RAMPART)[0];
        assert!(!m.crit);
        assert_eq!(m.amount, None);
    }

    #[test]
    fn crit_needs_a_crit_rule_and_amount_is_clamped_to_its_rule() {
        let healer = MitigationType {
            id: "synth.heal".into(),
            duration_seconds: 30.0,
            barrier: Some(Barrier {
                crit: Some(CritRule::default()),
                ..Barrier::potency(540.0)
            }),
            amount: Some(AmountRule {
                step: 10,
                min: 10,
                max: 100,
                default: 10,
            }),
            ..MitigationType::base()
        };
        let types = [healer];
        let lookup = lookup_in!(&types);
        let s = fresh_timeline();
        let mut doc = tl(&s).clone();
        let slot = roster_slot_id(&s, 0);
        doc.mitigation_instances = vec![MitigationInstance {
            id: "h".into(),
            type_id: "synth.heal".into(),
            player_slot_id: slot,
            ..Default::default()
        }];
        for (given, want) in [
            (Some(25), Some(20)),
            (Some(5), Some(10)),
            (Some(0), Some(10)),
            (Some(500), Some(100)),
            (Some(100), Some(100)),
            (Some(30), Some(30)),
            (None, None),
        ] {
            doc.mitigation_instances[0].amount = given;
            doc.mitigation_instances[0].crit = true;
            normalise_overrides(&mut doc, "h", all_fields(), &lookup);
            assert_eq!(doc.mitigation_instances[0].amount, want, "{given:?}");
            assert!(doc.mitigation_instances[0].crit);
        }
    }

    #[test]
    fn clamp_amount_counts_steps_from_the_minimum() {
        let rule = AmountRule {
            step: 10,
            min: 5,
            max: 95,
            default: 5,
        };
        assert_eq!(clamp_amount(rule, 24), 15);
        assert_eq!(clamp_amount(rule, 25), 25);
        assert_eq!(clamp_amount(rule, 0), 5);
        assert_eq!(clamp_amount(rule, 1000), 95);
        // A rule that cannot hold a value still gives a number inside it.
        let broken = AmountRule {
            step: 0,
            min: 7,
            max: 3,
            default: 7,
        };
        assert_eq!(clamp_amount(broken, 5), 7);
    }

    #[test]
    fn changing_the_type_re_normalises_every_override() {
        let mut s = fresh_timeline_for_job(Job::SCH);
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, SACRED_SOIL, &s0, 10.0);
        set_slot_idxs(&mut s, &id, &[1, 2]);
        set_end(&mut s, &id, Some(12.0));
        // Expedient (party, 20 s): both overrides still apply.
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                type_id: Some("sch.expedient".into()),
                ..Default::default()
            },
        );
        assert_eq!(slots_of(&s, &id), Some(slot_ids(&s, &[1, 2])));
        assert_eq!(end_of(&s, &id), Some(12.0));
        // Rampart (self, 20 s): a self entry cannot be limited to slots, the 12 s
        // early end still fits.
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                type_id: Some(RAMPART.into()),
                ..Default::default()
            },
        );
        assert_eq!(slots_of(&s, &id), None);
        assert_eq!(end_of(&s, &id), Some(12.0));
        // The Blackest Night lasts 7 s: 12 s is past its end.
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                type_id: Some("drk.the_blackest_night".into()),
                ..Default::default()
            },
        );
        assert_eq!(end_of(&s, &id), None);
    }

    #[test]
    fn a_patch_that_does_not_name_an_override_leaves_it_untouched_even_if_it_no_longer_fits() {
        let mut s = fresh_timeline();
        let s0 = roster_slot_id(&s, 0);
        let id = add_mit(&mut s, RAMPART, &s0, 10.0);
        seed(&mut s, |doc| {
            doc.mitigation_instances[0].end_after_seconds = Some(500.0);
        });
        s.update_mitigation_instance(
            &id,
            MitInstancePatch {
                charge_row: Some(0),
                ..Default::default()
            },
        );
        assert_eq!(end_of(&s, &id), Some(500.0));
    }

    #[test]
    fn an_unknown_instance_is_still_a_stamped_no_op_for_the_overrides() {
        let mut s = fresh_timeline();
        let before = tl(&s).mitigation_instances.len();
        set_end(&mut s, "missing", Some(3.0));
        assert_eq!(tl(&s).mitigation_instances.len(), before);
    }
}

mod first_draw {
    use super::*;

    #[test]
    fn is_set_and_cleared_on_an_astrologian_slot() {
        let mut s = fresh_timeline_for_job(Job::AST);
        assert_eq!(tl(&s).roster[0].first_draw, None);
        s.set_slot_first_draw(0, Some(FirstDraw::Umbral));
        assert_eq!(tl(&s).roster[0].first_draw, Some(FirstDraw::Umbral));
        s.set_slot_first_draw(0, None);
        assert_eq!(tl(&s).roster[0].first_draw, None);
    }

    #[test]
    fn is_one_undo_step() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let mut history = History::new();
        history.sync(s.timeline());
        s.set_slot_first_draw(0, Some(FirstDraw::Umbral));
        history.sync(s.timeline());
        history.undo(&mut s);
        assert_eq!(tl(&s).roster[0].first_draw, None);
        history.redo(&mut s);
        assert_eq!(tl(&s).roster[0].first_draw, Some(FirstDraw::Umbral));
    }

    #[test]
    fn is_a_no_op_for_an_unchanged_value_another_job_and_a_missing_slot() {
        let mut s = fresh_timeline_for_job(Job::AST);
        let before = Arc::clone(s.timeline().expect("loaded"));
        s.set_slot_first_draw(0, None);
        assert!(
            Arc::ptr_eq(&before, s.timeline().expect("loaded")),
            "unchanged"
        );
        s.set_slot_first_draw(1, Some(FirstDraw::Umbral)); // slot 1 is not an AST
        s.set_slot_first_draw(8, Some(FirstDraw::Umbral));
        assert!(Arc::ptr_eq(&before, s.timeline().expect("loaded")));
        assert_eq!(tl(&s).roster[1].first_draw, None);
    }

    #[test]
    fn is_cleared_when_the_slot_changes_job() {
        let mut s = fresh_timeline_for_job(Job::AST);
        s.set_slot_first_draw(0, Some(FirstDraw::Umbral));
        // The same job again changes nothing.
        s.set_slot_job(0, JobOrUnset::Job(Job::AST), &defaults());
        assert_eq!(tl(&s).roster[0].first_draw, Some(FirstDraw::Umbral));
        s.set_slot_job(0, JobOrUnset::Job(Job::SGE), &defaults());
        assert_eq!(tl(&s).roster[0].first_draw, None);
        s.set_slot_job(0, JobOrUnset::Job(Job::AST), &defaults());
        assert_eq!(tl(&s).roster[0].first_draw, None, "does not come back");
    }

    #[test]
    fn is_cleared_when_the_job_is_unset() {
        let mut s = fresh_timeline_for_job(Job::AST);
        s.set_slot_first_draw(0, Some(FirstDraw::Umbral));
        s.set_slot_job(0, JobOrUnset::Unset, &defaults());
        assert_eq!(tl(&s).roster[0].first_draw, None);
    }
}

// Which children are created with a parent, and where.
mod child_spawn_rules {
    use super::*;

    fn parent_type(duration: f64) -> MitigationType {
        MitigationType {
            id: "synth.parent".into(),
            job: Job::SCH,
            cooldown_seconds: 120.0,
            duration_seconds: duration,
            ..MitigationType::base()
        }
    }

    fn child_type(id: &str) -> MitigationType {
        MitigationType {
            id: id.into(),
            name: id.into(),
            job: Job::SCH,
            cooldown_seconds: 1.0,
            duration_seconds: 5.0,
            affects: MitAffects::Party,
            gated_by: Some("synth.parent".into()),
            ..MitigationType::base()
        }
    }

    fn spawn(parent: &MitigationType, children: &[&MitigationType]) -> Vec<MitigationInstance> {
        let s = fresh_timeline_for_job(Job::SCH);
        let instance = MitigationInstance {
            id: "parent-1".into(),
            type_id: parent.id.clone(),
            player_slot_id: roster_slot_id(&s, 0),
            effect_time: 10.0,
            ..Default::default()
        };
        auto_spawn_children(&instance, parent, children.to_vec(), tl(&s))
    }

    fn times(spawned: &[MitigationInstance]) -> Vec<(String, f64)> {
        spawned
            .iter()
            .map(|m| (m.type_id.clone(), m.effect_time))
            .collect()
    }

    #[test]
    fn a_manual_child_is_not_created_with_its_parent() {
        let manual = MitigationType {
            manual_child: true,
            ..child_type("synth.manual")
        };
        let ordinary = child_type("synth.ordinary");
        let spawned = spawn(&parent_type(20.0), &[&manual, &ordinary]);
        assert_eq!(times(&spawned), vec![("synth.ordinary".to_string(), 12.0)]);
        assert!(spawn(&parent_type(20.0), &[&manual]).is_empty());
    }

    #[test]
    fn a_manual_child_does_not_count_towards_the_instance_cap() {
        let manual = MitigationType {
            manual_child: true,
            max_charges: 5,
            ..child_type("synth.manual")
        };
        assert!(!spawns_with_parent(&manual));
        assert!(spawns_with_parent(&child_type("synth.ordinary")));
        let targeted = MitigationType {
            affects: MitAffects::Target,
            ..child_type("synth.targeted")
        };
        assert!(!spawns_with_parent(&targeted));
    }

    #[test]
    fn a_child_with_a_default_offset_is_created_at_that_offset() {
        let finish = MitigationType {
            ends_parent: true,
            child_default_offset_seconds: Some(12.0),
            ..child_type("synth.finish")
        };
        let spawned = spawn(&parent_type(15.0), &[&finish]);
        assert_eq!(times(&spawned), vec![("synth.finish".to_string(), 22.0)]);
        assert_eq!(spawned[0].parent_instance_id.as_deref(), Some("parent-1"));
        assert_eq!(spawned[0].charge_row, Some(0.0));
    }

    #[test]
    fn a_follow_up_may_be_created_on_the_last_second_of_its_parents_window() {
        let finish = MitigationType {
            ends_parent: true,
            child_default_offset_seconds: Some(15.0),
            ..child_type("synth.finish")
        };
        let spawned = spawn(&parent_type(15.0), &[&finish]);
        assert_eq!(times(&spawned), vec![("synth.finish".to_string(), 25.0)]);
    }

    #[test]
    fn the_default_offset_replaces_the_two_second_rule_for_every_charge() {
        let child = MitigationType {
            max_charges: 2,
            child_default_offset_seconds: Some(6.0),
            ..child_type("synth.offset")
        };
        assert_eq!(child_spawn_positions(10.0, &child), vec![16.0, 18.0]);
        // Without an offset: the two-second rule.
        let plain = MitigationType {
            max_charges: 2,
            ..child_type("synth.plain")
        };
        assert_eq!(child_spawn_positions(10.0, &plain), vec![12.0, 14.0]);
        assert_eq!(
            child_spawn_positions(10.0, &plain),
            default_child_positions(10.0, 2)
        );
    }

    #[test]
    fn children_with_and_without_an_offset_do_not_share_a_second() {
        let offset = MitigationType {
            child_default_offset_seconds: Some(2.0),
            ..child_type("synth.offset")
        };
        let plain = child_type("synth.plain");
        let spawned = spawn(&parent_type(20.0), &[&offset, &plain]);
        assert_eq!(
            times(&spawned),
            vec![
                ("synth.offset".to_string(), 12.0),
                ("synth.plain".to_string(), 14.0)
            ]
        );
    }

    #[test]
    fn moving_the_parent_moves_a_spawned_follow_up_with_it() {
        let finish = MitigationType {
            ends_parent: true,
            child_default_offset_seconds: Some(12.0),
            ..child_type("synth.finish")
        };
        let mut s = fresh_timeline_for_job(Job::SCH);
        let slot = roster_slot_id(&s, 0);
        let parent = MitigationInstance {
            id: "p".into(),
            type_id: "sch.seraphism".into(),
            player_slot_id: slot.clone(),
            effect_time: 10.0,
            ..Default::default()
        };
        let children = auto_spawn_children(&parent, &parent_type(15.0), vec![&finish], tl(&s));
        seed(&mut s, |doc| {
            doc.mitigation_instances.push(parent.clone());
            doc.mitigation_instances.extend(children.clone());
        });
        s.update_mitigation_instance(
            "p",
            MitInstancePatch {
                effect_time: Some(40.0),
                ..Default::default()
            },
        );
        let moved = tl(&s)
            .mitigation_instances
            .iter()
            .find(|m| m.type_id == "synth.finish")
            .map(|m| m.effect_time);
        assert_eq!(moved, Some(52.0));
    }
}

// ─── Strength ────────────────────────────────────────────────────────────────

mod strength {
    use super::*;
    use crate::domain::barrier_size::{STRENGTH_MAX, STRENGTH_MIN};

    fn strength_defaults(pairs: &[(Job, f64)]) -> JobHpDefaults {
        let mut d = JobHpDefaults::new();
        d.strength = pairs.iter().copied().collect();
        d
    }

    fn strength_of(s: &TimelineStore, slot: usize) -> (Option<f64>, Option<bool>) {
        (
            tl(s).roster[slot].strength,
            tl(s).roster[slot].strength_manual,
        )
    }

    #[test]
    fn a_new_tank_slot_has_no_strength_without_a_job_default() {
        let s = fresh_timeline_for_job(Job::WAR);
        assert_eq!(strength_of(&s, 0), (None, None));
    }

    #[test]
    fn set_slot_strength_stores_a_clamped_whole_number_on_a_tank_slot() {
        let mut s = fresh_timeline_for_job(Job::WAR);
        s.set_slot_strength(0, Some(6_127.4), &defaults());
        assert_eq!(strength_of(&s, 0), (Some(6_127.0), Some(true)));
        s.set_slot_strength(0, Some(5.0), &defaults());
        assert_eq!(tl(&s).roster[0].strength, Some(STRENGTH_MIN));
        s.set_slot_strength(0, Some(1e9), &defaults());
        assert_eq!(tl(&s).roster[0].strength, Some(STRENGTH_MAX));
    }

    #[test]
    fn clearing_the_strength_goes_back_to_no_strength_without_a_default() {
        let mut s = fresh_timeline_for_job(Job::PLD);
        s.set_slot_strength(0, Some(6_127.0), &defaults());
        s.set_slot_strength(0, None, &defaults());
        assert_eq!(strength_of(&s, 0), (None, None));
        s.set_slot_strength(0, Some(6_127.0), &defaults());
        s.set_slot_strength(0, Some(f64::NAN), &defaults());
        assert_eq!(strength_of(&s, 0), (None, None));
    }

    #[test]
    fn clearing_the_strength_reverts_to_the_job_default_as_default_derived() {
        let d = strength_defaults(&[(Job::WAR, 6_000.0)]);
        let mut s = fresh_timeline_for_job(Job::WAR);
        s.set_slot_strength(0, Some(6_127.0), &d);
        s.set_slot_strength(0, None, &d);
        assert_eq!(strength_of(&s, 0), (Some(6_000.0), Some(false)));
    }

    #[test]
    fn set_slot_strength_ignores_non_tank_unset_and_out_of_range_slots() {
        let mut s = fresh_timeline_for_job(Job::WHM);
        let before = s.timeline().cloned().expect("timeline");
        s.set_slot_strength(0, Some(6_127.0), &defaults()); // healer
        s.set_slot_strength(1, Some(6_127.0), &defaults()); // unset
        s.set_slot_strength(8, Some(6_127.0), &defaults()); // out of range
        assert!(Arc::ptr_eq(&before, s.timeline().expect("timeline")));
        assert_eq!(strength_of(&s, 0), (None, None));
    }

    #[test]
    fn a_tank_slot_takes_the_job_default_strength_when_it_gets_its_job() {
        let d = strength_defaults(&[(Job::WAR, 6_000.0)]);
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &d);
        s.set_slot_job(1, JobOrUnset::Job(Job::PLD), &d);
        s.set_slot_job(2, JobOrUnset::Job(Job::WHM), &d);
        assert_eq!(strength_of(&s, 0), (Some(6_000.0), Some(false)));
        // Another tank without a configured default has none.
        assert_eq!(strength_of(&s, 1), (None, None));
        // A non-tank carries no Strength.
        assert_eq!(strength_of(&s, 2), (None, None));
    }

    #[test]
    fn set_slot_job_drops_a_typed_strength_and_reseeds_a_tank() {
        let d = strength_defaults(&[(Job::GNB, 6_100.0)]);
        let mut s = fresh_timeline_for_job(Job::WAR);
        s.set_slot_strength(0, Some(6_127.0), &d);
        s.set_slot_job(0, JobOrUnset::Job(Job::GNB), &d);
        assert_eq!(strength_of(&s, 0), (Some(6_100.0), Some(false)));
        s.set_slot_strength(0, Some(6_127.0), &d);
        s.set_slot_job(0, JobOrUnset::Job(Job::WHM), &d);
        assert_eq!(strength_of(&s, 0), (None, None));
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &defaults());
        s.set_slot_strength(0, Some(6_127.0), &defaults());
        s.set_slot_job(0, JobOrUnset::Unset, &d);
        assert_eq!(strength_of(&s, 0), (None, None));
    }

    #[test]
    fn a_job_default_then_a_typed_value_then_the_defaults_applied_again() {
        let d = strength_defaults(&[(Job::WAR, 6_000.0)]);
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &d);
        assert_eq!(strength_of(&s, 0), (Some(6_000.0), Some(false)));
        s.set_slot_strength(0, Some(6_127.0), &d);
        assert_eq!(strength_of(&s, 0), (Some(6_127.0), Some(true)));
        s.apply_job_defaults_to_roster(&strength_defaults(&[(Job::WAR, 6_500.0)]));
        assert_eq!(strength_of(&s, 0), (Some(6_127.0), Some(true)));
    }

    #[test]
    fn applying_the_defaults_reseeds_default_derived_strengths_only() {
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &defaults());
        s.set_slot_job(1, JobOrUnset::Job(Job::PLD), &defaults());
        s.set_slot_job(2, JobOrUnset::Job(Job::WHM), &defaults());
        s.set_slot_strength(1, Some(6_000.0), &defaults());
        let d = strength_defaults(&[(Job::WAR, 6_300.0), (Job::PLD, 6_300.0)]);
        s.apply_job_defaults_to_roster(&d);
        assert_eq!(strength_of(&s, 0), (Some(6_300.0), Some(false)));
        assert_eq!(strength_of(&s, 1), (Some(6_000.0), Some(true)));
        assert_eq!(strength_of(&s, 2), (None, None));
        // The default going away leaves a default-derived slot with none.
        s.apply_job_defaults_to_roster(&defaults());
        assert_eq!(strength_of(&s, 0), (None, None));
        assert_eq!(strength_of(&s, 1), (Some(6_000.0), Some(true)));
    }

    #[test]
    fn applying_the_defaults_keeps_a_typed_legacy_strength() {
        let mut s = TimelineStore::new();
        s.new_timeline("test");
        s.set_slot_job(0, JobOrUnset::Job(Job::WAR), &defaults());
        let mut legacy = tl(&s).clone();
        legacy.roster[0].strength = Some(6_127.0);
        legacy.roster[0].strength_manual = None;
        s.load_timeline(legacy);
        s.apply_job_defaults_to_roster(&strength_defaults(&[(Job::WAR, 6_000.0)]));
        assert_eq!(tl(&s).roster[0].strength, Some(6_127.0));
    }

    #[test]
    fn strength_and_hp_manual_flags_are_independent() {
        let mut s = fresh_timeline_for_job(Job::WAR);
        s.set_slot_hp(0, Some(120_000.0), &defaults());
        s.apply_job_defaults_to_roster(&strength_defaults(&[(Job::WAR, 6_000.0)]));
        assert_eq!(tl(&s).roster[0].hp, Some(120_000.0), "typed HP stays");
        assert_eq!(tl(&s).roster[0].strength, Some(6_000.0));
    }

    #[test]
    fn set_slot_strength_is_undoable() {
        let mut s = fresh_timeline_for_job(Job::WAR);
        let mut history = History::new();
        history.sync(s.timeline());
        s.set_slot_strength(0, Some(6_127.0), &defaults());
        history.sync(s.timeline());
        assert_eq!(tl(&s).roster[0].strength, Some(6_127.0));
        history.undo(&mut s);
        assert_eq!(strength_of(&s, 0), (None, None));
        history.redo(&mut s);
        assert_eq!(tl(&s).roster[0].strength, Some(6_127.0));
    }
}

mod tank_busters {
    use super::*;
    use crate::domain::types::TankBuster;

    fn buster_type(s: &mut TimelineStore, pattern: TargetPattern, tb: TankBuster) -> String {
        s.add_boss_ability_type(BossTypeInput {
            target_pattern: pattern,
            tank_buster: Some(tb),
            ..boss_type_input("Buster", 100_000.0)
        })
        .expect("type added")
    }

    fn times(s: &TimelineStore, type_id: &str) -> Vec<f64> {
        let mut t: Vec<f64> = flat_hits(&tl(s).boss_ability_instances)
            .iter()
            .filter(|i| i.type_id == type_id)
            .map(|i| i.effect_time)
            .collect();
        t.sort_by(f64::total_cmp);
        t
    }

    #[test]
    fn a_placement_of_a_multi_hit_buster_adds_one_placement_owning_every_hit() {
        let mut s = fresh_timeline();
        let id = buster_type(
            &mut s,
            TargetPattern::Targeted,
            TankBuster {
                all_tanks: false,
                hits: 3,
                hit_spacing_sec: 5.0,
            },
        );
        let first = s
            .add_boss_ability_instance(BossInstanceInput {
                target_slot_ids: vec!["s1".into()],
                ..boss_instance_input(&id, 20.0)
            })
            .expect("added");
        assert_eq!(times(&s, &id), [20.0, 25.0, 30.0]);
        assert_eq!(tl(&s).boss_ability_instances.len(), 1);
        let hits: Vec<_> = flat_hits(&tl(&s).boss_ability_instances)
            .iter()
            .filter(|i| i.type_id == id)
            .cloned()
            .collect();
        assert!(hits.iter().all(|i| i.target_slot_ids == ["s1"]));
        assert_eq!(hits[0].id, first);
    }

    #[test]
    fn hits_past_the_fights_end_are_left_out() {
        let mut s = fresh_timeline();
        let id = buster_type(
            &mut s,
            TargetPattern::Targeted,
            TankBuster {
                all_tanks: true,
                hits: 4,
                hit_spacing_sec: 10.0,
            },
        );
        let end = tl(&s).metadata.fight_duration_sec;
        add_instance(&mut s, &id, end - 15.0);
        assert_eq!(times(&s, &id), [end - 15.0, end - 5.0]);
    }

    #[test]
    fn a_plain_type_places_a_single_instance() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Cleave", 50_000.0);
        add_instance(&mut s, &id, 20.0);
        assert_eq!(times(&s, &id), [20.0]);
    }

    #[test]
    fn a_buster_never_keeps_the_raidwide_pattern() {
        let mut s = fresh_timeline();
        let id = buster_type(&mut s, TargetPattern::Raidwide, TankBuster::DEFAULT);
        let pattern = |s: &TimelineStore| {
            tl(s)
                .boss_ability_types
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.target_pattern)
        };
        assert_eq!(pattern(&s), Some(TargetPattern::Targeted));
        s.update_boss_ability_type(
            &id,
            BossTypePatch {
                target_pattern: Some(TargetPattern::Raidwide),
                ..Default::default()
            },
        )
        .expect("patched");
        assert_eq!(pattern(&s), Some(TargetPattern::Targeted));
    }

    #[test]
    fn the_patch_clamps_the_hits_and_ignores_a_type_that_is_no_buster() {
        let mut s = fresh_timeline();
        let id = buster_type(&mut s, TargetPattern::Stack, TankBuster::DEFAULT);
        let plain = add_type(&mut s, "Cleave", 1.0);
        let wide = TankBuster {
            all_tanks: false,
            hits: 50,
            hit_spacing_sec: 500.0,
        };
        for target in [&id, &plain] {
            s.update_boss_ability_type(
                target,
                BossTypePatch {
                    tank_buster: Some(wide),
                    ..Default::default()
                },
            )
            .expect("patched");
        }
        let find = |s: &TimelineStore, id: &str| {
            tl(s)
                .boss_ability_types
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.tank_buster)
        };
        let got = find(&s, &id).expect("still a buster");
        assert_eq!(
            (got.all_tanks, got.hits, got.hit_spacing_sec),
            (false, 8, 60.0)
        );
        assert_eq!(find(&s, &plain), None);
    }
}

mod schema_extensions {
    use super::*;
    use crate::domain::types::{effective_type, resolve_boss_ability, PhaseKind};

    fn buster_input(name: &str) -> BossTypeInput {
        BossTypeInput {
            target_pattern: TargetPattern::Targeted,
            tank_buster: Some(TankBuster::DEFAULT),
            ..boss_type_input(name, 100.0)
        }
    }

    /// Every hit of the type's placements, a multi-hit placement flattened.
    fn instances_of(s: &TimelineStore, type_id: &str) -> Vec<BossAbilityInstance> {
        flat_hits(&tl(s).boss_ability_instances)
            .iter()
            .filter(|i| i.type_id == type_id)
            .cloned()
            .collect()
    }

    fn type_of(s: &TimelineStore, id: &str) -> BossAbilityType {
        tl(s)
            .boss_ability_types
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .expect("type")
    }

    // ── Feature 1: names are unique per kind ──

    #[test]
    fn a_buster_and_a_regular_ability_may_share_a_name() {
        let mut s = fresh_timeline();
        add_type(&mut s, "Cleave", 1.0);
        let buster = s.add_boss_ability_type(buster_input(" cleave "));
        assert!(buster.is_ok());
        assert_eq!(
            s.add_boss_ability_type(buster_input("CLEAVE")),
            Err(StoreError::DuplicateName {
                name: "CLEAVE".to_string(),
                tank_buster: true
            })
        );
        assert_eq!(
            s.add_boss_ability_type(boss_type_input("Cleave", 2.0)),
            Err(StoreError::DuplicateName {
                name: "Cleave".to_string(),
                tank_buster: false
            })
        );
    }

    #[test]
    fn renaming_checks_only_the_types_of_the_same_kind() {
        let mut s = fresh_timeline();
        add_type(&mut s, "Cleave", 1.0);
        let buster = s.add_boss_ability_type(buster_input("Smash")).unwrap();
        let rename = |s: &mut TimelineStore, id: &str, name: &str| {
            s.update_boss_ability_type(
                id,
                BossTypePatch {
                    name: Some(name.to_string()),
                    ..Default::default()
                },
            )
        };
        assert_eq!(rename(&mut s, &buster, "cleave"), Ok(()));
        let other = s.add_boss_ability_type(buster_input("Other")).unwrap();
        assert!(matches!(
            rename(&mut s, &other, "Cleave"),
            Err(StoreError::DuplicateName {
                tank_buster: true,
                ..
            })
        ));
    }

    // ── Feature 6: alias ──

    #[test]
    fn alias_is_set_cleared_and_clipped() {
        let mut s = fresh_timeline();
        let id = s
            .add_boss_ability_type(BossTypeInput {
                alias: Some("  Short  ".to_string()),
                ..boss_type_input("Long Name", 1.0)
            })
            .unwrap();
        assert_eq!(type_of(&s, &id).alias.as_deref(), Some("Short"));
        let patch = |alias: &str| BossTypePatch {
            alias: Some(alias.to_string()),
            ..Default::default()
        };
        s.update_boss_ability_type(&id, patch("   ")).unwrap();
        assert_eq!(type_of(&s, &id).alias, None);
        s.update_boss_ability_type(&id, patch(&"x".repeat(MAX_NAME_LEN + 20)))
            .unwrap();
        assert_eq!(
            utf16_len(type_of(&s, &id).alias.as_deref().unwrap()),
            MAX_NAME_LEN
        );
        // Untouched by a patch that does not mention it.
        s.update_boss_ability_type(&id, BossTypePatch::default())
            .unwrap();
        assert!(type_of(&s, &id).alias.is_some());
    }

    #[test]
    fn aliases_need_not_be_unique() {
        let mut s = fresh_timeline();
        for name in ["A", "B"] {
            s.add_boss_ability_type(BossTypeInput {
                alias: Some("Same".to_string()),
                ..boss_type_input(name, 1.0)
            })
            .unwrap();
        }
        assert_eq!(tl(&s).boss_ability_types.len(), 2);
    }

    // ── Feature 8: multi-hit regular abilities ──

    fn multi_hit_type(s: &mut TimelineStore, hits: u8, spacing: f64) -> String {
        s.add_boss_ability_type(BossTypeInput {
            multi_hit: Some(MultiHit {
                hits,
                hit_spacing_sec: spacing,
            }),
            ..boss_type_input("Flurry", 100.0)
        })
        .unwrap()
    }

    #[test]
    fn a_multi_hit_ability_adds_spaced_follow_ups_with_the_same_targets() {
        let mut s = fresh_timeline();
        let id = multi_hit_type(&mut s, 3, 4.0);
        let first = s
            .add_boss_ability_instance(BossInstanceInput {
                type_id: id.clone(),
                effect_time: 10.0,
                target_slot_ids: vec!["x".to_string()],
                ..Default::default()
            })
            .unwrap();
        let got = instances_of(&s, &id);
        let times: Vec<f64> = got.iter().map(|i| i.effect_time).collect();
        assert_eq!(times, vec![10.0, 14.0, 18.0]);
        assert_eq!(got[0].id, first);
        assert!(got.iter().all(|i| i.target_slot_ids == ["x"]));
    }

    #[test]
    fn follow_up_hits_stop_at_the_fight_end() {
        let mut s = fresh_timeline();
        let id = multi_hit_type(&mut s, 5, 10.0);
        let end = tl(&s).metadata.fight_duration_sec;
        add_instance(&mut s, &id, end - 15.0);
        let times: Vec<f64> = instances_of(&s, &id)
            .iter()
            .map(|i| i.effect_time)
            .collect();
        assert_eq!(times, vec![end - 15.0, end - 5.0]);
    }

    #[test]
    fn the_add_time_series_overrides_the_types_and_is_clamped() {
        let mut s = fresh_timeline();
        let single = add_type(&mut s, "Single", 1.0);
        s.add_boss_ability_instance(BossInstanceInput {
            hits: Some(3),
            hit_spacing_sec: Some(5.0),
            ..boss_instance_input(&single, 20.0)
        })
        .unwrap();
        let times: Vec<f64> = instances_of(&s, &single)
            .iter()
            .map(|i| i.effect_time)
            .collect();
        assert_eq!(times, vec![20.0, 25.0, 30.0]);

        let multi = multi_hit_type(&mut s, 2, 3.0);
        s.add_boss_ability_instance(BossInstanceInput {
            hits: Some(1),
            ..boss_instance_input(&multi, 40.0)
        })
        .unwrap();
        assert_eq!(instances_of(&s, &multi).len(), 1);
        s.add_boss_ability_instance(BossInstanceInput {
            hits: Some(200),
            hit_spacing_sec: Some(0.0),
            ..boss_instance_input(&multi, 60.0)
        })
        .unwrap();
        // Clamped to 8 hits one second apart.
        assert_eq!(instances_of(&s, &multi).len(), 1 + 8);
    }

    #[test]
    fn multi_hit_is_dropped_for_one_hit_and_ignored_on_busters() {
        let mut s = fresh_timeline();
        let one = multi_hit_type(&mut s, 1, 3.0);
        assert_eq!(type_of(&s, &one).multi_hit, None);
        let buster = s
            .add_boss_ability_type(BossTypeInput {
                multi_hit: Some(MultiHit {
                    hits: 3,
                    hit_spacing_sec: 3.0,
                }),
                ..buster_input("Smash")
            })
            .unwrap();
        assert_eq!(type_of(&s, &buster).multi_hit, None);
        s.update_boss_ability_type(
            &buster,
            BossTypePatch {
                multi_hit: Some(MultiHit {
                    hits: 3,
                    hit_spacing_sec: 3.0,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(type_of(&s, &buster).multi_hit, None);

        let plain = add_type(&mut s, "Plain", 1.0);
        s.update_boss_ability_type(
            &plain,
            BossTypePatch {
                multi_hit: Some(MultiHit {
                    hits: 99,
                    hit_spacing_sec: 3.0,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(type_of(&s, &plain).multi_hit.map(|m| m.hits), Some(8));
        s.update_boss_ability_type(
            &plain,
            BossTypePatch {
                multi_hit: Some(MultiHit {
                    hits: 1,
                    hit_spacing_sec: 3.0,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(type_of(&s, &plain).multi_hit, None);
    }

    // ── Feature 2: instance overrides ──

    #[test]
    fn overrides_equal_to_the_type_are_stored_as_absent() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Blast", 1000.0);
        let inst = s
            .add_boss_ability_instance(BossInstanceInput {
                overrides: BossInstanceOverrides {
                    base_damage: Some(1000.0),
                    damage_type: Some(DamageType::Physical),
                    target_pattern: Some(TargetPattern::Raidwide),
                    boss_targetable: Some(true),
                    all_tanks: Some(false),
                },
                ..boss_instance_input(&id, 5.0)
            })
            .unwrap();
        let got = &instances_of(&s, &id)[0];
        assert_eq!(got.id, inst);
        // Only the physical damage type differs from the type; all_tanks is buster-only.
        assert_eq!(
            got.overrides,
            BossInstanceOverrides {
                damage_type: Some(DamageType::Physical),
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_raidwide_override_on_a_buster_is_dropped_and_damage_is_clamped() {
        let mut s = fresh_timeline();
        let id = s.add_boss_ability_type(buster_input("Smash")).unwrap();
        s.add_boss_ability_instance(BossInstanceInput {
            overrides: BossInstanceOverrides {
                base_damage: Some(-5.0),
                target_pattern: Some(TargetPattern::Raidwide),
                all_tanks: Some(false),
                ..Default::default()
            },
            ..boss_instance_input(&id, 5.0)
        })
        .unwrap();
        assert_eq!(
            instances_of(&s, &id)[0].overrides,
            BossInstanceOverrides {
                base_damage: Some(0.0),
                all_tanks: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn follow_up_hits_copy_the_overrides() {
        let mut s = fresh_timeline();
        let id = multi_hit_type(&mut s, 3, 2.0);
        s.add_boss_ability_instance(BossInstanceInput {
            overrides: BossInstanceOverrides {
                base_damage: Some(7.0),
                ..Default::default()
            },
            ..boss_instance_input(&id, 5.0)
        })
        .unwrap();
        let got = instances_of(&s, &id);
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|i| i.overrides.base_damage == Some(7.0)));
    }

    #[test]
    fn updating_overrides_replaces_and_normalises_them() {
        let mut s = fresh_timeline();
        let id = add_type(&mut s, "Blast", 1000.0);
        let inst = add_instance(&mut s, &id, 5.0);
        s.update_boss_ability_instance(
            &inst,
            BossInstancePatch {
                overrides: Some(BossInstanceOverrides {
                    base_damage: Some(250.4),
                    boss_targetable: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let got = &instances_of(&s, &id)[0];
        assert_eq!(got.overrides.base_damage, Some(250.0));
        assert_eq!(got.overrides.boss_targetable, Some(false));
        // Resolved values follow the overrides; the type is untouched.
        let ty = type_of(&s, &id);
        let r = resolve_boss_ability(got, &ty);
        assert_eq!((r.damage, r.boss_targetable), (250.0, false));
        assert_eq!(ty.base_damage, 1000.0);
        // An empty replacement clears them.
        s.update_boss_ability_instance(
            &inst,
            BossInstancePatch {
                overrides: Some(BossInstanceOverrides::default()),
                ..Default::default()
            },
        );
        assert!(instances_of(&s, &id)[0].overrides.is_empty());
        assert!(matches!(
            effective_type(&instances_of(&s, &id)[0], &ty),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    // ── Feature 5: custom order ──

    #[test]
    fn reordering_types_is_one_document_change_and_ignores_bad_indices() {
        let mut s = fresh_timeline();
        for n in ["A", "B", "C"] {
            add_type(&mut s, n, 1.0);
        }
        let names = |s: &TimelineStore| -> Vec<String> {
            tl(s)
                .boss_ability_types
                .iter()
                .map(|t| t.name.clone())
                .collect()
        };
        let original = s.timeline().cloned().unwrap();
        s.reorder_boss_ability_type(0, 2);
        assert_eq!(names(&s), ["B", "C", "A"]);
        assert!(!Arc::ptr_eq(&original, s.timeline().unwrap()));
        s.reorder_boss_ability_type(2, 0);
        assert_eq!(names(&s), ["A", "B", "C"]);
        let before = s.timeline().cloned().unwrap();
        s.reorder_boss_ability_type(1, 1);
        s.reorder_boss_ability_type(1, 9);
        s.reorder_boss_ability_type(9, 0);
        assert!(Arc::ptr_eq(&before, s.timeline().unwrap()));
    }

    // ── Feature 10: intermissions ──

    fn add_kind(s: &mut TimelineStore, start: f64, name: &str, kind: PhaseKind) {
        s.add_phase(PhaseInput {
            start_time: start,
            name: name.to_string(),
            kind,
        })
        .expect("phase added");
    }

    fn phase_names(s: &TimelineStore) -> Vec<String> {
        phases(s).iter().map(|p| p.name.clone()).collect()
    }

    #[test]
    fn an_intermission_on_an_empty_list_seeds_phase_1_first() {
        let mut s = fresh_timeline();
        add_kind(&mut s, 100.0, "", PhaseKind::Intermission);
        assert_eq!(phase_names(&s), ["Phase 1", "Intermission 1"]);
        assert_eq!(phases(&s)[0].kind, PhaseKind::Phase);
        assert_eq!(phases(&s)[1].kind, PhaseKind::Intermission);
    }

    #[test]
    fn default_names_count_each_kind_separately() {
        let mut s = fresh_timeline();
        add_kind(&mut s, 100.0, "", PhaseKind::Phase);
        add_kind(&mut s, 200.0, "", PhaseKind::Intermission);
        add_kind(&mut s, 300.0, "", PhaseKind::Phase);
        add_kind(&mut s, 400.0, "", PhaseKind::Intermission);
        assert_eq!(
            phase_names(&s),
            [
                "Phase 1",
                "Phase 2",
                "Intermission 1",
                "Phase 3",
                "Intermission 2"
            ]
        );
        let id = phases(&s)[3].id.clone();
        s.rename_phase(&id, "  ");
        assert_eq!(phase_names(&s)[3], "Phase 3");
    }

    #[test]
    fn set_phase_kind_renames_default_names_only_and_pins_the_first() {
        let mut s = fresh_timeline();
        add_kind(&mut s, 100.0, "", PhaseKind::Phase);
        add_kind(&mut s, 200.0, "Adds", PhaseKind::Phase);
        let [first, second, third] = [0, 1, 2].map(|i| phases(&s)[i].id.clone());
        assert!(is_phase_rejected(
            &s.set_phase_kind(&first, PhaseKind::Intermission)
        ));
        s.set_phase_kind(&second, PhaseKind::Intermission).unwrap();
        s.set_phase_kind(&third, PhaseKind::Intermission).unwrap();
        assert_eq!(phase_names(&s), ["Phase 1", "Intermission 1", "Adds"]);
        assert_eq!(phases(&s)[2].kind, PhaseKind::Intermission);
        s.set_phase_kind(&second, PhaseKind::Phase).unwrap();
        assert_eq!(phase_names(&s)[1], "Phase 2");
    }
}

// ─── Pasting a copied placement ──────────────────────────────────────────────

mod paste {
    use super::*;
    use crate::state::clipboard::{Clipboard, ClipboardItem};

    fn boss_item(s: &TimelineStore, id: &str) -> ClipboardItem {
        ClipboardItem::Boss(
            tl(s)
                .boss_ability_instances
                .iter()
                .find(|i| i.id == id)
                .cloned()
                .unwrap(),
        )
    }

    fn mit_item(s: &TimelineStore, id: &str) -> ClipboardItem {
        ClipboardItem::Mit(
            tl(s)
                .mitigation_instances
                .iter()
                .find(|m| m.id == id)
                .cloned()
                .unwrap(),
        )
    }

    #[test]
    fn a_boss_copy_keeps_overrides_and_targets_and_is_selected() {
        let mut s = fresh_timeline();
        let ty = add_type(&mut s, "Hit", 1000.0);
        let src = s
            .add_boss_ability_instance(BossInstanceInput {
                type_id: ty.clone(),
                effect_time: 20.0,
                target_slot_ids: vec![roster_slot_id(&s, 0)],
                overrides: BossInstanceOverrides {
                    base_damage: Some(5000.0),
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        let item = boss_item(&s, &src);
        let at = Clipboard::new(item.clone()).next_time;
        assert_eq!(at, 21.0);
        let pasted = s.paste_clipboard_item(&item, at).unwrap().unwrap();
        assert_eq!(pasted.effect_time, 21.0);
        let copy = tl(&s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == pasted.id)
            .unwrap();
        assert_ne!(copy.id, src);
        assert_eq!(copy.overrides.base_damage, Some(5000.0));
        assert_eq!(copy.target_slot_ids, vec![roster_slot_id(&s, 0)]);
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Boss, &pasted.id).as_ref()
        );
    }

    #[test]
    fn a_boss_paste_adds_no_follow_up_hits() {
        let mut s = fresh_timeline();
        let id = s
            .add_boss_ability_type(BossTypeInput {
                multi_hit: Some(MultiHit {
                    hits: 3,
                    hit_spacing_sec: 4.0,
                }),
                ..boss_type_input("Flurry", 100.0)
            })
            .unwrap();
        let src = add_instance(&mut s, &id, 10.0);
        let before = tl(&s).boss_ability_instances.len();
        let item = boss_item(&s, &src);
        s.paste_clipboard_item(&item, 11.0).unwrap().unwrap();
        assert_eq!(tl(&s).boss_ability_instances.len(), before + 1);
    }

    #[test]
    fn a_mitigation_copy_keeps_its_fields_on_the_same_slot() {
        let mut s = fresh_timeline();
        let slot = roster_slot_id(&s, 0);
        let src = add_mit(&mut s, RAMPART, &slot, 30.0);
        seed(&mut s, |d| {
            let m = d
                .mitigation_instances
                .iter_mut()
                .find(|m| m.id == src)
                .unwrap();
            m.end_after_seconds = Some(7.0);
            m.crit = true;
        });
        let item = mit_item(&s, &src);
        let pasted = s.paste_clipboard_item(&item, 31.0).unwrap().unwrap();
        let copy = tl(&s)
            .mitigation_instances
            .iter()
            .find(|m| m.id == pasted.id)
            .unwrap();
        assert_eq!(copy.player_slot_id, slot);
        assert_eq!(copy.effect_time, 31.0);
        assert_eq!(copy.end_after_seconds, Some(7.0));
        assert!(copy.crit);
        assert_eq!(
            s.selected_instance(),
            sel(SelectedKind::Mit, &pasted.id).as_ref()
        );
    }

    #[test]
    fn the_paste_time_is_clamped_to_the_legal_range() {
        let mut s = fresh_timeline();
        let end = tl(&s).metadata.fight_duration_sec;
        let slot = roster_slot_id(&s, 0);
        let ty = add_type(&mut s, "Hit", 1000.0);
        let boss = add_instance(&mut s, &ty, 5.0);
        let boss_item = boss_item(&s, &boss);
        let late = s
            .paste_clipboard_item(&boss_item, end + 50.0)
            .unwrap()
            .unwrap();
        assert_eq!(late.effect_time, end);
        let early = s.paste_clipboard_item(&boss_item, -3.0).unwrap().unwrap();
        assert_eq!(early.effect_time, 0.0);

        let mit = add_mit(&mut s, RAMPART, &slot, 5.0);
        let mit_item = mit_item(&s, &mit);
        let late = s
            .paste_clipboard_item(&mit_item, end + 50.0)
            .unwrap()
            .unwrap();
        assert_eq!(late.effect_time, end);
        // Without a pre-pull section a mitigation cannot go before the pull.
        let early = s.paste_clipboard_item(&mit_item, -3.0).unwrap().unwrap();
        assert_eq!(early.effect_time, 0.0);
    }

    #[test]
    fn a_paste_is_one_undo_step() {
        let mut s = fresh_timeline();
        let mut history = History::new();
        let ty = add_type(&mut s, "Hit", 1000.0);
        let src = add_instance(&mut s, &ty, 10.0);
        history.sync(s.timeline());
        let before = history.past().len();
        let item = boss_item(&s, &src);
        s.paste_clipboard_item(&item, 11.0).unwrap().unwrap();
        history.sync(s.timeline());
        assert_eq!(history.past().len(), before + 1);
        history.undo(&mut s);
        assert_eq!(tl(&s).boss_ability_instances.len(), 1);
    }

    #[test]
    fn an_item_of_a_missing_type_is_not_pasted() {
        let mut s = fresh_timeline();
        let ty = add_type(&mut s, "Hit", 1000.0);
        let src = add_instance(&mut s, &ty, 10.0);
        let item = boss_item(&s, &src);
        s.remove_boss_ability_instance(&src);
        s.remove_boss_ability_type(&ty);
        assert_eq!(s.paste_clipboard_item(&item, 11.0).unwrap(), None);
    }
}

mod hit_series_placements {
    use super::*;
    use crate::domain::hit_series::{hits_of, series_shape};
    use crate::state::clipboard::ClipboardItem;

    /// A raidwide type whose placements are `hits` hits `spacing` apart.
    fn series_type(s: &mut TimelineStore, hits: u8, spacing: f64) -> String {
        s.add_boss_ability_type(BossTypeInput {
            multi_hit: Some(MultiHit {
                hits,
                hit_spacing_sec: spacing,
            }),
            ..boss_type_input("Flurry", 1000.0)
        })
        .unwrap()
    }

    fn placement(s: &TimelineStore) -> &BossAbilityInstance {
        &tl(s).boss_ability_instances[0]
    }

    fn hit_times(s: &TimelineStore) -> Vec<f64> {
        hits_of(placement(s))
            .iter()
            .map(|h| h.effect_time)
            .collect()
    }

    fn hit_id(s: &TimelineStore, index: usize) -> String {
        placement(s).series.as_ref().unwrap().hits[index].id.clone()
    }

    #[test]
    fn a_multi_hit_placement_is_one_entry_owning_its_hits() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        let id = add_instance(&mut s, &ty, 10.0);
        assert_eq!(tl(&s).boss_ability_instances.len(), 1);
        let p = placement(&s);
        assert_eq!(p.id, id);
        let series = p.series.as_ref().unwrap();
        assert_eq!(series.hits.len(), 3);
        assert_eq!(series.hits[0].id, id);
        assert_ne!(series.hits[1].id, series.hits[2].id);
        assert_eq!(hit_times(&s), [10.0, 13.0, 16.0]);
        let shape = series_shape(p).unwrap();
        assert_eq!((shape.hits, shape.hit_spacing_sec), (3, 3.0));
    }

    #[test]
    fn resizing_grows_shrinks_and_collapses_the_series() {
        let mut s = fresh_timeline();
        let ty = add_type(&mut s, "Single", 1000.0);
        let id = add_instance(&mut s, &ty, 10.0);
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hits: Some(4),
                hit_spacing_sec: Some(5.0),
            },
        );
        assert_eq!(hit_times(&s), [10.0, 15.0, 20.0, 25.0]);
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hits: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [10.0, 15.0]);
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hit_spacing_sec: Some(8.0),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [10.0, 18.0]);
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hits: Some(1),
                ..Default::default()
            },
        );
        assert!(placement(&s).series.is_none());
        assert_eq!(placement(&s).id, id);
    }

    #[test]
    fn growing_stops_at_the_fight_end() {
        let mut s = fresh_timeline();
        let ty = add_type(&mut s, "Single", 1000.0);
        let end = tl(&s).metadata.fight_duration_sec;
        let id = add_instance(&mut s, &ty, end - 7.0);
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hits: Some(5),
                hit_spacing_sec: Some(3.0),
            },
        );
        assert_eq!(hit_times(&s), [end - 7.0, end - 4.0, end - 1.0]);
    }

    #[test]
    fn one_hit_takes_its_own_overrides_label_and_offset() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        add_instance(&mut s, &ty, 10.0);
        let second = hit_id(&s, 1);
        s.update_series_hit(
            &second,
            SeriesHitPatch {
                offset_sec: Some(Some(5.0)),
                label: Some("  Big one ".into()),
                overrides: Some(BossInstanceOverrides {
                    base_damage: Some(4000.0),
                    // Same as the type: dropped.
                    damage_type: Some(DamageType::Magical),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let hits = hits_of(placement(&s));
        assert_eq!(hits[1].effect_time, 15.0);
        assert_eq!(hits[1].label.as_deref(), Some("Big one"));
        assert_eq!(
            hits[1].overrides,
            BossInstanceOverrides {
                base_damage: Some(4000.0),
                ..Default::default()
            }
        );
        assert!(hits[0].overrides.is_empty() && hits[2].overrides.is_empty());
        // The first hit never moves on its own.
        let first = hit_id(&s, 0);
        s.update_series_hit(
            &first,
            SeriesHitPatch {
                offset_sec: Some(Some(4.0)),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [10.0, 15.0, 16.0]);
        // Back to the spacing.
        s.update_series_hit(
            &second,
            SeriesHitPatch {
                offset_sec: Some(None),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [10.0, 13.0, 16.0]);
    }

    #[test]
    fn a_hit_override_matching_the_placement_is_dropped() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 2, 3.0);
        let id = add_instance(&mut s, &ty, 10.0);
        s.update_boss_ability_instance(
            &id,
            BossInstancePatch {
                overrides: Some(BossInstanceOverrides {
                    base_damage: Some(2000.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let second = hit_id(&s, 1);
        s.update_series_hit(
            &second,
            SeriesHitPatch {
                overrides: Some(BossInstanceOverrides {
                    base_damage: Some(2000.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let series = placement(&s).series.as_ref().unwrap();
        assert!(series.hits[1].overrides.is_empty());
        assert!(hits_of(placement(&s))
            .iter()
            .all(|h| h.overrides.base_damage == Some(2000.0)));
    }

    #[test]
    fn moving_a_series_moves_every_hit_and_keeps_the_last_by_the_end() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        let id = add_instance(&mut s, &ty, 10.0);
        let second = hit_id(&s, 1);
        s.update_boss_ability_instance(
            &second,
            BossInstancePatch {
                effect_time: Some(30.0),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [30.0, 33.0, 36.0]);
        let end = tl(&s).metadata.fight_duration_sec;
        s.update_boss_ability_instance(
            &id,
            BossInstancePatch {
                effect_time: Some(end),
                ..Default::default()
            },
        );
        assert_eq!(hit_times(&s), [end - 6.0, end - 3.0, end]);
    }

    #[test]
    fn removing_by_any_hit_id_removes_the_whole_entry_and_its_selection() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        add_instance(&mut s, &ty, 10.0);
        let third = hit_id(&s, 2);
        s.select_boss_instance(&third);
        s.remove_boss_ability_instance(&third);
        assert!(tl(&s).boss_ability_instances.is_empty());
        assert_eq!(s.selected_instance(), None);
    }

    #[test]
    fn the_full_heal_flag_of_a_later_hit_is_kept_on_that_hit() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        add_instance(&mut s, &ty, 10.0);
        let slot = roster_slot_id(&s, 0);
        s.toggle_chip_no_full_heal(13.0, &slot);
        let series = placement(&s).series.as_ref().unwrap();
        assert!(series.hits[0].no_full_heal_slot_ids.is_empty());
        assert_eq!(
            series.hits[1].no_full_heal_slot_ids,
            std::slice::from_ref(&slot)
        );
        assert!(placement(&s).no_full_heal_slot_ids.is_empty());
        s.toggle_chip_no_full_heal(13.0, &slot);
        let series = placement(&s).series.as_ref().unwrap();
        assert!(series.hits[1].no_full_heal_slot_ids.is_empty());
    }

    #[test]
    fn pasting_a_series_copies_every_hit_under_fresh_ids() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        add_instance(&mut s, &ty, 10.0);
        let second = hit_id(&s, 1);
        s.update_series_hit(
            &second,
            SeriesHitPatch {
                label: Some("Two".into()),
                ..Default::default()
            },
        );
        let item = ClipboardItem::Boss(placement(&s).clone());
        let end = tl(&s).metadata.fight_duration_sec;
        let pasted = s.paste_clipboard_item(&item, end).unwrap().unwrap();
        assert_eq!(pasted.effect_time, end - 6.0);
        let copy = &tl(&s).boss_ability_instances[1];
        let hits = hits_of(copy);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].id, pasted.id);
        assert_eq!(hits[1].label.as_deref(), Some("Two"));
        let src_ids: HashSet<String> = hits_of(placement(&s)).into_iter().map(|h| h.id).collect();
        assert!(hits.iter().all(|h| !src_ids.contains(&h.id)));
    }

    #[test]
    fn shortening_the_fight_drops_the_hits_past_the_end() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 10.0);
        add_instance(&mut s, &ty, 100.0);
        s.set_fight_duration(115.0);
        assert_eq!(hit_times(&s), [100.0, 110.0]);
        s.set_fight_duration(105.0);
        assert!(placement(&s).series.is_none());
    }

    #[test]
    fn series_edits_are_undoable() {
        let mut s = fresh_timeline();
        let ty = series_type(&mut s, 3, 3.0);
        let id = add_instance(&mut s, &ty, 10.0);
        let mut history = History::new();
        history.sync(s.timeline());
        s.update_boss_series(
            &id,
            BossSeriesPatch {
                hits: Some(5),
                ..Default::default()
            },
        );
        history.sync(s.timeline());
        let third = hit_id(&s, 2);
        s.update_series_hit(
            &third,
            SeriesHitPatch {
                label: Some("Third".into()),
                ..Default::default()
            },
        );
        history.sync(s.timeline());
        history.undo(&mut s);
        assert_eq!(hits_of(placement(&s))[2].label, None);
        assert_eq!(hit_times(&s).len(), 5);
        history.undo(&mut s);
        assert_eq!(hit_times(&s), [10.0, 13.0, 16.0]);
        history.redo(&mut s);
        assert_eq!(hit_times(&s).len(), 5);
    }

    #[test]
    fn a_new_placement_takes_the_hits_and_spacing_asked_for() {
        let mut s = fresh_timeline();
        let ty = s
            .add_boss_ability_type(BossTypeInput {
                target_pattern: TargetPattern::Targeted,
                tank_buster: Some(TankBuster {
                    all_tanks: true,
                    hits: 3,
                    hit_spacing_sec: 3.0,
                }),
                ..boss_type_input("Buster", 1000.0)
            })
            .unwrap();
        s.add_boss_ability_instance(BossInstanceInput {
            hits: Some(2),
            hit_spacing_sec: Some(5.0),
            ..boss_instance_input(&ty, 10.0)
        })
        .unwrap();
        assert_eq!(hit_times(&s), [10.0, 15.0]);
    }

    #[test]
    fn a_hit_can_land_on_targets_of_its_own() {
        let mut s = fresh_timeline();
        let ty = s
            .add_boss_ability_type(BossTypeInput {
                target_pattern: TargetPattern::Targeted,
                multi_hit: Some(MultiHit {
                    hits: 3,
                    hit_spacing_sec: 3.0,
                }),
                ..boss_type_input("Flurry", 1000.0)
            })
            .unwrap();
        let (a, b) = (roster_slot_id(&s, 0), roster_slot_id(&s, 5));
        s.add_boss_ability_instance(BossInstanceInput {
            target_slot_ids: vec![a.clone()],
            ..boss_instance_input(&ty, 10.0)
        })
        .unwrap();
        let third = hit_id(&s, 2);
        let set = |s: &mut TimelineStore, targets: Option<Vec<String>>| {
            s.update_series_hit(
                &third,
                SeriesHitPatch {
                    target_slot_ids: Some(targets),
                    ..Default::default()
                },
            );
        };
        // The third hit hits someone else.
        set(&mut s, Some(vec![b.clone()]));
        let targets: Vec<Vec<String>> = hits_of(placement(&s))
            .into_iter()
            .map(|h| h.target_slot_ids)
            .collect();
        assert_eq!(targets, [vec![a.clone()], vec![a.clone()], vec![b.clone()]]);
        // Targets equal to the placement's are not kept as the hit's own.
        set(&mut s, Some(vec![a.clone()]));
        assert_eq!(
            placement(&s).series.as_ref().unwrap().hits[2].target_slot_ids,
            None
        );
        set(&mut s, Some(vec![b.clone()]));
        set(&mut s, None);
        assert_eq!(
            placement(&s).series.as_ref().unwrap().hits[2].target_slot_ids,
            None
        );
        // A copy keeps the hit's own targets.
        set(&mut s, Some(vec![b.clone()]));
        let item = ClipboardItem::Boss(placement(&s).clone());
        let pasted = s.paste_clipboard_item(&item, 40.0).unwrap().unwrap();
        let copy = tl(&s)
            .boss_ability_instances
            .iter()
            .find(|i| i.id == pasted.id)
            .unwrap();
        assert_eq!(hits_of(copy)[2].target_slot_ids, [b]);
    }
}
