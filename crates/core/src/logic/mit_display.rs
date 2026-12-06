//! Pure predicates that decide which mitigation casts the views show or badge:
//! the group mitigation filter, the receiver of a tank's cooldown, modifier casts
//! and the tank buster set. Display only; the damage engine never reads them.
//!
//! Modifier casts in the per-hit views (Simple view, image export, markdown share),
//! see [`modifier_show`]; the canvas keeps its own bars:
//!
//! | Cast | Shown as |
//! |---|---|
//! | sge.zoe | badge on the Eukrasian shield that used it; nothing with Pneuma |
//! | sch.recitation | badge on Adloquium / Concitation / Indomitability / Excogitation |
//! | sch.emergency_tactics | badge on Adloquium / Concitation (its window is unchanged) |
//! | sch.deployment_tactics | badge on the Adloquium / Concitation whose Galvanize it took over; a normal chip when there is none |
//! | any prime, unused | one chip on the first hit of its window, no markers |
//! | sge.pneuma | normal chip (no duration, exact-time hits only) |
//! | sch.dissipation, sch.seraphism, sch.fey_illumination, sch.summon_seraph, sch.consolation, ast.neutral_sect | normal chips; the forms they cause already rename the casts |
//! | whm.divine_caress, ast.sun_sign | normal gated child chips |
//! | sge.krasis, sge.physis_ii, sge.philosophia, ast.the_arrow, whm.asylum, brd.natures_minne, mnk.mantra, sch.protraction | normal chips |
//! | whm.liturgy_end, ast.microcosmos, ast.stellar_detonation, ast.horoscope_activate | unchanged follow-up ends |
//! | war.shake_it_off, pct.tempera_grassa | unchanged (they consume other casts) |

use std::collections::HashSet;
use std::sync::LazyLock;

use crate::data::mit_library::{get_gated_children_of, get_mit_by_id, mit_library};
use crate::domain::barrier_size::resolved_barrier;
use crate::domain::cast_resolution::CastResolution;
use crate::domain::types::{
    derive_role, BossAbilityType, FormBarrier, Mechanic, MitAffects, MitigationInstance,
    MitigationType, PlayerSlot, PrimeEffect, Role,
};

/// The type itself shields or mitigates someone other than the caster, or is a
/// party-wide anchor.
fn is_own_group_mitigation(ty: &MitigationType) -> bool {
    let reaches_others = matches!(
        ty.affects,
        MitAffects::Party | MitAffects::BossDebuff | MitAffects::Target | MitAffects::TargetOrSelf
    );
    let damage_reducing = ty.mitigation_per_type.has_nonzero_magnitude()
        || ty.barrier.is_some()
        || ty
            .forms
            .iter()
            .any(|f| matches!(f.barrier, FormBarrier::Replace(_)))
        || ty.mechanic == Mechanic::Invuln
        || ty.spreads_pool.is_some();
    let group_anchor = ty.mechanic == Mechanic::Utility && ty.affects == MitAffects::Party;
    reaches_others && (damage_reducing || group_anchor)
}

/// Types that count as group mitigation although they only heal, buff healing or
/// modify another cast.
const ALSO_GROUP: [&str; 13] = [
    "whm.asylum",
    "whm.liturgy_of_the_bell",
    "ast.celestial_opposition",
    "sge.physis_ii",
    "sge.philosophia",
    "sge.zoe",
    "sch.seraphism",
    "sch.protraction",
    "sch.recitation",
    "mnk.mantra",
    "mnk.riddle_of_earth",
    "nin.shade_shift",
    "brd.natures_minne",
];

/// Types that reduce damage for others but are not treated as group mitigation:
/// single-target shields and mitigation, and the cards.
const NOT_GROUP: [&str; 9] = [
    "pld.intervention",
    "whm.aquaveil",
    "whm.divine_benison",
    "sge.taurochole",
    "sge.haima",
    "ast.celestial_intersection",
    "ast.exaltation",
    "ast.the_bole",
    "ast.the_spire",
];

/// Ids of the library types that count as group mitigation, child clause included.
static GROUP_MITIGATION_IDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    mit_library()
        .iter()
        .filter(|ty| {
            !NOT_GROUP.contains(&ty.id.as_str())
                && (ALSO_GROUP.contains(&ty.id.as_str())
                    || is_own_group_mitigation(ty)
                    || get_gated_children_of(&ty.id)
                        .into_iter()
                        .any(is_own_group_mitigation))
        })
        .map(|ty| ty.id.as_str())
        .collect()
});

/// Whether a type mitigates for others: it reaches someone besides the caster and
/// reduces damage, or anchors a party-wide window. A type with a gated child that
/// does so counts too (Tempera Coat, Neutral Sect, Summon Seraph). Heal-only buffs
/// and self-only cooldowns do not.
pub fn is_group_mitigation(ty: &MitigationType) -> bool {
    GROUP_MITIGATION_IDS.contains(ty.id.as_str())
}

/// Whether a Neutral Sect of the same caster is up at the time of `inst`.
fn under_neutral_sect(inst: &MitigationInstance, mits: &[MitigationInstance]) -> bool {
    let Some(sect) = get_mit_by_id("ast.neutral_sect") else {
        return false;
    };
    mits.iter()
        .filter(|m| m.type_id == sect.id && m.player_slot_id == inst.player_slot_id)
        .any(|m| {
            let length = m
                .end_after_seconds
                .map_or(sect.duration_seconds, |e| e.min(sect.duration_seconds));
            m.effect_time <= inst.effect_time && inst.effect_time < m.effect_time + length
        })
}

/// Whether a cast of a type that only counts as group mitigation in one situation is
/// in that situation: Helios Conjunction and Aspected Benefic under Neutral Sect (the
/// shield they add) and Tempera Coat when Tempera Grassa spread it.
fn meets_group_condition(inst: &MitigationInstance, mits: &[MitigationInstance]) -> bool {
    match inst.type_id.as_str() {
        "ast.helios_conjunction" | "ast.aspected_benefic" => under_neutral_sect(inst, mits),
        "pct.tempera_coat" => mits.iter().any(|m| {
            m.type_id == "pct.tempera_grassa"
                && m.parent_instance_id.as_deref() == Some(inst.id.as_str())
        }),
        _ => true,
    }
}

/// Ids of the casts a "group mitigation only" view hides: casts of types that are
/// not group mitigation, casts that miss the condition of their type (see
/// `meets_group_condition`), and single-target casts whose picked targets are all
/// the caster's own slot, or all tanks when a tank casts them. A cast with no target
/// picked yet stays visible.
pub fn non_group_mit_ids(roster: &[PlayerSlot], mits: &[MitigationInstance]) -> HashSet<String> {
    mits.iter()
        .filter(|m| {
            let Some(ty) = get_mit_by_id(&m.type_id) else {
                return false;
            };
            if !is_group_mitigation(ty) || !meets_group_condition(m, mits) {
                return true;
            }
            let single_target = matches!(ty.affects, MitAffects::Target | MitAffects::TargetOrSelf);
            let Some(caster) = roster.iter().find(|s| s.id == m.player_slot_id) else {
                return false;
            };
            let is_tank = |id: &String| {
                roster
                    .iter()
                    .find(|s| s.id == *id)
                    .is_some_and(|s| derive_role(s.job) == Role::Tank)
            };
            // A tank's cooldown shows only on a healer or DPS; anyone else's, on anyone
            // but the caster.
            let stays_in_place = if derive_role(caster.job) == Role::Tank {
                m.target_slot_ids.iter().all(is_tank)
            } else {
                m.target_slot_ids.iter().all(|t| *t == m.player_slot_id)
            };
            single_target && !m.target_slot_ids.is_empty() && stays_in_place
        })
        .map(|m| m.id.clone())
        .collect()
}

/// Who a tank's cooldown is cast on, when that is someone else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Receiver<'a> {
    /// Self-only, party-wide or not cast by a tank.
    None,
    /// A single-target cast with no target picked yet.
    Unset,
    Slot(&'a PlayerSlot),
}

/// The receiver of a tank's single-target cooldown: the first picked target that
/// is not the caster and exists in the roster.
pub fn cooldown_receiver<'a>(
    inst: &MitigationInstance,
    ty: &MitigationType,
    roster: &'a [PlayerSlot],
) -> Receiver<'a> {
    let caster_is_tank = roster
        .iter()
        .find(|s| s.id == inst.player_slot_id)
        .is_some_and(|s| derive_role(s.job) == Role::Tank);
    if !caster_is_tank || !matches!(ty.affects, MitAffects::Target | MitAffects::TargetOrSelf) {
        return Receiver::None;
    }
    if inst.target_slot_ids.is_empty() {
        return Receiver::Unset;
    }
    inst.target_slot_ids
        .iter()
        .filter(|id| **id != inst.player_slot_id)
        .find_map(|id| roster.iter().find(|s| s.id == *id))
        .map_or(Receiver::None, Receiver::Slot)
}

/// A cast that changes another cast: it leaves a status for the caster's next
/// qualifying cast (Zoe, Recitation, Emergency Tactics) or takes a shield of one over
/// (Deployment Tactics).
pub fn is_modifier_cast(ty: &MitigationType) -> bool {
    !ty.primes.is_empty() || ty.spreads_pool.is_some()
}

/// The cast whose shield a spreading cast takes over: the latest cast of the same
/// caster, on the same target, whose open window carries the spread status.
fn spread_source<'a>(
    inst: &MitigationInstance,
    ty: &MitigationType,
    resolution: &CastResolution,
    mits: &'a [MitigationInstance],
) -> Option<&'a MitigationInstance> {
    let key = &ty.spreads_pool.as_ref()?.status.key;
    let target = |m: &MitigationInstance| {
        m.target_slot_ids
            .first()
            .map_or(m.player_slot_id.clone(), Clone::clone)
    };
    mits.iter()
        .filter(|m| m.player_slot_id == inst.player_slot_id && target(m) == target(inst))
        .filter(|m| m.effect_time <= inst.effect_time)
        .filter(|m| {
            let (Some(source_ty), Some(cast)) = (get_mit_by_id(&m.type_id), resolution.get(&m.id))
            else {
                return false;
            };
            cast.is_open_at(m.effect_time, inst.effect_time)
                && resolved_barrier(source_ty, Some(cast))
                    .and_then(|b| b.status.as_ref())
                    .is_some_and(|s| s.key == *key)
        })
        .max_by(|a, b| a.effect_time.total_cmp(&b.effect_time))
}

/// How a modifier cast shows where casts are listed per hit (Simple view, image
/// export, markdown share).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifierShow<'a> {
    /// No chip of its own: a badge on the Home chip of the cast that used it (the id).
    Badge(&'a str),
    /// Not shown at all: it only raised the healing of a cast without a barrier
    /// (Zoe on Pneuma), which the per-hit views do not show.
    Hidden,
    /// Nothing used it: one chip on the first hit of its window, no Coverage markers.
    Unused,
}

/// How a cast of a modifier type shows (`None` for any other cast). The cast that used
/// it is looked up in `mits`; when it is not there the modifier counts as unused.
pub fn modifier_show<'a>(
    inst: &MitigationInstance,
    ty: &MitigationType,
    resolution: &'a CastResolution,
    mits: &'a [MitigationInstance],
) -> Option<ModifierShow<'a>> {
    if !is_modifier_cast(ty) {
        return None;
    }
    if ty.spreads_pool.is_some() {
        // Without a shield to take over it stays a chip of its own.
        return spread_source(inst, ty, resolution, mits).map(|m| ModifierShow::Badge(&m.id));
    }
    let Some((consumer_id, _)) = resolution
        .get(&inst.id)
        .and_then(|r| r.consumed_by.as_ref())
    else {
        return Some(ModifierShow::Unused);
    };
    let Some(consumer) = mits.iter().find(|m| m.id == *consumer_id) else {
        return Some(ModifierShow::Unused);
    };
    let Some(consumer_ty) = get_mit_by_id(&consumer.type_id) else {
        return Some(ModifierShow::Unused);
    };
    let heal_only = ty
        .primes
        .iter()
        .find(|p| p.targets.contains(&consumer.type_id))
        .is_some_and(|p| matches!(p.effect, PrimeEffect::HealPct(_)));
    let shieldless = resolved_barrier(consumer_ty, resolution.get(consumer_id)).is_none();
    Some(if heal_only && shieldless {
        ModifierShow::Hidden
    } else {
        ModifierShow::Badge(consumer_id)
    })
}

/// Ids of the tank buster types.
pub fn tank_buster_type_ids(types: &[BossAbilityType]) -> HashSet<String> {
    types
        .iter()
        .filter(|t| t.tank_buster.is_some())
        .map(|t| t.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{DamageType, Job, TankBuster, TargetPattern};

    fn ty(id: &str) -> &'static MitigationType {
        get_mit_by_id(id).unwrap_or_else(|| panic!("no library type {id}"))
    }

    fn named(name: &str) -> &'static MitigationType {
        mit_library()
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("no library type named {name}"))
    }

    fn roster() -> Vec<PlayerSlot> {
        [
            ("s1", Job::WAR),
            ("s2", Job::PLD),
            ("s3", Job::WHM),
            ("s4", Job::SCH),
        ]
        .into_iter()
        .map(|(id, job)| PlayerSlot::new(id, job))
        .collect()
    }

    fn cast(ty: &MitigationType, slot: &str, targets: &[&str]) -> MitigationInstance {
        MitigationInstance {
            id: format!("{}-{slot}", ty.id),
            type_id: ty.id.clone(),
            player_slot_id: slot.into(),
            target_slot_ids: targets.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn group_mitigation_passes_for_shared_and_single_target_mitigation() {
        for name in [
            "Reprisal",
            "Divine Veil",
            "Shake It Off",
            "Oblation",
            "Heart of Corundum",
            "Feint",
            "Addle",
            "Tactician",
            "Sacred Soil",
            "Kerachole",
        ] {
            assert!(is_group_mitigation(named(name)), "{name}");
        }
    }

    #[test]
    fn group_mitigation_fails_for_self_only_and_heal_only_types() {
        for name in [
            "Rampart",
            "Holmgang",
            "Tengentsu",
            "Manaward",
            "Draw",
            "Intervention",
            "Aquaveil",
            "Taurochole",
            "Exaltation",
            "The Bole",
        ] {
            assert!(!is_group_mitigation(named(name)), "{name}");
        }
    }

    #[test]
    fn a_parent_passes_through_its_gated_child() {
        for name in ["Tempera Coat", "Neutral Sect", "Summon Seraph"] {
            assert!(is_group_mitigation(named(name)), "{name}");
        }
    }

    #[test]
    fn group_mitigation_count_matches_the_library_analysis() {
        let count = mit_library()
            .iter()
            .filter(|t| is_group_mitigation(t))
            .count();
        assert_eq!(count, 79);
    }

    #[test]
    fn non_group_ids_hide_self_only_types() {
        let rampart = ty(&named("Rampart").id);
        let reprisal = ty(&named("Reprisal").id);
        let mits = [cast(rampart, "s1", &[]), cast(reprisal, "s1", &[])];
        let hidden = non_group_mit_ids(&roster(), &mits);
        assert_eq!(hidden, HashSet::from([mits[0].id.clone()]));
    }

    #[test]
    fn non_group_ids_hide_single_target_casts_on_the_caster_only() {
        let oblation = named("Oblation");
        let on_self = cast(oblation, "s1", &["s1"]);
        let on_other = MitigationInstance {
            id: "other".into(),
            ..cast(oblation, "s1", &["s3"])
        };
        let unset = MitigationInstance {
            id: "unset".into(),
            ..cast(oblation, "s1", &[])
        };
        let hidden = non_group_mit_ids(&roster(), &[on_self.clone(), on_other, unset]);
        assert_eq!(hidden, HashSet::from([on_self.id]));
    }

    #[test]
    fn receiver_is_the_other_slot_of_a_tank_single_target_cast() {
        let roster = roster();
        let intervention = named("Intervention");
        let inst = cast(intervention, "s2", &["s1"]);
        assert_eq!(
            cooldown_receiver(&inst, intervention, &roster),
            Receiver::Slot(&roster[0])
        );
    }

    #[test]
    fn receiver_is_none_for_self_party_and_non_tank_casts() {
        let roster = roster();
        let oblation = named("Oblation");
        let on_self = cast(oblation, "s2", &["s2"]);
        assert_eq!(
            cooldown_receiver(&on_self, oblation, &roster),
            Receiver::None
        );
        let shake = named("Shake It Off");
        assert_eq!(
            cooldown_receiver(&cast(shake, "s1", &[]), shake, &roster),
            Receiver::None
        );
        let adloquium = named("Adloquium");
        assert_eq!(
            cooldown_receiver(&cast(adloquium, "s4", &["s1"]), adloquium, &roster),
            Receiver::None
        );
    }

    #[test]
    fn receiver_is_unset_until_a_target_is_picked() {
        let roster = roster();
        let intervention = named("Intervention");
        assert_eq!(
            cooldown_receiver(&cast(intervention, "s2", &[]), intervention, &roster),
            Receiver::Unset
        );
    }

    #[test]
    fn exactly_four_library_types_are_modifier_casts() {
        let mut ids: Vec<&str> = mit_library()
            .iter()
            .filter(|t| is_modifier_cast(t))
            .map(|t| t.id.as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            [
                "sch.deployment_tactics",
                "sch.emergency_tactics",
                "sch.recitation",
                "sge.zoe"
            ]
        );
    }

    #[test]
    fn tank_buster_ids_list_only_the_busters() {
        let plain = BossAbilityType {
            id: "p".into(),
            name: "Plain".into(),
            base_damage: 0.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            description: None,
            tank_buster: None,
            alias: None,
            multi_hit: None,
        };
        let buster = BossAbilityType {
            id: "b".into(),
            tank_buster: Some(TankBuster::DEFAULT),
            ..plain.clone()
        };
        assert_eq!(
            tank_buster_type_ids(&[buster, plain]),
            HashSet::from(["b".to_string()])
        );
    }

    /// Every non-gated library type of each job that the group mitigation filter keeps,
    /// as the group mitigation filter defines them (Tank LB1 and LB2 start hidden in
    /// the lanes and are left out here).
    #[test]
    fn group_mitigation_set_per_job_matches_the_reference_lists() {
        let expected: &[(Job, &[&str])] = &[
            (
                Job::PLD,
                &["Reprisal", "Divine Veil", "Passage of Arms", "Tank LB3"],
            ),
            (
                Job::WAR,
                &["Nascent Flash", "Reprisal", "Shake It Off", "Tank LB3"],
            ),
            (
                Job::DRK,
                &[
                    "The Blackest Night",
                    "Oblation",
                    "Reprisal",
                    "Dark Missionary",
                    "Tank LB3",
                ],
            ),
            (
                Job::GNB,
                &[
                    "Heart of Corundum",
                    "Reprisal",
                    "Heart of Light",
                    "Tank LB3",
                ],
            ),
            (
                Job::WHM,
                &[
                    "Plenary Indulgence",
                    "Temperance",
                    "Liturgy of the Bell",
                    "Asylum",
                ],
            ),
            (
                Job::SCH,
                &[
                    "Concitation",
                    "Adloquium",
                    "Sacred Soil",
                    "Fey Illumination",
                    "Summon Seraph",
                    "Expedient",
                    "Seraphism",
                    "Protraction",
                    "Recitation",
                    "Deployment Tactics",
                ],
            ),
            (
                Job::AST,
                &[
                    "Helios Conjunction",
                    "Aspected Benefic",
                    "Celestial Opposition",
                    "Collective Unconscious",
                    "Neutral Sect",
                    "Macrocosmos",
                ],
            ),
            (
                Job::SGE,
                &[
                    "Eukrasian Prognosis II",
                    "Eukrasian Diagnosis",
                    "Physis II",
                    "Kerachole",
                    "Holos",
                    "Panhaima",
                    "Philosophia",
                    "Zoe",
                ],
            ),
            (Job::MNK, &["Feint", "Riddle of Earth", "Mantra"]),
            (Job::DRG, &["Feint"]),
            (Job::NIN, &["Feint", "Shade Shift"]),
            (Job::SAM, &["Feint"]),
            (Job::RPR, &["Feint"]),
            (Job::VPR, &["Feint"]),
            (Job::BRD, &["Troubadour", "Nature's Minne"]),
            (Job::MCH, &["Tactician", "Dismantle"]),
            (Job::DNC, &["Shield Samba", "Improvisation"]),
            (Job::BLM, &["Addle"]),
            (Job::SMN, &["Addle"]),
            (Job::RDM, &["Addle", "Magick Barrier"]),
            (Job::PCT, &["Addle", "Tempera Coat"]),
        ];
        for (job, names) in expected {
            let mut got: Vec<&str> = mit_library()
                .iter()
                .filter(|t| {
                    t.job == *job
                        && t.gated_by.is_none()
                        && is_group_mitigation(t)
                        && !t.name.starts_with("Tank LB1")
                        && !t.name.starts_with("Tank LB2")
                })
                .map(|t| t.name.as_str())
                .collect();
            let mut want = names.to_vec();
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want, "{job:?}");
        }
    }

    fn at(mut inst: MitigationInstance, t: f64) -> MitigationInstance {
        inst.effect_time = t;
        inst
    }

    fn roster_with(jobs: &[Job]) -> crate::domain::types::Roster {
        use crate::domain::types::JobOrUnset;
        let mut all = [JobOrUnset::Unset; 8];
        for (slot, job) in all.iter_mut().zip(jobs) {
            *slot = (*job).into();
        }
        crate::domain::test_support::roster_of(all)
    }

    #[test]
    fn a_tank_cooldown_shows_only_when_cast_on_a_healer_or_dps() {
        let roster = roster_with(&[Job::DRK, Job::WAR, Job::WHM, Job::VPR]);
        let tbn = named("The Blackest Night");
        for (targets, hidden) in [
            (vec!["s0"], true),
            (vec!["s1"], true),
            (vec!["s2"], false),
            (vec!["s3"], false),
            (vec![], false),
        ] {
            let m = cast(tbn, "s0", &targets);
            assert_eq!(
                non_group_mit_ids(&roster, std::slice::from_ref(&m)).contains(&m.id),
                hidden,
                "{targets:?}"
            );
        }
    }

    #[test]
    fn a_healer_single_target_cast_still_hides_only_on_the_caster() {
        let roster = roster_with(&[Job::DRK, Job::SCH]);
        let adloquium = named("Adloquium");
        let on_self = cast(adloquium, "s1", &["s1"]);
        let on_tank = MitigationInstance {
            id: "tank".into(),
            ..cast(adloquium, "s1", &["s0"])
        };
        let hidden = non_group_mit_ids(&roster, &[on_self.clone(), on_tank]);
        assert_eq!(hidden, HashSet::from([on_self.id]));
    }

    #[test]
    fn helios_and_benefic_show_only_under_neutral_sect() {
        let roster = roster_with(&[Job::AST]);
        let sect = at(cast(named("Neutral Sect"), "s0", &[]), 10.0);
        for name in ["Helios Conjunction", "Aspected Benefic"] {
            let ty = named(name);
            let inside = MitigationInstance {
                id: "in".into(),
                ..at(cast(ty, "s0", &[]), 15.0)
            };
            let before = MitigationInstance {
                id: "before".into(),
                ..at(cast(ty, "s0", &[]), 5.0)
            };
            let after = MitigationInstance {
                id: "after".into(),
                ..at(
                    cast(ty, "s0", &[]),
                    10.0 + named("Neutral Sect").duration_seconds,
                )
            };
            let hidden = non_group_mit_ids(&roster, &[sect.clone(), inside, before, after]);
            assert_eq!(
                hidden,
                HashSet::from(["before".to_string(), "after".to_string()]),
                "{name}"
            );
        }
    }

    #[test]
    fn helios_stays_hidden_under_another_stars_neutral_sect() {
        let roster = roster_with(&[Job::AST, Job::AST]);
        let sect = at(cast(named("Neutral Sect"), "s1", &[]), 10.0);
        let helios = at(cast(named("Helios Conjunction"), "s0", &[]), 15.0);
        assert!(non_group_mit_ids(&roster, &[sect, helios.clone()]).contains(&helios.id));
    }

    #[test]
    fn tempera_coat_shows_only_when_grassa_spread_it() {
        let roster = roster_with(&[Job::PCT]);
        let coat = cast(named("Tempera Coat"), "s0", &[]);
        let grassa = MitigationInstance {
            id: "grassa".into(),
            parent_instance_id: Some(coat.id.clone()),
            ..at(cast(named("Tempera Grassa"), "s0", &[]), 3.0)
        };
        assert!(non_group_mit_ids(&roster, std::slice::from_ref(&coat)).contains(&coat.id));
        assert!(non_group_mit_ids(&roster, &[coat, grassa]).is_empty());
    }

    fn resolved(
        roster: &crate::domain::types::Roster,
        mits: &[MitigationInstance],
    ) -> CastResolution {
        crate::domain::evaluate_timeline::resolve_mits(mits, roster, &|id| get_mit_by_id(id))
            .resolution
    }

    #[test]
    fn deployment_tactics_is_a_badge_on_the_adloquium_it_took_over() {
        let roster = roster_with(&[Job::SCH, Job::WAR]);
        let adloquium = at(cast(named("Adloquium"), "s0", &["s1"]), 10.0);
        let deploy = MitigationInstance {
            id: "deploy".into(),
            ..at(cast(named("Deployment Tactics"), "s0", &["s1"]), 14.0)
        };
        let mits = [adloquium.clone(), deploy.clone()];
        let resolution = resolved(&roster, &mits);
        assert_eq!(
            modifier_show(&deploy, ty("sch.deployment_tactics"), &resolution, &mits),
            Some(ModifierShow::Badge(&adloquium.id))
        );
    }

    #[test]
    fn deployment_tactics_without_a_shield_to_take_stays_a_chip() {
        let roster = roster_with(&[Job::SCH, Job::WAR, Job::WHM]);
        let deploy_type = ty("sch.deployment_tactics");
        let adloquium = at(cast(named("Adloquium"), "s0", &["s2"]), 10.0);
        let late = MitigationInstance {
            id: "late".into(),
            ..at(cast(deploy_type, "s0", &["s1"]), 14.0)
        };
        let expired = MitigationInstance {
            id: "expired".into(),
            ..at(cast(deploy_type, "s0", &["s2"]), 60.0)
        };
        let mits = [adloquium, late.clone(), expired.clone()];
        let resolution = resolved(&roster, &mits);
        for deploy in [&late, &expired] {
            assert_eq!(modifier_show(deploy, deploy_type, &resolution, &mits), None);
        }
    }

    #[test]
    fn recitation_and_deployment_tactics_both_badge_one_adloquium() {
        let roster = roster_with(&[Job::SCH, Job::WAR]);
        let recitation = at(cast(named("Recitation"), "s0", &[]), 5.0);
        let adloquium = at(cast(named("Adloquium"), "s0", &["s1"]), 10.0);
        let deploy = MitigationInstance {
            id: "deploy".into(),
            ..at(cast(named("Deployment Tactics"), "s0", &["s1"]), 14.0)
        };
        let mits = [recitation.clone(), adloquium.clone(), deploy.clone()];
        let resolution = resolved(&roster, &mits);
        assert_eq!(
            modifier_show(&recitation, ty("sch.recitation"), &resolution, &mits),
            Some(ModifierShow::Badge(&adloquium.id))
        );
        assert_eq!(
            modifier_show(&deploy, ty("sch.deployment_tactics"), &resolution, &mits),
            Some(ModifierShow::Badge(&adloquium.id))
        );
        // A plain Adloquium carries nothing.
        assert_eq!(
            modifier_show(&adloquium, ty("sch.adloquium"), &resolution, &mits),
            None
        );
    }
}
