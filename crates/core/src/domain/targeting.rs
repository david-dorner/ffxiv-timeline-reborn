//! Targeting -- the user-picked player slots an instance's effect is aimed at.
//! Applies to both boss instances (who is hit) and mit instances (who is
//! protected). See CONTEXT.md.
//!
//! Pure functions.

use super::tank_buster::targeting_counts_for_type;
use super::types::{
    BossAbilityInstance, BossAbilityType, MitAffects, MitigationInstance, MitigationType,
    TargetPattern,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetingState {
    /// Minimum slots that must be selected for the instance to be "complete"
    /// (0 or 1).
    pub min_count: usize,
    /// Maximum slots allowed (0, 1 or 8). Boss `raidwide` -> 0; boss `targeted` /
    /// `stack` -> 8 (any non-empty subset of the party). Mit `affects: target` ->
    /// 1; all other mit affects -> 0.
    pub max_count: usize,
    pub selection: Vec<String>,
    pub is_complete: bool,
}

/// Min/max slot counts for a target pattern (see [`targeting_counts_for_pattern`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetingCounts {
    pub min_count: usize,
    pub max_count: usize,
}

/// Pattern -> (min/max). Exposed so type-only callers (e.g. the panel's "+ Add
/// placement" form) can compute counts without fabricating an instance.
pub fn targeting_counts_for_pattern(pattern: TargetPattern) -> TargetingCounts {
    match pattern {
        TargetPattern::Targeted | TargetPattern::Stack => TargetingCounts {
            min_count: 1,
            max_count: 8,
        },
        TargetPattern::Raidwide => TargetingCounts {
            min_count: 0,
            max_count: 0,
        },
    }
}

pub fn targeting_for_boss(inst: &BossAbilityInstance, ty: &BossAbilityType) -> TargetingState {
    let TargetingCounts {
        min_count,
        max_count,
    } = targeting_counts_for_type(ty);
    let selection = inst.target_slot_ids.clone();
    TargetingState {
        min_count,
        max_count,
        is_complete: selection.len() >= min_count,
        selection,
    }
}

/// `affects: target` and `affects: target_or_self` both need a user-picked
/// recipient. They differ in picker behavior, not in the count requirement.
pub fn targeting_for_mit(inst: &MitigationInstance, ty: &MitigationType) -> TargetingState {
    let needed = if matches!(ty.affects, MitAffects::Target | MitAffects::TargetOrSelf) {
        1
    } else {
        0
    };
    let selection = inst.target_slot_ids.clone();
    TargetingState {
        min_count: needed,
        max_count: needed,
        is_complete: selection.len() >= needed,
        selection,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{DamageType, Job};

    fn boss_type(pattern: TargetPattern) -> BossAbilityType {
        BossAbilityType {
            id: "t".into(),
            name: "Test".into(),
            base_damage: 100_000.0,
            damage_type: DamageType::Magical,
            target_pattern: pattern,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    fn boss_instance(target_slot_ids: &[&str]) -> BossAbilityInstance {
        BossAbilityInstance {
            id: "i".into(),
            type_id: "t".into(),
            effect_time: 0.0,
            target_slot_ids: target_slot_ids.iter().map(|s| s.to_string()).collect(),
            no_full_heal_slot_ids: vec![],
            observed_damage: vec![],
            overrides: Default::default(),
            label: None,
            series: None,
        }
    }

    fn mit_type(affects: MitAffects) -> MitigationType {
        MitigationType {
            id: "mt".into(),
            name: "Test mit".into(),
            job: Job::WHM,
            cooldown_seconds: 60.0,
            duration_seconds: 10.0,
            mitigation_per_type: crate::domain::types::MitPerType::with_all(10.0),
            affects,
            wiki_url: "https://example.com".into(),
            ..MitigationType::base()
        }
    }

    fn mit_instance(target_slot_ids: &[&str]) -> MitigationInstance {
        MitigationInstance {
            id: "m".into(),
            type_id: "mt".into(),
            player_slot_id: "s0".into(),
            effect_time: 0.0,
            target_slot_ids: target_slot_ids.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    // ─── targeting_for_boss — min/max counts by pattern ───────────────────────

    #[test]
    fn raidwide_0_min_0_max() {
        let t = targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Raidwide));
        assert_eq!(t.min_count, 0);
        assert_eq!(t.max_count, 0);
    }
    #[test]
    fn targeted_1_min_8_max_any_non_empty_subset() {
        let t = targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Targeted));
        assert_eq!(t.min_count, 1);
        assert_eq!(t.max_count, 8);
    }
    #[test]
    fn stack_1_min_8_max_same_shape_as_targeted() {
        let t = targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Stack));
        assert_eq!(t.min_count, 1);
        assert_eq!(t.max_count, 8);
    }

    // ─── targeting_for_boss — is_complete ──────────────────────────────────────

    #[test]
    fn raidwide_is_complete_regardless_of_selection() {
        assert!(
            targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Raidwide))
                .is_complete
        );
    }
    #[test]
    fn targeted_is_incomplete_when_empty() {
        assert!(
            !targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Targeted))
                .is_complete
        );
    }
    #[test]
    fn targeted_is_complete_with_one_slot_minimum_met() {
        let inst = boss_instance(&["s0"]);
        assert!(targeting_for_boss(&inst, &boss_type(TargetPattern::Targeted)).is_complete);
    }
    #[test]
    fn targeted_remains_complete_with_multiple_slots_under_the_8_cap() {
        let inst = boss_instance(&["s0", "s3", "s7"]);
        assert!(targeting_for_boss(&inst, &boss_type(TargetPattern::Targeted)).is_complete);
    }
    #[test]
    fn stack_is_incomplete_when_empty() {
        assert!(
            !targeting_for_boss(&boss_instance(&[]), &boss_type(TargetPattern::Stack)).is_complete
        );
    }
    #[test]
    fn stack_is_complete_with_at_least_one_slot() {
        let inst = boss_instance(&["s2"]);
        assert!(targeting_for_boss(&inst, &boss_type(TargetPattern::Stack)).is_complete);
    }

    // ─── targeting_for_mit — min/max counts by affects ────────────────────────

    #[test]
    fn mit_self_0_0() {
        let t = targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::Self_));
        assert_eq!(t.min_count, 0);
        assert_eq!(t.max_count, 0);
    }
    #[test]
    fn mit_party_0_0() {
        let t = targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::Party));
        assert_eq!(t.min_count, 0);
        assert_eq!(t.max_count, 0);
    }
    #[test]
    fn mit_boss_debuff_0_0() {
        let t = targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::BossDebuff));
        assert_eq!(t.min_count, 0);
        assert_eq!(t.max_count, 0);
    }
    #[test]
    fn mit_target_1_1() {
        let t = targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::Target));
        assert_eq!(t.min_count, 1);
        assert_eq!(t.max_count, 1);
    }

    // ─── targeting_for_mit — is_complete ───────────────────────────────────────

    #[test]
    fn affects_party_is_complete_regardless_of_selection() {
        assert!(targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::Party)).is_complete);
    }
    #[test]
    fn affects_target_is_incomplete_when_target_slot_ids_is_empty() {
        assert!(!targeting_for_mit(&mit_instance(&[]), &mit_type(MitAffects::Target)).is_complete);
    }
    #[test]
    fn affects_target_is_complete_when_target_slot_ids_has_one_entry() {
        let m = mit_instance(&["s2"]);
        assert!(targeting_for_mit(&m, &mit_type(MitAffects::Target)).is_complete);
    }

    // ─── targeting_for_* — selection passthrough ──────────────────────────────

    #[test]
    fn boss_selection_mirrors_instance_target_slot_ids() {
        let inst = boss_instance(&["s4", "s5"]);
        assert_eq!(
            targeting_for_boss(&inst, &boss_type(TargetPattern::Targeted)).selection,
            vec!["s4".to_string(), "s5".to_string()]
        );
    }
    #[test]
    fn mit_selection_mirrors_instance_target_slot_ids() {
        let m = mit_instance(&["s7"]);
        assert_eq!(
            targeting_for_mit(&m, &mit_type(MitAffects::Target)).selection,
            vec!["s7".to_string()]
        );
    }
}
