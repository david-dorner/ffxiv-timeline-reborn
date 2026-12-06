//! Pure reconciliation of a job's Mit lane
//! layout against the live mit library. Single source of truth for resolving a
//! job's Sub-lane rows (order + visibility), consumed by the canvas
//! ([`ordered_visible_mits`]) and the Mitigation Layout modal
//! ([`resolve_job_mit_lanes`], which needs hidden rows too to show their toggles).
//!
//! Gauge sub-lanes are not part of the order. They always sit at the top of the
//! slot's lane, in the order of the job's gauge table, whatever the stored layout
//! says: the layout keeps only whether each one is hidden, as an entry whose id is
//! `gauge:<resource id>` (see [`GAUGE_LAYOUT_PREFIX`]), and an entry's position
//! among the others means nothing. [`resolve_job_layout`] returns both lists.
//!
//! The library lookup happens at the seam: callers pass the job's non-gated library
//! types in (`get_mits_for_job(job)` filtered to `gated_by.is_none()`, see
//! [`non_gated_mits_for_job`]); this module never imports the library, so its tests
//! need no real library.

use std::collections::{HashMap, HashSet};

use crate::data::mit_library::get_mits_for_job;
use crate::domain::types::{Job, JobOrUnset, MitigationType};
use crate::logic::gauge_sub_lane::{gauge_lanes_for_job, GaugeLaneDef, GAUGE_LAYOUT_PREFIX};
use crate::prefs::mit_lane_layout::{MitLaneEntry, MitLaneLayout};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedMitLane<'a> {
    pub ty: &'a MitigationType,
    pub hidden: bool,
}

/// Full ordered row list for a job's non-gated mit types, reconciled against the
/// live library. `base_types` = the job's non-gated library types in library order.
///   1. stored entries first, in saved order, skipping ids no longer in `base_types`
///      (drop-stale: a removed/renamed type, or one that became gated -- gated types
///      are filtered out upstream, so they simply fall out here);
///   2. then every base type not listed, in library order, placed directly after
///      the nearest library predecessor that is already in the result (stored, or
///      placed before it), or at the top when it has none; hidden only when the
///      entry is `default_hidden`.
///
/// `stored == None` (untouched job) => pure library order, each row visible unless
/// it is `default_hidden`.
pub fn resolve_job_mit_lanes<'a>(
    base_types: &[&'a MitigationType],
    stored: Option<&[MitLaneEntry]>,
) -> Vec<ResolvedMitLane<'a>> {
    let by_id: HashMap<&str, &'a MitigationType> =
        base_types.iter().map(|t| (t.id.as_str(), *t)).collect();
    let mut rows: Vec<ResolvedMitLane<'a>> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    if let Some(stored) = stored {
        for entry in stored {
            let Some(ty) = by_id.get(entry.type_id.as_str()) else {
                continue; // drop-stale
            };
            if seen.contains(entry.type_id.as_str()) {
                continue; // dedupe
            }
            rows.push(ResolvedMitLane {
                ty,
                hidden: entry.hidden,
            });
            seen.insert(ty.id.as_str());
        }
    }
    for (i, ty) in base_types.iter().enumerate() {
        if seen.contains(ty.id.as_str()) {
            continue;
        }
        let after = base_types[..i]
            .iter()
            .rev()
            .find_map(|prev| rows.iter().position(|r| r.ty.id == prev.id));
        rows.insert(
            after.map_or(0, |at| at + 1),
            ResolvedMitLane {
                ty,
                hidden: ty.default_hidden,
            },
        );
        seen.insert(ty.id.as_str());
    }
    rows
}

/// The gauges that start hidden: the Lily and Blood Lily of the White Mage and the
/// Faerie Gauge of the Scholar. Their spells stay in the lane list, and the layout
/// dialog shows the gauge again.
pub const GAUGES_HIDDEN_BY_DEFAULT: [&str; 3] = [
    "gauge:whm.lily",
    "gauge:whm.blood_lily",
    "gauge:sch.faerie_gauge",
];

/// One gauge sub-lane of a job with its stored visibility.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedGaugeLane {
    pub lane: GaugeLaneDef,
    pub hidden: bool,
}

/// A job's whole layout: the gauge sub-lanes (always above, table order) and the
/// mit sub-lanes in their stored order.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedJobLayout<'a> {
    pub gauges: Vec<ResolvedGaugeLane>,
    pub mits: Vec<ResolvedMitLane<'a>>,
}

/// Whether a stored entry id names a gauge rather than a mit type.
pub fn is_gauge_entry(type_id: &str) -> bool {
    type_id.starts_with(GAUGE_LAYOUT_PREFIX)
}

/// The job's gauge lanes with the stored hidden flags. Always in the order of
/// `lanes`; a stored entry's position is ignored, the first entry for a gauge wins,
/// entries for gauges the job does not have are dropped, and a gauge without an
/// entry is visible unless it is one of [`GAUGES_HIDDEN_BY_DEFAULT`].
pub fn resolve_job_gauge_lanes(
    lanes: &[GaugeLaneDef],
    stored: Option<&[MitLaneEntry]>,
) -> Vec<ResolvedGaugeLane> {
    lanes
        .iter()
        .map(|lane| ResolvedGaugeLane {
            hidden: stored
                .and_then(|entries| entries.iter().find(|e| e.type_id == lane.layout_id))
                .map_or(
                    GAUGES_HIDDEN_BY_DEFAULT.contains(&lane.layout_id.as_str()),
                    |e| e.hidden,
                ),
            lane: lane.clone(),
        })
        .collect()
}

/// Both lists of a job's layout.
pub fn resolve_job_layout<'a>(
    gauge_lanes: &[GaugeLaneDef],
    base_types: &[&'a MitigationType],
    stored: Option<&[MitLaneEntry]>,
) -> ResolvedJobLayout<'a> {
    ResolvedJobLayout {
        gauges: resolve_job_gauge_lanes(gauge_lanes, stored),
        mits: resolve_job_mit_lanes(base_types, stored),
    }
}

/// The layout as one stored entry list: the gauges first, then the mit types in
/// order. This is the shape the Mit lane layout stores and its dialog edits.
pub fn layout_entries(layout: &ResolvedJobLayout<'_>) -> Vec<MitLaneEntry> {
    layout
        .gauges
        .iter()
        .map(|g| MitLaneEntry {
            type_id: g.lane.layout_id.clone(),
            hidden: g.hidden,
        })
        .chain(layout.mits.iter().map(|m| MitLaneEntry {
            type_id: m.ty.id.clone(),
            hidden: m.hidden,
        }))
        .collect()
}

/// A job's layout with nothing stored, as one entry list ([`layout_entries`]): the
/// gauges (each visible unless [`GAUGES_HIDDEN_BY_DEFAULT`] lists it), then the
/// library order with each type's default visibility.
pub fn default_layout_entries(job: Job) -> Vec<MitLaneEntry> {
    layout_entries(&resolve_job_layout(
        &gauge_lanes_for_job(job),
        &non_gated_mits_for_job(job),
        None,
    ))
}

/// Canvas convenience: the visible types in order. Replaces the bare
/// `get_mits_for_job(job).filter(gated_by == None)` call sites.
pub fn ordered_visible_mits<'a>(
    base_types: &[&'a MitigationType],
    stored: Option<&[MitLaneEntry]>,
) -> Vec<&'a MitigationType> {
    resolve_job_mit_lanes(base_types, stored)
        .into_iter()
        .filter(|r| !r.hidden)
        .map(|r| r.ty)
        .collect()
}

/// The job's non-gated library types in library order -- the base set the layout
/// reorders/filters over (`get_mits_for_job(job)` filtered to `gated_by.is_none()`).
/// Gated children render on their parent's bar and never get their own sub-lane.
pub fn non_gated_mits_for_job(job: Job) -> Vec<&'static MitigationType> {
    get_mits_for_job(job)
        .into_iter()
        .filter(|mt| mt.gated_by.is_none())
        .collect()
}

/// The sub-lane mit types shown for a
/// slot -- empty for an `unset` slot, otherwise [`ordered_visible_mits`] over the
/// job's non-gated library types and that job's entry in the Mit lane layout pref.
pub fn ordered_slot_mits(job: JobOrUnset, layout: &MitLaneLayout) -> Vec<&'static MitigationType> {
    match job {
        JobOrUnset::Unset => Vec::new(),
        JobOrUnset::Job(j) => ordered_visible_mits(
            &non_gated_mits_for_job(j),
            layout.get(&j).map(Vec::as_slice),
        ),
    }
}

/// The visible gauge sub-lanes shown for a slot, in table order -- empty for an
/// `unset` slot or a job without gauges.
pub fn ordered_slot_gauges(job: JobOrUnset, layout: &MitLaneLayout) -> Vec<GaugeLaneDef> {
    match job {
        JobOrUnset::Unset => Vec::new(),
        JobOrUnset::Job(j) => {
            resolve_job_gauge_lanes(&gauge_lanes_for_job(j), layout.get(&j).map(Vec::as_slice))
                .into_iter()
                .filter(|g| !g.hidden)
                .map(|g| g.lane)
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Minimal library type -- the helper only reads `.id`.
    fn mt(id: &str) -> MitigationType {
        MitigationType {
            id: id.to_string(),
            name: id.to_string(),
            wiki_url: String::new(),
            ..MitigationType::base()
        }
    }

    fn hidden_by_default(id: &str) -> MitigationType {
        MitigationType {
            default_hidden: true,
            ..mt(id)
        }
    }

    fn entry(id: &str, hidden: bool) -> MitLaneEntry {
        MitLaneEntry {
            type_id: id.to_string(),
            hidden,
        }
    }

    fn ids(rows: &[ResolvedMitLane<'_>]) -> Vec<String> {
        rows.iter().map(|r| r.ty.id.clone()).collect()
    }

    fn base_fixture() -> Vec<MitigationType> {
        vec![mt("a"), mt("b"), mt("c")]
    }

    fn refs(v: &[MitigationType]) -> Vec<&MitigationType> {
        v.iter().collect()
    }

    // ─── resolve_job_mit_lanes ──────────────────────────────────────────────

    #[test]
    fn untouched_job_stored_undefined_library_order_all_visible() {
        let base = base_fixture();
        let rows = resolve_job_mit_lanes(&refs(&base), None);
        assert_eq!(ids(&rows), vec!["a", "b", "c"]);
        assert!(rows.iter().all(|r| !r.hidden));
    }

    #[test]
    fn respects_a_stored_reorder() {
        let base = base_fixture();
        let stored = vec![entry("c", false), entry("a", false), entry("b", false)];
        assert_eq!(
            ids(&resolve_job_mit_lanes(&refs(&base), Some(&stored))),
            vec!["c", "a", "b"]
        );
    }

    #[test]
    fn preserves_the_stored_hidden_flag() {
        let base = base_fixture();
        let stored = vec![entry("a", true), entry("b", false), entry("c", true)];
        let hidden: Vec<bool> = resolve_job_mit_lanes(&refs(&base), Some(&stored))
            .iter()
            .map(|r| r.hidden)
            .collect();
        assert_eq!(hidden, vec![true, false, true]);
    }

    #[test]
    fn drops_a_stored_id_no_longer_in_the_library_removed_renamed_now_gated() {
        let base = base_fixture();
        let stored = vec![entry("a", false), entry("gone", true), entry("b", false)];
        assert_eq!(
            ids(&resolve_job_mit_lanes(&refs(&base), Some(&stored))),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn places_a_library_added_type_after_its_library_predecessor_visible_configured_before_add() {
        let base = base_fixture();
        let stored = vec![entry("b", false), entry("a", true)];
        let rows = resolve_job_mit_lanes(&refs(&base), Some(&stored));
        assert_eq!(ids(&rows), vec!["b", "c", "a"]);
        assert_eq!(
            rows.iter().find(|r| r.ty.id == "c").map(|r| r.hidden),
            Some(false)
        );
    }

    #[test]
    fn dedupes_a_stored_id_that_appears_twice() {
        let base = base_fixture();
        let stored = vec![entry("a", false), entry("a", true)];
        assert_eq!(
            ids(&resolve_job_mit_lanes(&refs(&base), Some(&stored))),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn untouched_job_takes_each_types_default_visibility() {
        let base = vec![mt("a"), hidden_by_default("b"), mt("c")];
        let rows = resolve_job_mit_lanes(&refs(&base), None);
        assert_eq!(ids(&rows), vec!["a", "b", "c"]);
        let hidden: Vec<bool> = rows.iter().map(|r| r.hidden).collect();
        assert_eq!(hidden, vec![false, true, false]);
    }

    #[test]
    fn a_type_added_after_the_layout_was_stored_is_placed_with_its_default_visibility() {
        let base = vec![mt("a"), hidden_by_default("b"), mt("c")];
        let stored = vec![entry("a", false)];
        let hidden: Vec<(String, bool)> = resolve_job_mit_lanes(&refs(&base), Some(&stored))
            .iter()
            .map(|r| (r.ty.id.clone(), r.hidden))
            .collect();
        assert_eq!(
            hidden,
            vec![
                ("a".to_string(), false),
                ("b".to_string(), true),
                ("c".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_stored_entry_overrides_the_default_in_both_directions() {
        let base = vec![mt("a"), hidden_by_default("b")];
        let stored = vec![entry("a", true), entry("b", false)];
        let hidden: Vec<bool> = resolve_job_mit_lanes(&refs(&base), Some(&stored))
            .iter()
            .map(|r| r.hidden)
            .collect();
        assert_eq!(hidden, vec![true, false]);
    }

    #[test]
    fn default_hidden_types_are_left_off_the_visible_list_of_an_untouched_job() {
        let base = vec![mt("a"), hidden_by_default("b"), mt("c")];
        let ids: Vec<&str> = ordered_visible_mits(&refs(&base), None)
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(ids, vec!["a", "c"]);
    }

    // ─── placement of types the stored layout lacks ─────────────────────────

    #[test]
    fn a_missing_type_without_a_library_predecessor_goes_to_the_top() {
        let base = base_fixture();
        let stored = vec![entry("b", false), entry("c", true)];
        assert_eq!(
            ids(&resolve_job_mit_lanes(&refs(&base), Some(&stored))),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn missing_types_follow_the_nearest_library_predecessor_already_placed() {
        // `b` and `c` are both new: `b` goes after `a`, then `c` after `b`.
        let base = vec![mt("a"), mt("b"), mt("c"), mt("d")];
        let stored = vec![entry("d", false), entry("a", false)];
        assert_eq!(
            ids(&resolve_job_mit_lanes(&refs(&base), Some(&stored))),
            vec!["d", "a", "b", "c"]
        );
    }

    fn lanes_of(job: Job, stored: Option<&[MitLaneEntry]>) -> Vec<(String, bool)> {
        resolve_job_mit_lanes(&non_gated_mits_for_job(job), stored)
            .iter()
            .map(|r| (r.ty.id.clone(), r.hidden))
            .collect()
    }

    fn visible_ids(lanes: &[(String, bool)]) -> Vec<&str> {
        lanes
            .iter()
            .filter(|(_, hidden)| !hidden)
            .map(|(id, _)| id.as_str())
            .collect()
    }

    #[test]
    fn an_old_astrologian_layout_gets_the_new_types_beside_their_neighbours() {
        let stored = vec![
            entry("ast.collective_unconscious", false),
            entry("ast.exaltation", false),
            entry("ast.macrocosmos", false),
            entry("ast.neutral_sect", false),
        ];
        let lanes = lanes_of(Job::AST, Some(&stored));
        let order: Vec<&str> = lanes.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            order,
            [
                "ast.draw",
                "ast.the_spire",
                "ast.the_arrow",
                "ast.the_bole",
                "ast.the_ewer",
                "ast.helios_conjunction",
                "ast.aspected_benefic",
                "ast.celestial_opposition",
                "ast.collective_unconscious",
                "ast.earthly_star",
                "ast.exaltation",
                "ast.celestial_intersection",
                "ast.essential_dignity",
                "ast.helios",
                "ast.macrocosmos",
                "ast.horoscope",
                "ast.neutral_sect",
            ]
        );
        let hidden: Vec<&str> = lanes
            .iter()
            .filter(|(_, hidden)| *hidden)
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(hidden, ["ast.the_ewer", "ast.helios"]);
    }

    #[test]
    fn a_layout_that_lists_every_astrologian_type_keeps_its_stored_order() {
        // What the owner's saved layout looks like: every type, old order. The
        // placement rule only places types the layout lacks, so it stays.
        let mut stored: Vec<MitLaneEntry> = non_gated_mits_for_job(Job::AST)
            .iter()
            .map(|t| entry(&t.id, t.default_hidden))
            .collect();
        stored.reverse();
        let lanes = lanes_of(Job::AST, Some(&stored));
        let order: Vec<&str> = lanes.iter().map(|(id, _)| id.as_str()).collect();
        let want: Vec<&str> = stored.iter().map(|e| e.type_id.as_str()).collect();
        assert_eq!(order, want);
    }

    #[test]
    fn an_empty_stored_layout_gives_the_library_order_of_the_reordered_jobs() {
        // What Reset leaves behind for a job.
        let empty: Vec<MitLaneEntry> = Vec::new();
        let order = |job: Job| -> Vec<String> {
            ordered_visible_mits(&non_gated_mits_for_job(job), Some(&empty))
                .iter()
                .map(|t| t.id.clone())
                .collect()
        };
        assert_eq!(
            order(Job::AST)[..6],
            [
                "ast.draw",
                "ast.the_spire",
                "ast.the_arrow",
                "ast.the_bole",
                "ast.helios_conjunction",
                "ast.aspected_benefic"
            ]
        );
        for job in [Job::AST, Job::SCH, Job::WHM, Job::SGE, Job::MCH] {
            assert_eq!(
                order(job),
                visible_ids(&lanes_of(job, None)),
                "{job:?} with nothing stored"
            );
        }
        assert_eq!(order(Job::MCH), ["mch.tactician", "mch.dismantle"]);
    }

    #[test]
    fn the_default_lane_order_of_every_job() {
        let want: [(Job, &[&str]); 21] = [
            (
                Job::PLD,
                &[
                    "pld.rampart",
                    "pld.guardian",
                    "pld.bulwark",
                    "pld.holy_sheltron",
                    "pld.intervention",
                    "pld.reprisal",
                    "pld.divine_veil",
                    "pld.passage_of_arms",
                    "pld.hallowed_ground",
                    "pld.limit_break_3",
                    "pld.limit_break_2",
                    "pld.limit_break_1",
                ],
            ),
            (
                Job::WAR,
                &[
                    "war.rampart",
                    "war.damnation",
                    "war.thrill_of_battle",
                    "war.equilibrium",
                    "war.bloodwhetting",
                    "war.nascent_flash",
                    "war.reprisal",
                    "war.shake_it_off",
                    "war.holmgang",
                    "war.limit_break_1",
                    "war.limit_break_2",
                    "war.limit_break_3",
                ],
            ),
            (
                Job::DRK,
                &[
                    "drk.rampart",
                    "drk.shadowed_vigil",
                    "drk.dark_mind",
                    "drk.the_blackest_night",
                    "drk.oblation",
                    "drk.reprisal",
                    "drk.dark_missionary",
                    "drk.living_dead",
                    "drk.limit_break_3",
                    "drk.limit_break_2",
                    "drk.limit_break_1",
                ],
            ),
            (
                Job::GNB,
                &[
                    "gnb.rampart",
                    "gnb.great_nebula",
                    "gnb.camouflage",
                    "gnb.heart_of_corundum",
                    "gnb.aurora",
                    "gnb.reprisal",
                    "gnb.heart_of_light",
                    "gnb.superbolide",
                    "gnb.limit_break_1",
                    "gnb.limit_break_2",
                    "gnb.limit_break_3",
                ],
            ),
            (
                Job::WHM,
                &[
                    "whm.afflatus_rapture",
                    "whm.afflatus_solace",
                    "whm.afflatus_misery",
                    "whm.aquaveil",
                    "whm.divine_benison",
                    "whm.plenary_indulgence",
                    "whm.temperance",
                    "whm.liturgy_of_the_bell",
                    "whm.asylum",
                    "whm.assize",
                    "whm.tetragrammaton",
                    "whm.benediction",
                ],
            ),
            (
                Job::SCH,
                &[
                    "sch.energy_drain",
                    "sch.aetherflow_action",
                    "sch.dissipation",
                    "sch.concitation",
                    "sch.adloquium",
                    "sch.sacred_soil",
                    "sch.indomitability",
                    "sch.lustrate",
                    "sch.excogitation",
                    "sch.whispering_dawn",
                    "sch.fey_illumination",
                    "sch.fey_blessing",
                    "sch.fey_union",
                    "sch.summon_seraph",
                    "sch.expedient",
                    "sch.seraphism",
                    "sch.protraction",
                    "sch.recitation",
                    "sch.deployment_tactics",
                    "sch.emergency_tactics",
                ],
            ),
            (
                Job::AST,
                &[
                    "ast.draw",
                    "ast.the_spire",
                    "ast.the_arrow",
                    "ast.the_bole",
                    "ast.the_ewer",
                    "ast.helios_conjunction",
                    "ast.aspected_benefic",
                    "ast.celestial_opposition",
                    "ast.collective_unconscious",
                    "ast.earthly_star",
                    "ast.neutral_sect",
                    "ast.macrocosmos",
                    "ast.horoscope",
                    "ast.exaltation",
                    "ast.celestial_intersection",
                    "ast.essential_dignity",
                    "ast.helios",
                ],
            ),
            (
                Job::SGE,
                &[
                    "sge.rhizomata",
                    "sge.eukrasian_prognosis_ii",
                    "sge.eukrasian_diagnosis",
                    "sge.pepsis",
                    "sge.physis_ii",
                    "sge.kerachole",
                    "sge.holos",
                    "sge.panhaima",
                    "sge.haima",
                    "sge.philosophia",
                    "sge.zoe",
                    "sge.pneuma",
                    "sge.ixochole",
                    "sge.taurochole",
                    "sge.krasis",
                    "sge.druochole",
                ],
            ),
            (
                Job::MNK,
                &["mnk.feint", "mnk.riddle_of_earth", "mnk.mantra"],
            ),
            (Job::DRG, &["drg.feint"]),
            (Job::VPR, &["vpr.feint"]),
            (Job::NIN, &["nin.feint", "nin.shade_shift"]),
            (Job::SAM, &["sam.feint", "sam.third_eye"]),
            (Job::RPR, &["rpr.feint", "rpr.arcane_crest"]),
            (Job::BRD, &["brd.troubadour", "brd.natures_minne"]),
            (Job::MCH, &["mch.tactician", "mch.dismantle"]),
            (Job::DNC, &["dnc.shield_samba", "dnc.improvisation"]),
            (Job::BLM, &["blm.addle", "blm.manaward"]),
            (Job::SMN, &["smn.addle", "smn.radiant_aegis"]),
            (Job::RDM, &["rdm.addle", "rdm.magick_barrier"]),
            (Job::PCT, &["pct.addle", "pct.tempera_coat"]),
        ];
        assert_eq!(want.len(), Job::ALL.len());
        for (job, ids) in want {
            let got: Vec<String> = non_gated_mits_for_job(job)
                .iter()
                .map(|t| t.id.clone())
                .collect();
            assert_eq!(got, ids, "{job:?}");
        }
    }

    // ─── ordered_visible_mits ───────────────────────────────────────────────

    #[test]
    fn returns_visible_types_in_order_dropping_hidden_ones() {
        let base = base_fixture();
        let stored = vec![entry("c", false), entry("a", true), entry("b", false)];
        let ids: Vec<&str> = ordered_visible_mits(&refs(&base), Some(&stored))
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(ids, vec!["c", "b"]);
    }

    #[test]
    fn an_all_hidden_job_yields_an_empty_list() {
        let base = base_fixture();
        let stored = vec![entry("a", true), entry("b", true), entry("c", true)];
        assert!(ordered_visible_mits(&refs(&base), Some(&stored)).is_empty());
    }

    #[test]
    fn untouched_job_all_library_types_visible_in_order() {
        let base = base_fixture();
        let ids: Vec<&str> = ordered_visible_mits(&refs(&base), None)
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
    }

    // ─── seam helpers ────────────────────────────────────────────────────────

    #[test]
    fn ordered_slot_mits_is_empty_for_unset_and_excludes_gated_children() {
        let layout = MitLaneLayout::new();
        assert!(ordered_slot_mits(JobOrUnset::Unset, &layout).is_empty());
        let pct = ordered_slot_mits(Job::PCT.into(), &layout);
        assert!(!pct.is_empty());
        assert!(pct.iter().all(|t| t.gated_by.is_none()));
        assert!(pct.iter().any(|t| t.id == "pct.tempera_coat"));
        assert!(!pct.iter().any(|t| t.id == "pct.tempera_grassa"));
    }

    #[test]
    fn ordered_slot_mits_applies_the_stored_layout_for_that_job_only() {
        let first = non_gated_mits_for_job(Job::PLD);
        let mut layout = MitLaneLayout::new();
        layout.insert(Job::PLD, vec![entry(&first[0].id, true)]);
        let pld = ordered_slot_mits(Job::PLD.into(), &layout);
        let shown_by_default = |types: &[&MitigationType]| {
            types
                .iter()
                .filter(|t| !t.default_hidden && t.id != first[0].id)
                .count()
        };
        assert_eq!(pld.len(), shown_by_default(&first));
        assert!(!pld.iter().any(|t| t.id == first[0].id));
        let war = ordered_slot_mits(Job::WAR.into(), &layout);
        let war_types = non_gated_mits_for_job(Job::WAR);
        assert_eq!(war.len(), shown_by_default(&war_types));
    }

    // ─── gauge sub-lanes ────────────────────────────────────────────────────

    fn lane(id: &str) -> GaugeLaneDef {
        GaugeLaneDef {
            layout_id: format!("gauge:{id}"),
            name: id.to_string(),
            kind: crate::logic::gauge_sub_lane::GaugeKind::Number { max: 100 },
            resources: vec![id.to_string()],
            resource_names: vec![id.to_string()],
            letters: Vec::new(),
            icon: String::new(),
            tone: crate::domain::types::GaugeTone::Default,
            icons: Vec::new(),
            card_draws: Vec::new(),
        }
    }

    fn lane_ids(rows: &[ResolvedGaugeLane]) -> Vec<&str> {
        rows.iter().map(|r| r.lane.layout_id.as_str()).collect()
    }

    #[test]
    fn a_stored_layout_without_gauge_entries_shows_every_gauge_on_top() {
        let lanes = [lane("one"), lane("two")];
        let stored = vec![entry("b", false), entry("a", true)];
        let rows = resolve_job_gauge_lanes(&lanes, Some(&stored));
        assert_eq!(lane_ids(&rows), vec!["gauge:one", "gauge:two"]);
        assert!(rows.iter().all(|r| !r.hidden));
        let none = resolve_job_gauge_lanes(&lanes, None);
        assert!(none.iter().all(|r| !r.hidden));
    }

    #[test]
    fn a_gauge_entry_keeps_only_its_hidden_flag_and_its_position_means_nothing() {
        let lanes = [lane("one"), lane("two")];
        // Stored in the opposite order, in the middle of the types.
        let stored = vec![
            entry("a", false),
            entry("gauge:two", true),
            entry("b", false),
            entry("gauge:one", false),
        ];
        let rows = resolve_job_gauge_lanes(&lanes, Some(&stored));
        assert_eq!(lane_ids(&rows), vec!["gauge:one", "gauge:two"]);
        assert_eq!(
            rows.iter().map(|r| r.hidden).collect::<Vec<_>>(),
            vec![false, true]
        );
    }

    #[test]
    fn the_first_entry_of_a_gauge_wins_and_unknown_gauge_entries_are_dropped() {
        let lanes = [lane("one")];
        let stored = vec![
            entry("gauge:one", true),
            entry("gauge:one", false),
            entry("gauge:nothing", true),
        ];
        let rows = resolve_job_gauge_lanes(&lanes, Some(&stored));
        assert_eq!(lane_ids(&rows), vec!["gauge:one"]);
        assert!(rows[0].hidden);
    }

    #[test]
    fn gauge_entries_are_not_types_and_do_not_disturb_the_mit_order() {
        let base = base_fixture();
        let stored = vec![
            entry("gauge:one", true),
            entry("c", false),
            entry("a", true),
            entry("b", false),
        ];
        let layout = resolve_job_layout(&[lane("one")], &refs(&base), Some(&stored));
        assert_eq!(ids(&layout.mits), vec!["c", "a", "b"]);
        assert_eq!(lane_ids(&layout.gauges), vec!["gauge:one"]);
        assert!(layout.gauges[0].hidden);
        assert!(is_gauge_entry("gauge:one") && !is_gauge_entry("a"));
    }

    #[test]
    fn the_entry_list_puts_the_gauges_first_and_round_trips_through_the_resolver() {
        let base = vec![mt("a"), hidden_by_default("b")];
        let stored = vec![
            entry("gauge:one", true),
            entry("b", false),
            entry("a", false),
        ];
        let layout = resolve_job_layout(&[lane("one"), lane("two")], &refs(&base), Some(&stored));
        let entries = layout_entries(&layout);
        assert_eq!(
            entries,
            vec![
                entry("gauge:one", true),
                entry("gauge:two", false),
                entry("b", false),
                entry("a", false),
            ]
        );
        let again = resolve_job_layout(&[lane("one"), lane("two")], &refs(&base), Some(&entries));
        assert_eq!(again, layout);
    }

    #[test]
    fn a_job_with_gauges_lists_them_first_by_default_and_a_job_without_has_none() {
        let sch = default_layout_entries(Job::SCH);
        assert_eq!(sch[0].type_id, "gauge:sch.aetherflow");
        assert_eq!(sch[1].type_id, "gauge:sch.faerie_gauge");
        assert!(!sch[0].hidden && sch[1].hidden);
        let whm = default_layout_entries(Job::WHM);
        assert_eq!(whm[0].type_id, "gauge:whm.lily");
        assert_eq!(whm[1].type_id, "gauge:whm.blood_lily");
        assert!(whm[..2].iter().all(|e| e.hidden));
        assert!(!default_layout_entries(Job::SGE)[0].hidden);
        assert!(!default_layout_entries(Job::AST)[0].hidden);
        assert!(sch[2..].iter().all(|e| !is_gauge_entry(&e.type_id)));
        assert!(default_layout_entries(Job::PLD)
            .iter()
            .all(|e| !is_gauge_entry(&e.type_id)));
        assert_eq!(
            default_layout_entries(Job::AST)[0].type_id,
            "gauge:ast.cards"
        );
    }

    #[test]
    fn slot_gauges_follow_the_hidden_flag_and_are_empty_for_unset_and_gaugeless_jobs() {
        let mut layout = MitLaneLayout::new();
        assert!(ordered_slot_gauges(JobOrUnset::Unset, &layout).is_empty());
        assert!(ordered_slot_gauges(Job::PLD.into(), &layout).is_empty());
        let shown = |job: Job, layout: &MitLaneLayout| -> Vec<String> {
            ordered_slot_gauges(job.into(), layout)
                .into_iter()
                .map(|g| g.layout_id)
                .collect()
        };
        assert_eq!(shown(Job::SCH, &layout), vec!["gauge:sch.aetherflow"]);
        assert!(shown(Job::WHM, &layout).is_empty());
        // A layout stored before gauges existed: the gauges take their defaults.
        layout.insert(Job::SCH, vec![entry("sch.adloquium", false)]);
        assert_eq!(shown(Job::SCH, &layout), vec!["gauge:sch.aetherflow"]);
        layout.insert(Job::SCH, vec![entry("gauge:sch.aetherflow", true)]);
        assert!(shown(Job::SCH, &layout).is_empty());
        layout.insert(Job::SCH, vec![entry("gauge:sch.faerie_gauge", false)]);
        assert_eq!(
            shown(Job::SCH, &layout),
            vec!["gauge:sch.aetherflow", "gauge:sch.faerie_gauge"]
        );
        // The hidden flag belongs to the job it is stored for.
        assert_eq!(shown(Job::SGE, &layout), vec!["gauge:sge.addersgall"]);
    }
}
