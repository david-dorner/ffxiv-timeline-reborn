//! Per-placement overrides in the damage math: one instance's own damage, type and
//! boss targetability apply to it alone; its siblings keep the type's values.

use super::*;
use crate::domain::damage::compute_damage_timeline;

fn run(
    hits: &[BossAbilityInstance],
    mits: &[MitigationInstance],
) -> std::collections::HashMap<String, PlayerResults> {
    compute_damage_timeline(hits, &[boss_type()], mits, &lookup, &roster(), None)
}

fn hit_at(id: &str, t: f64) -> BossAbilityInstance {
    BossAbilityInstance {
        id: id.to_string(),
        effect_time: t,
        ..boss_instance()
    }
}

#[test]
fn an_overridden_damage_and_type_apply_to_that_instance_only() {
    let mut changed = hit_at("changed", 80.0);
    changed.overrides.base_damage = Some(50_000.0);
    changed.overrides.damage_type = Some(DamageType::Physical);
    // A party mit that only reduces physical damage.
    let physical_only = MitigationType {
        mitigation_per_type: MitPerType {
            physical: Some(10.0),
            ..MitPerType::default()
        },
        ..mt(
            "x.physical_guard",
            "Guard",
            Job::SCH,
            60.0,
            30.0,
            MitAffects::Party,
        )
    };
    let lookup_guard = |id: &str| (id == physical_only.id).then_some(&physical_only);
    let guard = MitigationInstance {
        id: "guard".to_string(),
        effect_time: 55.0,
        ..mit("s2", "x.physical_guard")
    };
    let out = compute_damage_timeline(
        &[hit_at("plain", 60.0), changed],
        &[boss_type()],
        &[guard],
        &lookup_guard,
        &roster(),
        None,
    );
    // Slot 3 (WHM) takes the raw damage; the guard only touches the physical hit.
    assert_eq!(dmg(&out["plain"])[3], Some(100_000.0));
    assert_eq!(dmg(&out["changed"])[3], Some(45_000.0));
}

#[test]
fn an_untargetable_override_drops_a_boss_debuff_for_that_instance_only() {
    let reprisal = MitigationInstance {
        id: "reprisal".to_string(),
        effect_time: 55.0,
        ..mit("s0", "drk.reprisal")
    };
    let mut untargetable = hit_at("untargetable", 65.0);
    untargetable.overrides.boss_targetable = Some(false);
    let out = run(&[hit_at("targetable", 60.0), untargetable], &[reprisal]);
    assert_eq!(dmg(&out["targetable"])[2], Some(90_000.0));
    assert_eq!(dmg(&out["untargetable"])[2], Some(100_000.0));
}
