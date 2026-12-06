//! Coverage logic: does a given mitigation reduce damage for a given player on a
//! given hit? Pure function.
//!
//! Three conditions must hold for coverage:
//!   1. The hit's effect_time falls within the mit's active window.
//!   2. The mit has a non-zero % for the hit's damage_type.
//!   3. The mit's `affects` reaches this player AND the hit's target_pattern
//!      actually lands on this player.

use super::tank_buster::hit_target_ids;
use super::types::{
    effective_type, instance_active_duration_seconds, instance_reaches, mit_percent_for,
    resolve_boss_ability, BossAbilityInstance, BossAbilityType, DamageType, MitAffects,
    MitigationInstance, MitigationType, PlayerSlot, Roster, TargetPattern,
};

/// A "resolved" hit folds the type defaults + any per-instance overrides into a
/// single object so coverage logic doesn't need both inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedHit {
    pub effect_time: f64,
    pub damage_type: DamageType,
    pub target_pattern: TargetPattern,
    pub target_slot_ids: Vec<String>,
}

/// `roster` decides who a tank buster that hits every tank reaches.
pub fn resolve_hit(
    instance: &BossAbilityInstance,
    ty: &BossAbilityType,
    roster: &[PlayerSlot],
) -> ResolvedHit {
    let r = resolve_boss_ability(instance, ty);
    ResolvedHit {
        effect_time: instance.effect_time,
        damage_type: r.damage_type,
        target_pattern: r.target_pattern,
        target_slot_ids: hit_target_ids(instance, &effective_type(instance, ty), roster),
    }
}

/// The damage each person takes before mitigation: a stack splits the ability's damage
/// evenly between the players in it (the same count the damage engine divides by),
/// anything else deals it in full to each target.
pub fn damage_per_person(
    instance: &BossAbilityInstance,
    ty: &BossAbilityType,
    roster: &[PlayerSlot],
) -> f64 {
    let hit = resolve_hit(instance, ty, roster);
    let damage = resolve_boss_ability(instance, ty).damage;
    per_person_share(&hit, damage)
}

/// [`damage_per_person`] for a hit and ability damage already resolved.
pub fn per_person_share(hit: &ResolvedHit, damage: f64) -> f64 {
    match hit.target_slot_ids.len() {
        0 => damage,
        n if hit.target_pattern == TargetPattern::Stack => damage / n as f64,
        _ => damage,
    }
}

/// Does the hit's target pattern actually land on this player?
pub fn hit_lands_on(hit: &ResolvedHit, player_slot_idx: usize, roster: &Roster) -> bool {
    match roster.get(player_slot_idx) {
        Some(player) => hit_lands_on_player(hit, player),
        None => false,
    }
}

fn hit_lands_on_player(hit: &ResolvedHit, player: &PlayerSlot) -> bool {
    match hit.target_pattern {
        TargetPattern::Raidwide => true,
        TargetPattern::Targeted | TargetPattern::Stack => hit.target_slot_ids.contains(&player.id),
    }
}

/// Does this mit reduce damage for this player? A boss debuff sits on the boss,
/// so it covers every slot.
fn mit_reaches_player(
    mit_type: &MitigationType,
    mit: &MitigationInstance,
    player: &PlayerSlot,
) -> bool {
    mit_type.affects == MitAffects::BossDebuff || instance_reaches(mit_type, mit, &player.id)
}

/// `truncated_end_exclusive` is the charged-mit overwrite: when a later
/// same-(type, recipient) instance starts during this one's natural window, the
/// engine treats this one as ending at the later's effect_time (exclusive).
/// Caller supplies it for the (mit, recipient) pair under consideration. When
/// `None`, the natural inclusive window applies -- the behavior for all
/// 1-charge mits.
///
/// Judges the instance by its natural window; a caller that holds the resolved
/// one uses [`mit_covers_until`].
pub fn mit_covers(
    mit: &MitigationInstance,
    mit_type: &MitigationType,
    hit: &ResolvedHit,
    for_player_slot_idx: usize,
    roster: &Roster,
    truncated_end_exclusive: Option<f64>,
) -> bool {
    mit_covers_until(
        mit,
        mit_type,
        hit,
        for_player_slot_idx,
        roster,
        mit.effect_time + instance_active_duration_seconds(mit_type, Some(mit)),
        truncated_end_exclusive,
    )
}

/// [`mit_covers`] with the last second of the instance's window
/// (`window_end_inclusive`) supplied by the caller.
pub fn mit_covers_until(
    mit: &MitigationInstance,
    mit_type: &MitigationType,
    hit: &ResolvedHit,
    for_player_slot_idx: usize,
    roster: &Roster,
    window_end_inclusive: f64,
    truncated_end_exclusive: Option<f64>,
) -> bool {
    let Some(player) = roster.get(for_player_slot_idx) else {
        return false;
    };

    // 1. Temporal window: [mit.effect_time, window_end_inclusive] by default;
    //    [mit.effect_time, truncated_end_exclusive) when overwritten.
    let mit_start = mit.effect_time;
    if hit.effect_time < mit_start {
        return false;
    }
    match truncated_end_exclusive {
        Some(end) => {
            if hit.effect_time >= end {
                return false;
            }
        }
        None => {
            if hit.effect_time > window_end_inclusive {
                return false;
            }
        }
    }

    // 2. Damage-type match (any non-zero % for this hit's damage type counts)
    if mit_percent_for(mit_type, hit.damage_type) <= 0.0 {
        return false;
    }

    // 3a. Hit must actually land on this player.
    if !hit_lands_on_player(hit, player) {
        return false;
    }

    // 3b. Mit must actually reach this player.
    mit_reaches_player(mit_type, mit, player)
}

/// Inspector-only "does this mit touch this hit?" -- temporal presence (raw
/// window) intersected with reach, with NO damage-type clause and the
/// untargetable-boss boss_debuff exclusion. Distinct from [`mit_covers`] (which
/// gates the damage walk and DOES require a damage-type match). The active
/// duration is resolved at the caller seam and passed in, so this module stays
/// library-free.
pub fn mit_interacts_with_hit(
    mit: &MitigationInstance,
    mit_type: &MitigationType,
    hit: &ResolvedHit,
    boss_targetable: bool,
    roster: &Roster,
    active_duration_sec: f64,
) -> bool {
    // 1. Temporal presence on the raw window [start, start + duration] (inclusive
    //    both ends, matching mit_covers -- no truncation).
    let mit_start = mit.effect_time;
    if hit.effect_time < mit_start {
        return false;
    }
    if hit.effect_time > mit_start + active_duration_sec {
        return false;
    }

    // An untargetable boss can't carry a debuff -- an affects:boss_debuff mit
    // reaches nobody on this hit, so it never interacts.
    if !boss_targetable && mit_type.affects == MitAffects::BossDebuff {
        return false;
    }

    // 2. Reach: the mit must touch at least one slot the hit actually lands on.
    //    affects:none reaches nobody (mit_reaches_player returns false), so
    //    utility anchors fall out here with no special-casing.
    roster
        .iter()
        .any(|player| hit_lands_on_player(hit, player) && mit_reaches_player(mit_type, mit, player))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::test_support::standard_roster;
    use crate::domain::types::{Job, MitPerType};

    // ─── Test fixtures ──────────────────────────────────────────────────────

    const SLOT_IDS: [&str; 8] = ["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7"];

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn mit(player_slot_id: &str) -> MitigationInstance {
        mit_at(player_slot_id, 100.0)
    }

    fn mit_at(player_slot_id: &str, effect_time: f64) -> MitigationInstance {
        MitigationInstance {
            id: "mit-1".into(),
            type_id: "drk.rampart".into(),
            player_slot_id: player_slot_id.into(),
            effect_time,
            ..Default::default()
        }
    }

    fn mit_targeting(player_slot_id: &str, targets: &[&str]) -> MitigationInstance {
        MitigationInstance {
            target_slot_ids: ids(targets),
            ..mit(player_slot_id)
        }
    }

    fn mit_type(affects: MitAffects) -> MitigationType {
        MitigationType {
            id: "drk.rampart".into(),
            name: "Rampart".into(),
            job: Job::DRK,
            cooldown_seconds: 90.0,
            duration_seconds: 20.0,
            mitigation_per_type: MitPerType::with_all(20.0),
            affects,
            wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Rampart".into(),
            ..MitigationType::base()
        }
    }

    fn hit() -> ResolvedHit {
        ResolvedHit {
            effect_time: 110.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            target_slot_ids: vec![],
        }
    }

    fn hit_with(pattern: TargetPattern, targets: &[&str]) -> ResolvedHit {
        ResolvedHit {
            target_pattern: pattern,
            target_slot_ids: ids(targets),
            ..hit()
        }
    }

    fn hit_at(effect_time: f64) -> ResolvedHit {
        ResolvedHit {
            effect_time,
            ..hit()
        }
    }

    // ─── Affects × target_pattern matrix ────────────────────────────────────

    #[test]
    fn raidwide_affects_party_covers_all_8_players() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = mit_type(MitAffects::Party);
        let h = hit_with(TargetPattern::Raidwide, &[]);

        for i in 0..8 {
            assert!(mit_covers(&m, &t, &h, i, &roster, None));
        }
    }

    #[test]
    fn raidwide_affects_self_covers_only_the_mit_s_owner() {
        let roster = standard_roster();
        let m = mit("s3");
        let t = mit_type(MitAffects::Self_);
        let h = hit_with(TargetPattern::Raidwide, &[]);

        assert!(mit_covers(&m, &t, &h, 3, &roster, None));
        assert!(!mit_covers(&m, &t, &h, 0, &roster, None));
        assert!(!mit_covers(&m, &t, &h, 7, &roster, None));
    }

    #[test]
    fn raidwide_affects_boss_debuff_covers_all_8_players() {
        let roster = standard_roster();
        let m = mit("s4");
        let t = mit_type(MitAffects::BossDebuff);
        let h = hit_with(TargetPattern::Raidwide, &[]);

        for i in 0..8 {
            assert!(mit_covers(&m, &t, &h, i, &roster, None));
        }
    }

    #[test]
    fn targeted_1_picked_affects_self_covers_only_when_owner_is_the_target() {
        let roster = standard_roster();
        let t = mit_type(MitAffects::Self_);
        let h = hit_with(TargetPattern::Targeted, &["s0"]);

        let owned_by_target = mit("s0");
        let owned_by_other = mit("s1");

        assert!(mit_covers(&owned_by_target, &t, &h, 0, &roster, None));
        // Non-target players don't take the hit at all -> no coverage to compute.
        assert!(!mit_covers(&owned_by_target, &t, &h, 1, &roster, None));
        // Owner is s1 but s1 isn't the target -> mit only protects s1, but s1
        // doesn't take the hit, so no coverage applies anywhere.
        assert!(!mit_covers(&owned_by_other, &t, &h, 0, &roster, None));
        assert!(!mit_covers(&owned_by_other, &t, &h, 1, &roster, None));
    }

    #[test]
    fn targeted_1_picked_affects_party_covers_only_the_targeted_player() {
        let roster = standard_roster();
        let m = mit("s2");
        let t = mit_type(MitAffects::Party);
        let h = hit_with(TargetPattern::Targeted, &["s0"]);

        assert!(mit_covers(&m, &t, &h, 0, &roster, None)); // hit lands on s0
        assert!(!mit_covers(&m, &t, &h, 1, &roster, None)); // hit doesn't land on s1
    }

    #[test]
    fn targeted_2_picked_affects_boss_debuff_covers_both_designated_targets() {
        let roster = standard_roster();
        let m = mit("s4");
        let t = mit_type(MitAffects::BossDebuff);
        let h = hit_with(TargetPattern::Targeted, &["s0", "s1"]);

        assert!(mit_covers(&m, &t, &h, 0, &roster, None));
        assert!(mit_covers(&m, &t, &h, 1, &roster, None));
        assert!(!mit_covers(&m, &t, &h, 2, &roster, None));
    }

    #[test]
    fn affects_target_covers_only_the_picked_target_slot() {
        // Healer-cast target shield (e.g. Aquaveil) on a raidwide: only the named
        // target benefits, even though the hit lands on everyone.
        let roster = standard_roster();
        let m = mit_targeting("s3", &["s1"]);
        let t = mit_type(MitAffects::Target);
        let h = hit_with(TargetPattern::Raidwide, &[]);

        assert!(mit_covers(&m, &t, &h, 1, &roster, None)); // the picked target
        assert!(!mit_covers(&m, &t, &h, 0, &roster, None)); // someone else
        assert!(!mit_covers(&m, &t, &h, 3, &roster, None)); // the caster (not self)
    }

    #[test]
    fn affects_target_with_empty_target_slot_ids_covers_nobody() {
        // Newly-dropped target mit before the user picks a target.
        let roster = standard_roster();
        let m = mit("s3");
        let t = mit_type(MitAffects::Target);
        let h = hit_with(TargetPattern::Raidwide, &[]);

        for i in 0..8 {
            assert!(!mit_covers(&m, &t, &h, i, &roster, None));
        }
    }

    // ─── Temporal window ────────────────────────────────────────────────────

    #[test]
    fn hit_before_the_mit_s_effect_time_is_not_covered() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);

        assert!(!mit_covers(&m, &t, &hit_at(99.0), 0, &roster, None));
    }

    #[test]
    fn hit_at_the_mit_s_effect_time_t_is_covered() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);

        assert!(mit_covers(&m, &t, &hit_at(100.0), 0, &roster, None));
    }

    #[test]
    fn hit_at_t_plus_duration_is_covered_inclusive_end() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);

        assert!(mit_covers(&m, &t, &hit_at(120.0), 0, &roster, None));
    }

    #[test]
    fn hit_after_t_plus_duration_is_not_covered() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);

        assert!(!mit_covers(&m, &t, &hit_at(121.0), 0, &roster, None));
    }

    // ─── Damage type match ──────────────────────────────────────────────────

    #[test]
    fn does_not_cover_when_mit_has_no_percent_for_the_hit_s_damage_type() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = MitigationType {
            mitigation_per_type: MitPerType {
                magical: Some(20.0),
                ..MitPerType::NONE
            },
            ..mit_type(MitAffects::Party)
        };

        let physical = ResolvedHit {
            damage_type: DamageType::Physical,
            ..hit()
        };
        let magical = ResolvedHit {
            damage_type: DamageType::Magical,
            ..hit()
        };
        assert!(!mit_covers(&m, &t, &physical, 0, &roster, None));
        assert!(mit_covers(&m, &t, &magical, 0, &roster, None));
    }

    // ─── mit_interacts_with_hit (Boss ability inspector predicate) ─────────────

    #[test]
    fn interacts_hit_before_the_mit_s_effect_time_does_not_interact() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);
        assert!(!mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(99.0),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn interacts_hit_at_the_mit_s_effect_time_t_interacts() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(100.0),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn interacts_hit_at_t_plus_active_duration_sec_interacts_inclusive_end() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(120.0),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn interacts_hit_after_t_plus_active_duration_sec_does_not_interact() {
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = mit_type(MitAffects::Party);
        assert!(!mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(121.0),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn uses_the_passed_active_duration_sec_not_the_type_s_duration_seconds() {
        // A held ability whose resolved window (10s) is shorter than the type max.
        let roster = standard_roster();
        let m = mit_at("s0", 100.0);
        let t = MitigationType {
            duration_seconds: 23.0,
            ..mit_type(MitAffects::Party)
        };
        assert!(!mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(115.0),
            true,
            &roster,
            10.0
        ));
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_at(108.0),
            true,
            &roster,
            10.0
        ));
    }

    #[test]
    fn reach_raidwide_affects_party_interacts_everyone_is_hit() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = mit_type(MitAffects::Party);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn reach_raidwide_affects_self_interacts_via_the_hit_caster() {
        let roster = standard_roster();
        let m = mit("s3");
        let t = mit_type(MitAffects::Self_);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn targeted_self_mit_interacts_only_when_the_owner_is_among_the_hit_slots() {
        let roster = standard_roster();
        let t = mit_type(MitAffects::Self_);
        let h = hit_with(TargetPattern::Targeted, &["s0"]);
        assert!(mit_interacts_with_hit(
            &mit("s0"),
            &t,
            &h,
            true,
            &roster,
            20.0
        ));
        // Owner s1 is reached by the mit but isn't hit -> no overlap.
        assert!(!mit_interacts_with_hit(
            &mit("s1"),
            &t,
            &h,
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn affects_target_interacts_only_when_its_picked_target_is_among_the_hit_slots() {
        let roster = standard_roster();
        let t = mit_type(MitAffects::Target);
        let h = hit_with(TargetPattern::Targeted, &["s0"]);
        // Healer's target shield aimed at the hit tank.
        assert!(mit_interacts_with_hit(
            &mit_targeting("s2", &["s0"]),
            &t,
            &h,
            true,
            &roster,
            20.0
        ));
        // Aimed at a non-hit ally.
        assert!(!mit_interacts_with_hit(
            &mit_targeting("s2", &["s4"]),
            &t,
            &h,
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn targeted_hit_with_no_target_picked_interacts_with_nothing_empty_list() {
        let roster = standard_roster();
        let h = hit_with(TargetPattern::Targeted, &[]);
        assert!(!mit_interacts_with_hit(
            &mit("s0"),
            &mit_type(MitAffects::Self_),
            &h,
            true,
            &roster,
            20.0
        ));
        assert!(!mit_interacts_with_hit(
            &mit("s0"),
            &mit_type(MitAffects::Party),
            &h,
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn affects_none_utility_anchor_never_interacts() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = MitigationType {
            mechanic: crate::domain::types::Mechanic::Utility,
            mitigation_per_type: MitPerType::NONE,
            ..mit_type(MitAffects::None_)
        };
        assert!(!mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn an_off_type_mit_still_interacts_the_effect_string_carries_the_truth() {
        // RDM Magick Barrier ({magical:10}) on a physical raidwide: mit_covers is
        // false (no physical %), but the inspector still lists it.
        let roster = standard_roster();
        let m = mit("s7");
        let t = MitigationType {
            mitigation_per_type: MitPerType {
                magical: Some(10.0),
                ..MitPerType::NONE
            },
            ..mit_type(MitAffects::Party)
        };
        let h = ResolvedHit {
            damage_type: DamageType::Physical,
            target_pattern: TargetPattern::Raidwide,
            ..hit()
        };
        assert!(!mit_covers(&m, &t, &h, 0, &roster, None));
        assert!(mit_interacts_with_hit(&m, &t, &h, true, &roster, 20.0));
    }

    #[test]
    fn affects_boss_debuff_interacts_on_a_targetable_boss() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = mit_type(MitAffects::BossDebuff);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            true,
            &roster,
            20.0
        ));
    }

    #[test]
    fn affects_boss_debuff_is_excluded_on_an_untargetable_boss() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = mit_type(MitAffects::BossDebuff);
        assert!(!mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            false,
            &roster,
            20.0
        ));
    }

    #[test]
    fn a_party_mit_is_unaffected_by_boss_targetability() {
        let roster = standard_roster();
        let m = mit("s0");
        let t = mit_type(MitAffects::Party);
        assert!(mit_interacts_with_hit(
            &m,
            &t,
            &hit_with(TargetPattern::Raidwide, &[]),
            false,
            &roster,
            20.0
        ));
    }

    // Sanity: keeps the canonical id list exercised.
    #[test]
    fn roster_has_8_stable_ids() {
        let roster = standard_roster();
        let got: Vec<&str> = roster.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(got, SLOT_IDS.to_vec());
    }
}
