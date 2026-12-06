//! Pure logic of the mit picker for a Simple Timeline View cell. Lists the
//! slot job's parent mits (children are never
//! offered directly) with per-row availability computed at the row's EXACT
//! effect_time (no snapping). Selecting an available entry adds the instance at that
//! time and selects it, so the Mit inspector takes over.
//!
//! A parent mit (one with gated children) is instead dropped back so its LAST
//! auto-spawned child lands on the clicked hit: 2s per SPAWNED charge (2s for a
//! single-charge child; 4s for SCH Consolation's two charges, but only 2s when a
//! single in-zone hit yields one charge). A child that names its own default offset
//! (Improvised Finish, 12s) is created that long after the parent, so the parent is
//! dropped back by that offset instead; a child the planner always adds by hand is
//! never created with the parent and never binds. The child carries the mitigation the
//! planner is placing the row for. [`parent_shift_seconds`] derives the shift (and
//! the spawn count); [`choose_parent_placement`] applies it, falling back to the
//! clicked time when the spot is out of bounds, on cooldown, or a boss hit sits
//! between the shifted spot and the clicked hit. The canvas placement path is
//! unaffected.
//!
//! Availability reuses the canvas's legality rules wholesale: the same Placement
//! module (`domain::placement`) the sub-lane renders from, so the grid and canvas can
//! never disagree about what is legal at a given second. This is seam code: it
//! resolves domain values before calling the module and turns the results into
//! reason strings.
//!
//! The popover shell (dismissal, layout, icons) and the store wiring of a pick
//! are view code: see [`plan_parent_pick`] for how the UI finishes the pick.

use std::collections::HashMap;

use super::mit_lane_order::non_gated_mits_for_job;
use super::timeline_constants::seconds_to_timecode;
use crate::data::mit_library::{get_gated_children_of, get_mit_by_id, get_shared_recast_partners};
use crate::domain::damage::MitInstanceState;
use crate::domain::placement::{
    blocked_until_sec, first_legal_row, is_placement_legal, resolve_sub_lane_placement,
    SubLanePlacementArgs, GATED_CHILD_MIN_GAP_SECONDS,
};
use crate::domain::types::{child_auto_spawns, JobOrUnset, MitigationInstance, MitigationType};

/// Header text of the popover: `format!("{PICKER_HEAD_PREFIX}{timecode}")`.
pub const PICKER_HEAD_PREFIX: &str = "Add mit · ";
/// Shown when [`picker_parents`] is empty.
pub const PICKER_EMPTY_TEXT: &str = "No mitigations for this slot.";

pub fn picker_head(effect_time: f64) -> String {
    format!("{PICKER_HEAD_PREFIX}{}", seconds_to_timecode(effect_time))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Availability {
    pub available: bool,
    /// First free charge-row the placement would land on (matches a canvas click).
    pub charge_row: usize,
    /// `None` when available; otherwise a disabled-reason string for the UI.
    pub reason: Option<String>,
}

/// The rows the picker lists: parents only (gated children are never offered
/// directly: they auto-spawn with the parent). Unset-job slots have no library,
/// hence no picker.
pub fn picker_parents(job: JobOrUnset) -> Vec<&'static MitigationType> {
    match job {
        JobOrUnset::Unset => Vec::new(),
        JobOrUnset::Job(j) => non_gated_mits_for_job(j),
    }
}

/// Thin adapter over the shared Placement module: resolve the sub-lane once, then
/// translate the legality queries into availability + a reason string. Reason
/// strings: `"shared recast with {name}"`, `"no charges"` (multi-charge, every
/// charge-row blocked), `"on cooldown until {m:ss}"` (single-charge).
pub fn compute_mit_availability(
    mit_type: &MitigationType,
    slot_id: &str,
    effect_time: f64,
    all_mits: &[MitigationInstance],
    mit_states: &HashMap<String, MitInstanceState>,
) -> Availability {
    let lane_instances: Vec<MitigationInstance> = all_mits
        .iter()
        .filter(|m| m.player_slot_id == slot_id && m.type_id == mit_type.id)
        .cloned()
        .collect();
    let partner_types = get_shared_recast_partners(mit_type);
    let placement = resolve_sub_lane_placement(&SubLanePlacementArgs {
        mit_type,
        slot_id,
        lane_instances: &lane_instances,
        partner_types: &partner_types,
        all_mits,
        lookup_mit_type: &|id| get_mit_by_id(id),
        mit_states,
    });

    // Shared-recast partners block every charge of this lane.
    for (w, p) in placement
        .partner_windows
        .iter()
        .zip(placement.partner_instances.iter())
    {
        if !is_placement_legal(effect_time, placement.footprint_at(effect_time), &[*w]) {
            let name = get_mit_by_id(&p.type_id).map_or(p.type_id.as_str(), |t| t.name.as_str());
            return Availability {
                available: false,
                charge_row: 0,
                reason: Some(format!("shared recast with {name}")),
            };
        }
    }

    if let Some(row) = first_legal_row(&placement, effect_time) {
        return Availability {
            available: true,
            charge_row: row,
            reason: None,
        };
    }

    // No free charge-row: report when the soonest charge frees up (single-charge)
    // or simply that all charges are spent (multi-charge).
    if placement.rows.len() > 1 {
        return Availability {
            available: false,
            charge_row: 0,
            reason: Some("no charges".to_string()),
        };
    }
    Availability {
        available: false,
        charge_row: 0,
        reason: Some(format!(
            "on cooldown until {}",
            seconds_to_timecode(blocked_until_sec(&placement, effect_time))
        )),
    }
}

/// The first time at or after `from`, in one-second steps up to `end`, where a cast
/// of `mit_type` on `slot_id` is legal, or `None` when the cooldown never frees up
/// before `end`. `from` itself is returned when it is already available.
pub fn earliest_available_time(
    mit_type: &MitigationType,
    slot_id: &str,
    from: f64,
    end: f64,
    all_mits: &[MitigationInstance],
    mit_states: &HashMap<String, MitInstanceState>,
) -> Option<f64> {
    let mut t = from;
    while t <= end {
        if compute_mit_availability(mit_type, slot_id, t, all_mits, mit_states).available {
            return Some(t);
        }
        t += 1.0;
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParentPlacement {
    pub effect_time: f64,
    pub charge_row: usize,
}

/// How far back to drop a parent (gated-children) mit added from a Simple-view cell
/// so its LAST auto-spawned child lands on the clicked hit: 2s per spawned charge.
/// The spawn count depends on where the parent ends up (the store spawns one charge
/// per boss hit in `[parent+2, parent+exec_zone]`, capped at `max_charges`), so this
/// walks candidate counts high->low and returns `2*n` for the first `n` that is
/// self-consistent: the store's zone-count at the resulting `T-2n` equals `n`, the
/// spot is in-bounds, and `[T-2n, clicked)` holds no boss hit (an intermediate hit
/// would pull the parent's Home onto a row the planner didn't click). Single-charge
/// children always spawn one, so `n=1` needs no count check. Returns 0 (no shift)
/// when nothing qualifies. Cooldown legality is checked separately.
/// For a child created later than 2s after its parent, see [`parent_shift_after`].
pub fn parent_shift_seconds(
    clicked_sec: f64,
    max_charges: u32,
    exec_zone_sec: f64,
    boss_hit_times: &[f64],
) -> f64 {
    parent_shift_after(
        clicked_sec,
        GATED_CHILD_MIN_GAP_SECONDS,
        max_charges,
        exec_zone_sec,
        boss_hit_times,
    )
}

/// [`parent_shift_seconds`] for a child whose first charge is created `first_offset_sec`
/// after the parent; each further charge follows 2s later.
pub fn parent_shift_after(
    clicked_sec: f64,
    first_offset_sec: f64,
    max_charges: u32,
    exec_zone_sec: f64,
    boss_hit_times: &[f64],
) -> f64 {
    for n in (1..=max_charges.max(1)).rev() {
        let shift = first_offset_sec + GATED_CHILD_MIN_GAP_SECONDS * f64::from(n - 1);
        let parent_sec = clicked_sec - shift;
        if parent_sec < 0.0 {
            continue;
        }
        if boss_hit_times
            .iter()
            .any(|&t| t >= parent_sec && t < clicked_sec)
        {
            continue;
        }
        if max_charges > 1 {
            let hits_in_zone = boss_hit_times
                .iter()
                .filter(|&&t| t >= parent_sec + 2.0 && t <= parent_sec + exec_zone_sec)
                .count();
            if max_charges.min(u32::try_from(hits_in_zone).unwrap_or(u32::MAX)) != n {
                continue;
            }
        }
        return shift;
    }
    0.0
}

/// Apply the shift (from [`parent_shift_seconds`]) when it's nonzero and the shifted
/// spot is a legal placement; otherwise place the parent at the clicked hit. The
/// geometry/spawn-count guards live in `parent_shift_seconds`: this only adds the
/// cooldown-legality gate and picks the resulting charge-row.
pub fn choose_parent_placement(
    clicked_sec: f64,
    clicked_charge_row: usize,
    shift_sec: f64,
    shifted_legal: Option<&Availability>,
) -> ParentPlacement {
    if shift_sec > 0.0 {
        if let Some(legal) = shifted_legal.filter(|a| a.available) {
            return ParentPlacement {
                effect_time: clicked_sec - shift_sec,
                charge_row: legal.charge_row,
            };
        }
    }
    ParentPlacement {
        effect_time: clicked_sec,
        charge_row: clicked_charge_row,
    }
}

/// The cast time for a Simple pick: `default_offset_sec` before the clicked hit, so
/// the effect is already up when the hit lands. The offset never exceeds the type's
/// `active_duration_sec` (an instant utility gets no lead). The clicked time is kept
/// when the earlier time lies before `timeline_start_sec`, when a boss hit falls in
/// `[earlier, clicked)`, or when `available` rejects the earlier time.
///
/// For a parent mit the lead is applied to the clicked time first; [`plan_parent_pick`]
/// then runs on the result as its clicked time.
pub fn apply_default_lead(
    clicked_sec: f64,
    default_offset_sec: f64,
    active_duration_sec: f64,
    timeline_start_sec: f64,
    boss_hit_times: &[f64],
    available: impl Fn(f64) -> bool,
) -> f64 {
    let offset = default_offset_sec.min(active_duration_sec);
    if offset <= 0.0 {
        return clicked_sec;
    }
    let candidate = clicked_sec - offset;
    let usable = candidate >= timeline_start_sec
        && !boss_hit_times
            .iter()
            .any(|&t| t >= candidate && t < clicked_sec)
        && available(candidate);
    if usable {
        candidate
    } else {
        clicked_sec
    }
}

/// The child that spawns latest: the auto-spawned one with the most charges (first
/// wins ties; a child with 0 charges never binds). Children that need a target and
/// children the planner always adds by hand are not auto-spawned, so they never bind.
fn binding_child(children: Vec<&MitigationType>) -> Option<&MitigationType> {
    children
        .into_iter()
        .filter(|c| child_auto_spawns(c) && !c.manual_child)
        .fold(None::<&MitigationType>, |best, c| {
            if c.max_charges > best.map_or(0, |b| b.max_charges) {
                Some(c)
            } else {
                best
            }
        })
}

/// Plan a parent pick. Shift the parent back so its last
/// auto-spawned child lands on the clicked hit, by 2s per spawned charge (so SCH
/// Consolation drops 4s for two charges but only 2s when a single hit in the zone
/// yields one). The binding child is the one that spawns latest (most charges;
/// first wins ties; a child with 0 charges never binds); current data is one child
/// type per parent. Then gate on cooldown legality at the shifted spot.
///
/// `boss_hit_times` = the `effect_time` of every boss ability instance
/// (any order). `clicked_charge_row` is the
/// `charge_row` of [`compute_mit_availability`] at the clicked time.
///
/// The UI then adds the instance (`TimelineStore::add_mitigation_instance` with
/// `MitInstanceInput { type_id: mt.id, player_slot_id: slot.id, effect_time:
/// placement.effect_time, target_slot_ids: vec![], charge_row:
/// Some(placement.charge_row as u32), parent_instance_id: None,
/// held_duration_seconds: None }`), selects the returned id and closes the popover.
pub fn plan_parent_pick(
    mt: &MitigationType,
    slot_id: &str,
    clicked_sec: f64,
    clicked_charge_row: usize,
    all_mits: &[MitigationInstance],
    mit_states: &HashMap<String, MitInstanceState>,
    boss_hit_times: &[f64],
) -> ParentPlacement {
    let binding = binding_child(get_gated_children_of(&mt.id));
    let shift_sec = binding.map_or(0.0, |b| {
        parent_shift_after(
            clicked_sec,
            b.child_default_offset_seconds
                .unwrap_or(GATED_CHILD_MIN_GAP_SECONDS),
            b.max_charges,
            b.execution_zone_seconds.unwrap_or(mt.duration_seconds),
            boss_hit_times,
        )
    });
    let shifted_legal = (shift_sec > 0.0).then(|| {
        compute_mit_availability(mt, slot_id, clicked_sec - shift_sec, all_mits, mit_states)
    });
    choose_parent_placement(
        clicked_sec,
        clicked_charge_row,
        shift_sec,
        shifted_legal.as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{Job, MitAffects};

    const SERAPH_ZONE: f64 = 22.0; // Summon Seraph active duration -> Consolation exec zone.

    // ─── apply_default_lead ─────────────────────────────────────────────────

    #[test]
    fn default_lead_places_the_cast_before_the_hit() {
        assert_eq!(
            apply_default_lead(30.0, 2.0, 20.0, -15.0, &[30.0], |_| true),
            28.0
        );
    }

    #[test]
    fn default_lead_is_capped_by_the_active_duration() {
        assert_eq!(
            apply_default_lead(30.0, 2.0, 1.0, -15.0, &[30.0], |_| true),
            29.0
        );
        assert_eq!(
            apply_default_lead(30.0, 2.0, 0.0, -15.0, &[30.0], |_| true),
            30.0
        );
    }

    #[test]
    fn default_lead_is_skipped_when_a_hit_lies_between() {
        assert_eq!(
            apply_default_lead(30.0, 2.0, 20.0, -15.0, &[29.0, 30.0], |_| true),
            30.0
        );
    }

    #[test]
    fn default_lead_stays_inside_the_timeline() {
        assert_eq!(
            apply_default_lead(-13.0, 2.0, 20.0, -15.0, &[-13.0], |_| true),
            -15.0
        );
        assert_eq!(
            apply_default_lead(-14.0, 2.0, 20.0, -15.0, &[-14.0], |_| true),
            -14.0
        );
    }

    #[test]
    fn default_lead_is_skipped_when_the_earlier_time_is_unavailable() {
        assert_eq!(
            apply_default_lead(30.0, 2.0, 20.0, -15.0, &[30.0], |t| t != 28.0),
            30.0
        );
    }

    // ─── parent_shift_seconds ───────────────────────────────────────────────

    #[test]
    fn single_charge_child_shifts_2s_when_the_clicked_hit_is_clear() {
        assert_eq!(parent_shift_seconds(100.0, 1, 30.0, &[100.0]), 2.0);
    }

    #[test]
    fn single_charge_child_no_shift_when_a_hit_sits_in_t_minus_2_t() {
        assert_eq!(parent_shift_seconds(100.0, 1, 30.0, &[99.0, 100.0]), 0.0);
    }

    #[test]
    fn single_charge_child_no_shift_when_t_minus_2_crosses_t_0() {
        assert_eq!(parent_shift_seconds(1.0, 1, 30.0, &[1.0]), 0.0);
    }

    #[test]
    fn two_charge_child_shifts_4s_when_two_hits_fall_in_the_zone() {
        // T=10, parent->6, zone [8,28] holds 10 and 15 -> 2 charges.
        assert_eq!(
            parent_shift_seconds(10.0, 2, SERAPH_ZONE, &[10.0, 15.0]),
            4.0
        );
    }

    #[test]
    fn two_charge_child_shifts_only_2s_when_a_single_hit_is_in_the_zone() {
        // n=2 (parent 6, zone [8,28]) sees just {10} -> 1 != 2; n=1 (parent 8, zone
        // [10,30]) sees {10} -> 1 == 1, so the lone Consolation lands on T.
        assert_eq!(parent_shift_seconds(10.0, 2, SERAPH_ZONE, &[10.0]), 2.0);
    }

    #[test]
    fn two_charge_child_no_shift_when_an_intermediate_hit_sits_before_the_click() {
        // A hit at 8 falls in both candidate guards ([6,10) and [8,10)).
        assert_eq!(
            parent_shift_seconds(10.0, 2, SERAPH_ZONE, &[8.0, 10.0]),
            0.0
        );
    }

    // ─── choose_parent_placement ────────────────────────────────────────────

    fn avail(available: bool, charge_row: usize) -> Availability {
        Availability {
            available,
            charge_row,
            reason: None,
        }
    }

    #[test]
    fn shifts_to_clicked_minus_shift_sec_with_the_shifted_charge_row_when_legal() {
        assert_eq!(
            choose_parent_placement(10.0, 0, 4.0, Some(&avail(true, 0))),
            ParentPlacement {
                effect_time: 6.0,
                charge_row: 0
            }
        );
    }

    #[test]
    fn uses_the_shifted_spots_charge_row() {
        assert_eq!(
            choose_parent_placement(50.0, 0, 2.0, Some(&avail(true, 1))),
            ParentPlacement {
                effect_time: 48.0,
                charge_row: 1
            }
        );
    }

    #[test]
    fn falls_back_to_the_clicked_time_when_the_shifted_spot_is_on_cooldown() {
        assert_eq!(
            choose_parent_placement(100.0, 0, 2.0, Some(&avail(false, 0))),
            ParentPlacement {
                effect_time: 100.0,
                charge_row: 0
            }
        );
    }

    #[test]
    fn no_shift_shift_sec_0_lands_at_the_clicked_time() {
        assert_eq!(
            choose_parent_placement(30.0, 2, 0.0, None),
            ParentPlacement {
                effect_time: 30.0,
                charge_row: 2
            }
        );
    }

    // ─── binding_child ──────────────────────────────────────────────────────

    fn child(id: &str, affects: MitAffects, max_charges: u32) -> MitigationType {
        MitigationType {
            id: id.to_string(),
            affects,
            max_charges,
            ..MitigationType::base()
        }
    }

    #[test]
    fn the_binding_child_is_the_auto_spawned_one_with_the_most_charges() {
        let party = child("c.party", MitAffects::Party, 1);
        let targeted = child("c.targeted", MitAffects::TargetOrSelf, 2);
        let bound = binding_child(vec![&party, &targeted]);
        assert_eq!(bound.map(|c| c.id.as_str()), Some("c.party"));
        let other = child("c.other", MitAffects::Self_, 2);
        let bound = binding_child(vec![&party, &targeted, &other]);
        assert_eq!(bound.map(|c| c.id.as_str()), Some("c.other"));
    }

    #[test]
    fn targeted_children_alone_leave_no_binding_child() {
        let single = child("c.single", MitAffects::Target, 1);
        let either = child("c.either", MitAffects::TargetOrSelf, 2);
        assert!(binding_child(vec![&single, &either]).is_none());
        assert!(binding_child(vec![]).is_none());
    }

    #[test]
    fn a_manual_child_never_binds() {
        let by_hand = MitigationType {
            manual_child: true,
            ..child("c.hand", MitAffects::Party, 1)
        };
        let party = child("c.party", MitAffects::Party, 1);
        assert!(binding_child(vec![&by_hand]).is_none());
        let bound = binding_child(vec![&by_hand, &party]);
        assert_eq!(bound.map(|c| c.id.as_str()), Some("c.party"));
    }

    #[test]
    fn a_child_with_its_own_offset_shifts_the_parent_by_that_offset() {
        // The first charge is created 12s after the parent: the parent drops 12s.
        assert_eq!(parent_shift_after(100.0, 12.0, 1, 15.0, &[100.0]), 12.0);
        // A boss hit inside [parent, clicked) would pull the parent's Home away.
        assert_eq!(
            parent_shift_after(100.0, 12.0, 1, 15.0, &[95.0, 100.0]),
            0.0
        );
        // Not enough room before the pull.
        assert_eq!(parent_shift_after(10.0, 12.0, 1, 15.0, &[10.0]), 0.0);
        // The 2s default is `parent_shift_seconds`.
        assert_eq!(parent_shift_after(100.0, 2.0, 1, 30.0, &[100.0]), 2.0);
    }

    #[test]
    fn dropping_an_improvisation_places_its_finish_on_the_clicked_hit() {
        let improvisation = lib("dnc.improvisation");
        let placed = plan_parent_pick(
            improvisation,
            "s0",
            100.0,
            0,
            &[],
            &HashMap::new(),
            &[100.0],
        );
        assert_eq!(placed.effect_time, 85.0);
    }

    #[test]
    fn a_manual_follow_up_does_not_shift_its_parent() {
        let macrocosmos = lib("ast.macrocosmos");
        let placed = plan_parent_pick(macrocosmos, "s0", 100.0, 0, &[], &HashMap::new(), &[100.0]);
        assert_eq!(placed.effect_time, 100.0);
    }

    #[test]
    fn a_zero_charge_child_never_binds() {
        let none = child("c.none", MitAffects::Party, 0);
        assert!(binding_child(vec![&none]).is_none());
    }

    // ─── seam code against the real library ─────────────────────────────────

    fn inst(id: &str, type_id: &str, slot: &str, t: f64, row: Option<u32>) -> MitigationInstance {
        MitigationInstance {
            id: id.to_string(),
            type_id: type_id.to_string(),
            player_slot_id: slot.to_string(),
            effect_time: t,
            target_slot_ids: vec![],
            charge_row: row.map(f64::from),
            coverage_overrides: vec![],
            parent_instance_id: None,
            held_duration_seconds: None,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        }
    }

    fn lib(id: &str) -> &'static MitigationType {
        get_mit_by_id(id).expect("library mit")
    }

    #[test]
    fn availability_is_free_on_an_empty_lane() {
        let a = compute_mit_availability(lib("war.rampart"), "s0", 30.0, &[], &HashMap::new());
        assert_eq!(a, avail(true, 0));
    }

    #[test]
    fn earliest_available_time_skips_past_the_cooldown() {
        let mits = [inst("i1", "war.rampart", "s0", 10.0, Some(0))];
        let ty = lib("war.rampart");
        let none = HashMap::new();
        assert_eq!(
            earliest_available_time(ty, "s0", 5.0, 600.0, &[], &none),
            Some(5.0)
        );
        assert_eq!(
            earliest_available_time(ty, "s0", 11.0, 600.0, &mits, &none),
            Some(100.0)
        );
        assert_eq!(
            earliest_available_time(ty, "s0", 11.0, 60.0, &mits, &none),
            None
        );
    }

    #[test]
    fn availability_reports_the_cooldown_end_for_a_single_charge_mit() {
        let mits = [inst("i1", "war.rampart", "s0", 10.0, Some(0))];
        let a = compute_mit_availability(lib("war.rampart"), "s0", 50.0, &mits, &HashMap::new());
        assert!(!a.available);
        // footprint = max(cooldown 90, duration 20): blocked until 10 + 90 = 1:40.
        assert_eq!(a.reason.as_deref(), Some("on cooldown until 1:40"));
        // Another slot is unaffected.
        let other =
            compute_mit_availability(lib("war.rampart"), "s1", 50.0, &mits, &HashMap::new());
        assert!(other.available);
    }

    #[test]
    fn availability_reports_no_charges_for_a_spent_multi_charge_mit() {
        let ty = lib("drk.oblation");
        assert!(ty.max_charges > 1);
        let mits: Vec<MitigationInstance> = (0..ty.max_charges)
            .map(|r| inst(&format!("i{r}"), &ty.id, "s0", 10.0 + f64::from(r), Some(r)))
            .collect();
        let a = compute_mit_availability(ty, "s0", 12.0, &mits, &HashMap::new());
        assert!(!a.available);
        assert_eq!(a.reason.as_deref(), Some("no charges"));
    }

    #[test]
    fn availability_names_the_shared_recast_partner() {
        let mits = [inst("i1", "war.bloodwhetting", "s0", 10.0, Some(0))];
        let a =
            compute_mit_availability(lib("war.nascent_flash"), "s0", 12.0, &mits, &HashMap::new());
        assert!(!a.available);
        assert_eq!(
            a.reason.as_deref(),
            Some("shared recast with Bloodwhetting")
        );
    }

    #[test]
    fn plan_parent_pick_drops_a_parent_so_its_last_child_lands_on_the_hit() {
        let ty = lib("sch.summon_seraph");
        // One boss hit at 10: Consolation (2 charges) spawns one => 2s shift.
        let p = plan_parent_pick(ty, "s2", 10.0, 0, &[], &HashMap::new(), &[10.0]);
        assert_eq!(
            p,
            ParentPlacement {
                effect_time: 8.0,
                charge_row: 0
            }
        );
        // Two hits in the zone => 4s shift.
        let p = plan_parent_pick(ty, "s2", 10.0, 0, &[], &HashMap::new(), &[10.0, 15.0]);
        assert_eq!(p.effect_time, 6.0);
        // A parent without gated children lands on the click.
        let p = plan_parent_pick(
            lib("war.rampart"),
            "s0",
            10.0,
            0,
            &[],
            &HashMap::new(),
            &[10.0],
        );
        assert_eq!(p.effect_time, 10.0);
    }

    #[test]
    fn plan_parent_pick_falls_back_when_the_shifted_spot_is_on_cooldown() {
        let ty = lib("sch.summon_seraph");
        let mits = [inst("i1", ty.id.as_str(), "s2", 0.0, Some(0))];
        // Clicking at 100 with a hit at 100: shifted spot 98 is inside the 120s cooldown.
        let p = plan_parent_pick(ty, "s2", 100.0, 0, &mits, &HashMap::new(), &[100.0]);
        assert_eq!(p.effect_time, 100.0);
    }

    #[test]
    fn picker_parents_excludes_gated_children_and_unset_slots() {
        assert!(picker_parents(JobOrUnset::Unset).is_empty());
        let sch = picker_parents(Job::SCH.into());
        assert!(sch.iter().any(|t| t.id == "sch.summon_seraph"));
        assert!(!sch.iter().any(|t| t.id == "sch.consolation"));
        assert_eq!(picker_head(90.0), "Add mit · 1:30");
    }
}
