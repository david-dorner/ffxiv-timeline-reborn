//! Upgrades of older timeline files to the current version, on the parsed JSON:
//! version 2 to 3, then version 3 to 4, then version 4 to 5.
//!
//! The version-2 step is pure and library-free: it knows the ids of the few library
//! entries whose shape changed and nothing else. It works on untyped JSON and
//! tolerates malformed elements (it skips whatever it cannot read; validation
//! reports them afterwards). Boss-timeline files hold no mitigation instances, so
//! they only get their version bumped by the later steps.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::domain::types::{MAX_MITIGATION_INSTANCES, MAX_PRE_PULL_SEC, TIMELINE_SCHEMA_VERSION};
use crate::util::format_number;

/// What the upgrade changed that the planner should hear about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpgradeSummary {
    /// The version the file had: [`TIMELINE_SCHEMA_VERSION`] when nothing was upgraded.
    pub from_version: u32,
    /// Improvisation casts created as parents of existing Improvised Finish casts.
    pub improvisations_added: u32,
    /// Finish casts left without a parent because the instance cap was reached.
    pub improvisations_skipped: u32,
    /// Finish casts whose parent could not go back far enough (the pull is too
    /// close), so the barrier is smaller than before.
    pub finish_ranks_reduced: u32,
    /// Deployment Tactics casts that were given the target of a recent Adloquium.
    pub targets_guessed: u32,
    /// Instances dropped: exact duplicates created by the conversion and the
    /// instances that hung under them.
    pub duplicates_dropped: u32,
    /// Casts of a converted type that now sit closer than one global cooldown to the
    /// previous cast of that type. They are kept where they are.
    pub gcd_overlaps: u32,
}

impl Default for UpgradeSummary {
    /// The summary of a file that needed no upgrade.
    fn default() -> Self {
        UpgradeSummary {
            from_version: TIMELINE_SCHEMA_VERSION,
            improvisations_added: 0,
            improvisations_skipped: 0,
            finish_ranks_reduced: 0,
            targets_guessed: 0,
            duplicates_dropped: 0,
            gcd_overlaps: 0,
        }
    }
}

impl UpgradeSummary {
    /// Whether the file was read from an older version.
    pub fn upgraded(&self) -> bool {
        self.from_version != TIMELINE_SCHEMA_VERSION
    }
}

/// Version-2 library entries that became ordinary GCD casts of another entry.
const RENAMED: [(&str, &str); 2] = [
    ("sch.accession", "sch.concitation"),
    ("sch.manifestation", "sch.adloquium"),
];
/// Entries that lost their parent (they no longer hang under Neutral Sect).
const UNPARENTED: [&str; 2] = ["ast.aspected_benefic", "ast.helios_conjunction"];
/// The four types a converted cast can end up as.
const CONVERTED_TYPES: [&str; 4] = [
    "sch.concitation",
    "sch.adloquium",
    "ast.aspected_benefic",
    "ast.helios_conjunction",
];
const IMPROVISED_FINISH: &str = "dnc.improvised_finish";
const IMPROVISATION: &str = "dnc.improvisation";
const DEPLOYMENT_TACTICS: &str = "sch.deployment_tactics";
const ADLOQUIUM: &str = "sch.adloquium";
const AURORA: &str = "gnb.aurora";
const NATURES_MINNE: &str = "brd.natures_minne";

/// Footprint of a GCD cast.
const GCD_SECONDS: f64 = 2.5;
/// How long after an Adloquium a Deployment Tactics is assumed to spread it.
const DEPLOYMENT_REACH_SECONDS: f64 = 30.0;
/// Seconds of dancing per Improvisation stack.
const STACK_SECONDS: f64 = 3.0;
/// The old Improvised Finish rank went from 0 to 4.
const MAX_FINISH_RANK: f64 = 4.0;
/// Slack for times that went through a subtraction.
const EPS: f64 = 1e-9;

/// Upgrades a parsed version-2 timeline file in place and sets its version to 3.
pub fn upgrade_v2_to_v3(file: &mut Value) -> UpgradeSummary {
    let mut summary = UpgradeSummary {
        from_version: 2,
        ..UpgradeSummary::default()
    };
    let Some(root) = file.as_object_mut() else {
        return summary;
    };
    let pre_pull = root
        .get("metadata")
        .and_then(|m| m.get("pre_pull_duration_sec"))
        .and_then(Value::as_f64)
        .filter(|p| *p > 0.0)
        .map_or(0.0, |p| p.min(MAX_PRE_PULL_SEC));
    if let Some(Value::Array(instances)) = root.get_mut("mitigation_instances") {
        upgrade_instances(instances, pre_pull, &mut summary);
    }
    root.insert("schema_version".to_string(), json!(3));
    summary
}

/// Upgrades a parsed version-3 timeline or boss-timeline file in place and sets its
/// version to 4. Version 4 only added optional keys (a boss ability's `alias` and
/// `multi_hit`, a placement's `overrides`, a phase's `kind`) whose absence means what
/// version 3 meant, so nothing else changes.
pub fn upgrade_v3_to_v4(file: &mut Value) {
    if let Some(root) = file.as_object_mut() {
        root.insert("schema_version".to_string(), json!(4));
    }
}

/// Upgrades a parsed version-4 timeline or boss-timeline file in place and sets its
/// version to 5. Version 5 only added optional keys (a placement's `label` and
/// `series` of hits). Separate placements of a version-4 file stay separate: nothing
/// tells which of them were meant as one series.
pub fn upgrade_v4_to_v5(file: &mut Value) {
    if let Some(root) = file.as_object_mut() {
        root.insert("schema_version".to_string(), json!(5));
    }
}

fn str_of<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

fn time_of(o: &Map<String, Value>) -> Option<f64> {
    o.get("effect_time").and_then(Value::as_f64)
}

/// `target_slot_ids` is present and empty.
fn has_empty_targets(o: &Map<String, Value>) -> bool {
    matches!(o.get("target_slot_ids"), Some(Value::Array(a)) if a.is_empty())
}

fn drop_parent_and_charge_row(o: &mut Map<String, Value>) {
    o.remove("parent_instance_id");
    o.remove("charge_row");
}

fn upgrade_instances(instances: &mut Vec<Value>, pre_pull: f64, summary: &mut UpgradeSummary) {
    let (mut list, mut touched) = convert_casts(instances, pre_pull, summary);
    set_targets(&mut list, summary);
    drop_duplicates(&mut list, &mut touched, summary);
    count_gcd_overlaps(&list, &touched, summary);
    *instances = list;
}

/// Steps 1 to 4: ranks, Seraphism and Neutral Sect casts, Improvised Finish.
/// Returns the new list and, per element, whether the conversion touched it.
fn convert_casts(
    instances: &mut Vec<Value>,
    pre_pull: f64,
    summary: &mut UpgradeSummary,
) -> (Vec<Value>, Vec<bool>) {
    let total = instances.len();
    let mut list = Vec::with_capacity(total);
    let mut touched = Vec::with_capacity(total);
    // (slot, time) of a parent made here -> its id, so two finishes that resolve
    // to the same parent share it instead of colliding.
    let mut parents: HashMap<(String, u64), String> = HashMap::new();
    for mut el in std::mem::take(instances) {
        let Some(o) = el.as_object_mut() else {
            list.push(el);
            touched.push(false);
            continue;
        };
        let rank = o
            .remove("rank")
            .and_then(|r| r.as_f64())
            .filter(|r| r.is_finite())
            .map_or(0.0, |r| r.floor().clamp(0.0, MAX_FINISH_RANK));
        let type_id = str_of(o, "type_id").map(str::to_owned);
        let renamed = type_id
            .as_deref()
            .and_then(|t| RENAMED.iter().find(|(old, _)| *old == t))
            .map(|(_, new)| *new);
        let mut was_touched = false;
        let mut new_parent = None;
        if let Some(new) = renamed {
            o.insert("type_id".to_string(), json!(new));
            drop_parent_and_charge_row(o);
            was_touched = true;
        } else {
            match type_id.as_deref() {
                Some(t) if UNPARENTED.contains(&t) => {
                    drop_parent_and_charge_row(o);
                    was_touched = true;
                }
                Some(IMPROVISED_FINISH) => {
                    let can_insert =
                        total + (summary.improvisations_added as usize) < MAX_MITIGATION_INSTANCES;
                    new_parent =
                        give_finish_a_parent(o, rank, pre_pull, can_insert, &mut parents, summary);
                }
                _ => {}
            }
        }
        if let Some(p) = new_parent {
            list.push(p);
            touched.push(false);
        }
        list.push(el);
        touched.push(was_touched);
    }
    (list, touched)
}

/// Step 4 for one Improvised Finish. Returns the Improvisation to insert before it,
/// if one was made.
///
/// The new rule gives `floor(elapsed / 3)` stacks, so a parent `3 x rank` seconds
/// earlier reproduces the old rank; rank 0 puts it one second earlier.
fn give_finish_a_parent(
    finish: &mut Map<String, Value>,
    rank: f64,
    pre_pull: f64,
    can_insert: bool,
    parents: &mut HashMap<(String, u64), String>,
    summary: &mut UpgradeSummary,
) -> Option<Value> {
    finish.remove("charge_row");
    let (Some(id), Some(slot), Some(time)) = (
        str_of(finish, "id").map(str::to_owned),
        str_of(finish, "player_slot_id").map(str::to_owned),
        time_of(finish),
    ) else {
        return None;
    };
    let parent_time = (time - (STACK_SECONDS * rank).max(1.0))
        .max(-pre_pull)
        .min(time);
    let key = (slot.clone(), parent_time.to_bits());
    let mut inserted = None;
    let parent_id = if let Some(existing) = parents.get(&key) {
        existing.clone()
    } else if can_insert {
        let parent_id = format!("{id}-improvisation");
        parents.insert(key, parent_id.clone());
        summary.improvisations_added += 1;
        inserted = Some(json!({
            "id": parent_id,
            "type_id": IMPROVISATION,
            "player_slot_id": slot,
            "effect_time": parent_time,
            "target_slot_ids": [],
            "coverage_overrides": [],
        }));
        parent_id
    } else {
        summary.improvisations_skipped += 1;
        return None;
    };
    if ((time - parent_time) / STACK_SECONDS + EPS).floor() < rank {
        summary.finish_ranks_reduced += 1;
    }
    finish.insert("parent_instance_id".to_string(), json!(parent_id));
    inserted
}

/// Steps 5 to 7: targets that version 2 did not have, or had and no longer has.
fn set_targets(list: &mut [Value], summary: &mut UpgradeSummary) {
    // (slot, time, target) of every Adloquium.
    let adloquiums: Vec<(String, f64, Value)> = list
        .iter()
        .filter_map(Value::as_object)
        .filter(|o| str_of(o, "type_id") == Some(ADLOQUIUM))
        .filter_map(|o| {
            let targets = o.get("target_slot_ids")?.clone();
            Some((
                str_of(o, "player_slot_id")?.to_owned(),
                time_of(o)?,
                targets,
            ))
        })
        .collect();
    for o in list.iter_mut().filter_map(Value::as_object_mut) {
        match str_of(o, "type_id") {
            Some(DEPLOYMENT_TACTICS) if has_empty_targets(o) => {
                let (Some(slot), Some(time)) = (str_of(o, "player_slot_id"), time_of(o)) else {
                    continue;
                };
                let latest = adloquiums
                    .iter()
                    .filter(|(s, t, _)| {
                        s == slot && (0.0..=DEPLOYMENT_REACH_SECONDS).contains(&(time - t))
                    })
                    .fold(None, |best: Option<&(String, f64, Value)>, a| match best {
                        Some(b) if b.1 > a.1 => Some(b),
                        _ => Some(a),
                    });
                if let Some((_, _, targets)) = latest {
                    if targets.as_array().is_some_and(|a| !a.is_empty()) {
                        let targets = targets.clone();
                        o.insert("target_slot_ids".to_string(), targets);
                        summary.targets_guessed += 1;
                    }
                }
            }
            Some(AURORA) if has_empty_targets(o) => {
                if let Some(slot) = str_of(o, "player_slot_id").map(str::to_owned) {
                    o.insert("target_slot_ids".to_string(), json!([slot]));
                }
            }
            Some(NATURES_MINNE) => {
                o.insert("target_slot_ids".to_string(), json!([]));
            }
            _ => {}
        }
    }
}

/// Step 8: converted casts that now share slot, type and time with another cast.
/// The first stays; the later ones go, with whatever hung under them. Two casts that
/// the conversion did not touch are left for the validator to reject, as before.
fn drop_duplicates(list: &mut Vec<Value>, touched: &mut Vec<bool>, summary: &mut UpgradeSummary) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut dropped = vec![false; list.len()];
    let mut dropped_ids: HashSet<String> = HashSet::new();
    for (i, el) in list.iter().enumerate() {
        let Some(o) = el.as_object() else { continue };
        let (Some(slot), Some(type_id), Some(time)) = (
            str_of(o, "player_slot_id"),
            str_of(o, "type_id"),
            time_of(o),
        ) else {
            continue;
        };
        let key = format!("{slot}\u{0}{type_id}\u{0}{}", format_number(time));
        match seen.get(&key) {
            None => {
                seen.insert(key, i);
            }
            Some(&first) if touched[first] || touched[i] => {
                dropped[i] = true;
                dropped_ids.extend(str_of(o, "id").map(str::to_owned));
            }
            Some(_) => {}
        }
    }
    // Whatever hung under a dropped cast goes too, however deep.
    let mut changed = !dropped_ids.is_empty();
    while changed {
        changed = false;
        for (i, el) in list.iter().enumerate() {
            let Some(o) = el.as_object() else { continue };
            let child_of_dropped =
                str_of(o, "parent_instance_id").is_some_and(|p| dropped_ids.contains(p));
            if !dropped[i] && child_of_dropped {
                dropped[i] = true;
                changed = true;
                dropped_ids.extend(str_of(o, "id").map(str::to_owned));
            }
        }
    }
    let count = dropped.iter().filter(|d| **d).count();
    if count == 0 {
        return;
    }
    summary.duplicates_dropped += count as u32;
    let mut flags = dropped.iter();
    list.retain(|_| !flags.next().copied().unwrap_or(false));
    let mut flags = dropped.iter();
    touched.retain(|_| !flags.next().copied().unwrap_or(false));
}

/// Step 9: per slot and converted type, the casts closer than a GCD to the previous
/// cast of that type, where at least one of the two was converted. Nothing is moved:
/// moving a cast could take it out of Seraphism or Neutral Sect and change what it is.
fn count_gcd_overlaps(list: &[Value], touched: &[bool], summary: &mut UpgradeSummary) {
    let mut casts: HashMap<(&str, &str), Vec<(f64, bool)>> = HashMap::new();
    for (el, was_touched) in list.iter().zip(touched) {
        let Some(o) = el.as_object() else { continue };
        let (Some(slot), Some(type_id), Some(time)) = (
            str_of(o, "player_slot_id"),
            str_of(o, "type_id"),
            time_of(o),
        ) else {
            continue;
        };
        if CONVERTED_TYPES.contains(&type_id) {
            casts
                .entry((slot, type_id))
                .or_default()
                .push((time, *was_touched));
        }
    }
    for mut group in casts.into_values() {
        group.sort_by(|a, b| a.0.total_cmp(&b.0));
        summary.gcd_overlaps += group
            .windows(2)
            .filter(|w| w[1].0 - w[0].0 < GCD_SECONDS - EPS && (w[0].1 || w[1].1))
            .count() as u32;
    }
}

#[cfg(test)]
mod tests;
