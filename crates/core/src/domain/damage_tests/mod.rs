//! Tests for `damage`. The fixtures below are shared; the test cases live in the
//! sibling part modules.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

use super::{PerPlayerHitResult, PlayerResults};
use crate::domain::test_support::standard_roster;
use crate::domain::types::{
    Barrier, BossAbilityInstance, BossAbilityType, ConditionalBonus, DamageType, Job, MitAffects,
    MitPerType, MitigationInstance, MitigationType, Roster, TargetPattern, Tier,
};

mod barrier_status;
mod crit;
mod death_trigger;
mod forms;
mod instance_overrides;
mod overrides;
mod part1;
mod part2;
mod part3;
mod part4;
mod stack_split;
mod tank_buster;

// ─── Fixtures ───────────────────────────────────────────────────────────────

/// Two tanks (s0, s1) so Tank Mastery is exercised; six non-tanks so baseline
/// (non-tank) numbers remain easy to read. (DRK, WAR, SCH, WHM, MNK, DRG, BLM, RDM)
fn roster() -> Roster {
    standard_roster()
}

/// Default boss ability type; override with struct-update syntax.
fn boss_type() -> BossAbilityType {
    BossAbilityType {
        id: "boss.replication-i".to_string(),
        name: "Replication I".to_string(),
        base_damage: 100_000.0,
        damage_type: DamageType::Magical,
        target_pattern: TargetPattern::Raidwide,
        boss_targetable: true,
        tank_buster: None,
        description: None,
        alias: None,
        multi_hit: None,
    }
}

/// Default boss ability instance; override with struct-update syntax.
fn boss_instance() -> BossAbilityInstance {
    BossAbilityInstance {
        id: "hit-1".to_string(),
        type_id: "boss.replication-i".to_string(),
        effect_time: 60.0,
        target_slot_ids: vec![],
        no_full_heal_slot_ids: vec![],
        observed_damage: vec![],
        overrides: Default::default(),
        label: None,
        series: None,
    }
}

static MIT_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A mit placement: effect_time 55, no targets or overrides, and a unique generated id (`mit-N`); override the rest
/// with struct-update syntax.
fn mit(player_slot_id: &str, type_id: &str) -> MitigationInstance {
    MitigationInstance {
        id: format!("mit-{}", MIT_COUNTER.fetch_add(1, Ordering::Relaxed)),
        type_id: type_id.to_string(),
        player_slot_id: player_slot_id.to_string(),
        effect_time: 55.0,
        target_slot_ids: vec![],
        charge_row: None,
        coverage_overrides: vec![],
        parent_instance_id: None,
        held_duration_seconds: None,
        end_after_seconds: None,
        only_slot_ids: None,
        crit: false,
        amount: None,
    }
}

fn all(v: f64) -> MitPerType {
    MitPerType::with_all(v)
}

fn max_hp_barrier(value: f64) -> Option<Barrier> {
    Some(Barrier::max_hp_pct(value))
}

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

/// The fixture mit types.
#[allow(non_snake_case)]
struct Types {
    rampart: MitigationType,
    reprisal: MitigationType,
    /// Second-job Reprisal for cross-type non-stacking tests. Distinct type_id
    /// from `reprisal` but the same `non_stacking_group` -> the engine treats
    /// them as one slot per recipient.
    reprisal_war: MitigationType,
    /// Two different-type-id party barriers sharing a non-stacking group. Used
    /// to verify that the seed-time overwrite coalesces by group rather than by
    /// id.
    grouped_barrier_a: MitigationType,
    grouped_barrier_b: MitigationType,
    dark_missionary: MitigationType,
    /// Synthetic self-shield, 30% max-HP, 20s duration -- stands in for Manaward
    /// without depending on the BLM library entry.
    self_shield_30: MitigationType,
    self_shield_20: MitigationType,
    /// Two-charge self shield (for the multi-charge test).
    self_shield_20x2: MitigationType,
    party_shield_15: MitigationType,
    /// Two-charge target_or_self shield -- used to exercise overwrite vs
    /// independence across recipients.
    target_or_self_shield_20x2: MitigationType,
    /// Two-charge target_or_self % mit -- used to exercise % overwrite.
    target_or_self_mit_10x2: MitigationType,
    /// Combo: 40% all-mit + 15% max-HP barrier on self.
    combo_guardian: MitigationType,
    /// Cross-type consumer -- stands in for Tempera Grassa, which ends Tempera
    /// Coat (self_shield_20) on the caster and seeds a 10% party pool.
    consumer_party_10: MitigationType,
    /// Tempera-shaped pair: Coat is 20% self with -60s on self-absorb.
    tempera_coat: MitigationType,
    /// Grassa consumes Coat, 10% party shield, -30s applies to its consumed
    /// parent Coat (by convention, when `consumes` is set,
    /// cooldown_reduce_on_absorb targets the consumed instance).
    tempera_grassa: MitigationType,
    /// Holy Sheltron-shaped tier: 15% outer / 8s, with an inner 15% over the
    /// first 4s. Placed on a non-tank job (PCT) so Tank Mastery doesn't muddy
    /// the math.
    tiered_self_15: MitigationType,
    /// Second tiered shape -- party-wide so it can stack with tiered_self_15 on
    /// the caster without overwriting it (different type_id).
    tiered_party_10: MitigationType,
    /// Buff-only self entry -- Thrill of Battle shape. +20% max HP for 10s, no %
    /// mit, no barrier.
    self_buff_20: MitigationType,
    /// Buff-only target_or_self entry -- Protraction shape. +10% max HP for 10s.
    tos_buff_10: MitigationType,
    /// Combo: 40% all-mit + 20% max-HP buff on self -- Great Nebula shape.
    /// Placed on a non-tank job so Tank Mastery doesn't muddy the math.
    combo_mit_buff: MitigationType,
    /// PLD Intervention-shaped target mit with a conditional bonus. 10% all / 8s
    /// outer, +10% bonus if either of two self-targeted gates is active at cast.
    conditional_target_10: MitigationType,
    /// Two self-targeted gating entries (Rampart/Guardian shape). The
    /// conditional bonus snapshots whichever one covers the bonus mit's
    /// effect_time.
    gate_a: MitigationType,
    gate_b: MitigationType,
    /// Damnation-shaped self mit: 40% all-types, 15s. Used as a dispel target.
    dispellable_mit_40: MitigationType,
    /// Passage of Arms-shaped held ability: 15% party mit, 5s floor that the
    /// player can extend by holding up to 23s. Tests exercise the
    /// instance_active_duration_seconds helper across the engine.
    held_party_mit_15: MitigationType,
    /// Shake It Off-shaped multi-target consumer: party-wide 15% max-HP barrier
    /// (+2pp per dispelled effect), 30s duration, opportunistically dispels
    /// three self-only entries on the caster slot at cast time.
    multi_consumer: MitigationType,
}

impl Types {
    /// Every fixture, in declaration order.
    fn values(&self) -> Vec<&MitigationType> {
        vec![
            &self.rampart,
            &self.reprisal,
            &self.reprisal_war,
            &self.grouped_barrier_a,
            &self.grouped_barrier_b,
            &self.dark_missionary,
            &self.self_shield_30,
            &self.self_shield_20,
            &self.self_shield_20x2,
            &self.party_shield_15,
            &self.target_or_self_shield_20x2,
            &self.target_or_self_mit_10x2,
            &self.combo_guardian,
            &self.consumer_party_10,
            &self.tempera_coat,
            &self.tempera_grassa,
            &self.tiered_self_15,
            &self.tiered_party_10,
            &self.self_buff_20,
            &self.tos_buff_10,
            &self.combo_mit_buff,
            &self.conditional_target_10,
            &self.gate_a,
            &self.gate_b,
            &self.dispellable_mit_40,
            &self.held_party_mit_15,
            &self.multi_consumer,
        ]
    }
}

fn mt(
    id: &str,
    name: &str,
    job: Job,
    cooldown_seconds: f64,
    duration_seconds: f64,
    affects: MitAffects,
) -> MitigationType {
    MitigationType {
        id: id.to_string(),
        name: name.to_string(),
        job,
        cooldown_seconds,
        duration_seconds,
        affects,
        ..MitigationType::base()
    }
}

static TYPES: LazyLock<Types> = LazyLock::new(|| Types {
    rampart: MitigationType {
        mitigation_per_type: all(20.0),
        wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Rampart".to_string(),
        ..mt(
            "drk.rampart",
            "Rampart",
            Job::DRK,
            90.0,
            20.0,
            MitAffects::Self_,
        )
    },
    reprisal: MitigationType {
        mitigation_per_type: all(10.0),
        wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Reprisal".to_string(),
        non_stacking_group: Some("reprisal".to_string()),
        ..mt(
            "drk.reprisal",
            "Reprisal",
            Job::DRK,
            60.0,
            15.0,
            MitAffects::BossDebuff,
        )
    },
    reprisal_war: MitigationType {
        mitigation_per_type: all(10.0),
        wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Reprisal".to_string(),
        non_stacking_group: Some("reprisal".to_string()),
        ..mt(
            "war.reprisal",
            "Reprisal",
            Job::WAR,
            60.0,
            15.0,
            MitAffects::BossDebuff,
        )
    },
    grouped_barrier_a: MitigationType {
        barrier: max_hp_barrier(20.0),
        non_stacking_group: Some("synth.grouped_barrier".to_string()),
        wiki_url: "https://example.com/grouped-barrier-a".to_string(),
        ..mt(
            "synth.grouped_barrier_a",
            "Synth Grouped Barrier A",
            Job::BRD,
            90.0,
            20.0,
            MitAffects::Party,
        )
    },
    grouped_barrier_b: MitigationType {
        barrier: max_hp_barrier(10.0),
        non_stacking_group: Some("synth.grouped_barrier".to_string()),
        wiki_url: "https://example.com/grouped-barrier-b".to_string(),
        ..mt(
            "synth.grouped_barrier_b",
            "Synth Grouped Barrier B",
            Job::MCH,
            90.0,
            20.0,
            MitAffects::Party,
        )
    },
    dark_missionary: MitigationType {
        mitigation_per_type: MitPerType {
            magical: Some(10.0),
            ..MitPerType::NONE
        },
        wiki_url: "https://ffxiv.consolegameswiki.com/wiki/Dark_Missionary".to_string(),
        ..mt(
            "drk.dark_missionary",
            "Dark Missionary",
            Job::DRK,
            90.0,
            15.0,
            MitAffects::Party,
        )
    },
    self_shield_30: MitigationType {
        barrier: max_hp_barrier(30.0),
        wiki_url: "https://example.com/shield".to_string(),
        ..mt(
            "synth.self_shield_30",
            "Synth Self Shield 30",
            Job::BLM,
            120.0,
            20.0,
            MitAffects::Self_,
        )
    },
    self_shield_20: MitigationType {
        barrier: max_hp_barrier(20.0),
        wiki_url: "https://example.com/shield20".to_string(),
        ..mt(
            "synth.self_shield_20",
            "Synth Self Shield 20",
            Job::RDM,
            60.0,
            10.0,
            MitAffects::Self_,
        )
    },
    self_shield_20x2: MitigationType {
        max_charges: 2,
        barrier: max_hp_barrier(20.0),
        wiki_url: "https://example.com/shield20x2".to_string(),
        ..mt(
            "synth.self_shield_20x2",
            "Synth Self Shield 20 (x2)",
            Job::SMN,
            60.0,
            30.0,
            MitAffects::Self_,
        )
    },
    party_shield_15: MitigationType {
        barrier: max_hp_barrier(15.0),
        wiki_url: "https://example.com/partyshield15".to_string(),
        ..mt(
            "synth.party_shield_15",
            "Synth Party Shield 15",
            Job::WAR,
            90.0,
            30.0,
            MitAffects::Party,
        )
    },
    target_or_self_shield_20x2: MitigationType {
        max_charges: 2,
        barrier: max_hp_barrier(20.0),
        wiki_url: "https://example.com/tos-shield-20x2".to_string(),
        ..mt(
            "synth.tos_shield_20x2",
            "Synth ToS Shield 20 (x2)",
            Job::DRK,
            15.0,
            30.0,
            MitAffects::TargetOrSelf,
        )
    },
    target_or_self_mit_10x2: MitigationType {
        mitigation_per_type: all(10.0),
        max_charges: 2,
        wiki_url: "https://example.com/tos-mit-10x2".to_string(),
        ..mt(
            "synth.tos_mit_10x2",
            "Synth ToS Mit 10 (x2)",
            Job::DRK,
            60.0,
            10.0,
            MitAffects::TargetOrSelf,
        )
    },
    combo_guardian: MitigationType {
        mitigation_per_type: all(40.0),
        barrier: max_hp_barrier(15.0),
        wiki_url: "https://example.com/comboguardian".to_string(),
        ..mt(
            "synth.combo_guardian",
            "Synth Combo Guardian",
            Job::PLD,
            120.0,
            15.0,
            MitAffects::Self_,
        )
    },
    consumer_party_10: MitigationType {
        barrier: max_hp_barrier(10.0),
        consumes: Some("synth.self_shield_20".to_string()),
        wiki_url: "https://example.com/consumer-party-10".to_string(),
        ..mt(
            "synth.consumer_party_10",
            "Synth Consumer Party 10",
            Job::PCT,
            120.0,
            10.0,
            MitAffects::Party,
        )
    },
    tempera_coat: MitigationType {
        barrier: max_hp_barrier(20.0),
        cooldown_reduce_on_absorb: Some(60.0),
        wiki_url: "https://example.com/tempera-coat".to_string(),
        ..mt(
            "synth.tempera_coat",
            "Synth Tempera Coat",
            Job::PCT,
            120.0,
            10.0,
            MitAffects::Self_,
        )
    },
    tempera_grassa: MitigationType {
        barrier: max_hp_barrier(10.0),
        consumes: Some("synth.tempera_coat".to_string()),
        cooldown_reduce_on_absorb: Some(30.0),
        wiki_url: "https://example.com/tempera-grassa".to_string(),
        ..mt(
            "synth.tempera_grassa",
            "Synth Tempera Grassa",
            Job::PCT,
            120.0,
            10.0,
            MitAffects::Party,
        )
    },
    tiered_self_15: MitigationType {
        mitigation_per_type: all(15.0),
        tiers: Some(vec![Tier {
            offset_seconds: 0.0,
            duration_seconds: 4.0,
            mitigation_per_type: all(15.0),
        }]),
        wiki_url: "https://example.com/tiered-self-15".to_string(),
        ..mt(
            "synth.tiered_self_15",
            "Synth Tiered Self 15",
            Job::PCT,
            5.0,
            8.0,
            MitAffects::Self_,
        )
    },
    tiered_party_10: MitigationType {
        mitigation_per_type: all(10.0),
        tiers: Some(vec![Tier {
            offset_seconds: 0.0,
            duration_seconds: 4.0,
            mitigation_per_type: all(10.0),
        }]),
        wiki_url: "https://example.com/tiered-party-10".to_string(),
        ..mt(
            "synth.tiered_party_10",
            "Synth Tiered Party 10",
            Job::PCT,
            5.0,
            8.0,
            MitAffects::Party,
        )
    },
    self_buff_20: MitigationType {
        max_hp_buff_pct: Some(20.0),
        wiki_url: "https://example.com/self-buff-20".to_string(),
        ..mt(
            "synth.self_buff_20",
            "Synth Self Buff 20",
            Job::WAR,
            90.0,
            10.0,
            MitAffects::Self_,
        )
    },
    tos_buff_10: MitigationType {
        max_hp_buff_pct: Some(10.0),
        wiki_url: "https://example.com/tos-buff-10".to_string(),
        ..mt(
            "synth.tos_buff_10",
            "Synth ToS Buff 10",
            Job::SCH,
            60.0,
            10.0,
            MitAffects::TargetOrSelf,
        )
    },
    combo_mit_buff: MitigationType {
        mitigation_per_type: all(40.0),
        max_hp_buff_pct: Some(20.0),
        wiki_url: "https://example.com/combo-mit-buff".to_string(),
        ..mt(
            "synth.combo_mit_buff",
            "Synth Combo Mit+Buff",
            Job::BLM,
            120.0,
            15.0,
            MitAffects::Self_,
        )
    },
    conditional_target_10: MitigationType {
        mitigation_per_type: all(10.0),
        conditional_bonus: Some(ConditionalBonus {
            requires_active: strings(&["synth.gate_a", "synth.gate_b"]),
            mitigation_per_type: all(10.0),
        }),
        wiki_url: "https://example.com/conditional-target-10".to_string(),
        ..mt(
            "synth.conditional_target_10",
            "Synth Conditional Target 10",
            Job::PLD,
            10.0,
            8.0,
            MitAffects::Target,
        )
    },
    gate_a: MitigationType {
        mitigation_per_type: all(20.0),
        wiki_url: "https://example.com/gate-a".to_string(),
        ..mt(
            "synth.gate_a",
            "Synth Gate A",
            Job::PLD,
            90.0,
            20.0,
            MitAffects::Self_,
        )
    },
    gate_b: MitigationType {
        mitigation_per_type: all(40.0),
        wiki_url: "https://example.com/gate-b".to_string(),
        ..mt(
            "synth.gate_b",
            "Synth Gate B",
            Job::PLD,
            120.0,
            15.0,
            MitAffects::Self_,
        )
    },
    dispellable_mit_40: MitigationType {
        mitigation_per_type: all(40.0),
        wiki_url: "https://example.com/dispellable-mit-40".to_string(),
        ..mt(
            "synth.dispellable_mit_40",
            "Synth Dispellable Mit 40",
            Job::WAR,
            120.0,
            15.0,
            MitAffects::Self_,
        )
    },
    held_party_mit_15: MitigationType {
        min_duration_seconds: Some(5.0),
        mitigation_per_type: all(15.0),
        wiki_url: "https://example.com/held-party-mit-15".to_string(),
        ..mt(
            "synth.held_party_mit_15",
            "Synth Held Party Mit 15",
            Job::PLD,
            120.0,
            23.0,
            MitAffects::Party,
        )
    },
    multi_consumer: MitigationType {
        barrier: max_hp_barrier(15.0),
        consumes_many: Some(strings(&[
            "synth.dispellable_mit_40",
            "synth.self_buff_20",
            "synth.tiered_self_15",
        ])),
        barrier_bonus_per_dispelled_pct: Some(2.0),
        wiki_url: "https://example.com/multi-consumer".to_string(),
        ..mt(
            "synth.multi_consumer",
            "Synth Multi Consumer",
            Job::WAR,
            90.0,
            30.0,
            MitAffects::Party,
        )
    },
});

/// First fixture entry with a matching id.
fn lookup(id: &str) -> Option<&'static MitigationType> {
    TYPES.values().into_iter().find(|t| t.id == id)
}

/// Convenience: pull the damage-taken-to-HP number from a result array. `None`
/// -> `None`. Lets assertions read tidily.
fn dmg(arr: &PlayerResults) -> Vec<Option<f64>> {
    arr.iter()
        .map(|r: &Option<PerPlayerHitResult>| r.map(|r| r.damage_taken_to_hp))
        .collect()
}

/// Approximate equality: `|actual - expected| < eps`.
fn close(actual: f64, expected: f64, eps: f64) -> bool {
    (actual - expected).abs() < eps
}
