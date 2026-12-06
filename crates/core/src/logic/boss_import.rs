//! The confirmation text of the boss import (Edit > Import Boss
//! Abilities): when importing a boss timeline would destroy work, the app asks first
//! and lists what changes. Pure; the dialog itself is UI.

use crate::domain::types::{BossTimelineFile, TimelineFile, MAX_FIGHT_DURATION_SEC};
use crate::logic::timeline_constants::seconds_to_timecode;
use crate::util::trim_whitespace;

/// Title of the confirmation dialog.
pub const IMPORT_CONFIRM_TITLE: &str = "Import boss timeline?";
/// Label of the confirmation dialog's OK button (the cancel button reads "Cancel").
pub const IMPORT_CONFIRM_OK_LABEL: &str = "Import";
/// Title of the error dialog shown when the import fails.
pub const IMPORT_FAILED_TITLE: &str = "Import boss timeline failed";

/// `None` when the import is not destructive (no existing boss abilities or mit
/// placements and nothing past the timeline cap): it goes ahead without asking.
/// `Some(message)` is the confirmation text (lines joined with `\n`).
pub fn boss_import_confirmation(
    timeline: &TimelineFile,
    imported: &BossTimelineFile,
) -> Option<String> {
    let existing_types = timeline.boss_ability_types.len();
    let existing_instances = timeline.boss_ability_instances.len();
    let existing_mits = timeline.mitigation_instances.len();
    let imported_types = imported.boss_ability_types.len();
    let imported_instances = imported.boss_ability_instances.len();
    let imported_max_effect = imported
        .boss_ability_instances
        .iter()
        .fold(
            0.0_f64,
            |m, i| if i.effect_time > m { i.effect_time } else { m },
        );
    let current_duration = timeline.metadata.fight_duration_sec;
    let capped_max_effect = MAX_FIGHT_DURATION_SEC.min(imported_max_effect);
    let would_extend = capped_max_effect > current_duration;
    let would_truncate = imported_max_effect > MAX_FIGHT_DURATION_SEC;
    let dropped_instances = if would_truncate {
        imported
            .boss_ability_instances
            .iter()
            .filter(|i| i.effect_time > MAX_FIGHT_DURATION_SEC)
            .count()
    } else {
        0
    };
    let is_destructive = existing_types > 0 || existing_mits > 0 || would_truncate;
    if !is_destructive {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    let trimmed = trim_whitespace(&imported.boss_name);
    let plan_name = if trimmed.is_empty() {
        "Unnamed boss"
    } else {
        trimmed
    };
    lines.push(format!(
        "Plan: {plan_name} ({imported_types} abilities, {imported_instances} placements)"
    ));
    lines.push(String::new());
    if existing_types > 0 {
        lines.push(format!(
            "Replaces your current {existing_types} boss abilities ({existing_instances} placements)."
        ));
    }
    if existing_mits > 0 {
        lines.push(format!("Removes {existing_mits} mit placements."));
    }
    if would_extend {
        lines.push(format!(
            "Extends timeline duration: {} → {}.",
            seconds_to_timecode(current_duration),
            seconds_to_timecode(capped_max_effect)
        ));
    }
    if would_truncate {
        lines.push(format!(
            "{dropped_instances} placement{} past {} will be dropped (timeline cap).",
            if dropped_instances == 1 { "" } else { "s" },
            seconds_to_timecode(MAX_FIGHT_DURATION_SEC)
        ));
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{BossAbilityInstance, BossAbilityType, DamageType, TargetPattern};
    use crate::persistence::serialize::new_timeline;

    fn boss_type(id: &str) -> BossAbilityType {
        BossAbilityType {
            id: id.to_string(),
            name: id.to_string(),
            base_damage: 1000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            tank_buster: None,
            description: None,
            alias: None,
            multi_hit: None,
        }
    }

    fn instance(type_id: &str, effect_time: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: format!("i{effect_time}"),
            type_id: type_id.to_string(),
            effect_time,
            target_slot_ids: vec![],
            no_full_heal_slot_ids: vec![],
            observed_damage: vec![],
            overrides: Default::default(),
            label: None,
            series: None,
        }
    }

    fn imported(boss_name: &str, times: &[f64]) -> BossTimelineFile {
        BossTimelineFile {
            schema_version: 2,
            kind: "boss_timeline".to_string(),
            boss_name: boss_name.to_string(),
            fight_duration_sec: 600.0,
            boss_ability_types: vec![boss_type("t1")],
            boss_ability_instances: times.iter().map(|t| instance("t1", *t)).collect(),
            phases: vec![],
        }
    }

    #[test]
    fn an_empty_timeline_imports_without_asking() {
        let tl = new_timeline("x");
        assert_eq!(
            boss_import_confirmation(&tl, &imported("Boss", &[10.0])),
            None
        );
    }

    #[test]
    fn replacing_existing_abilities_lists_what_is_lost() {
        let mut tl = new_timeline("x");
        tl.boss_ability_types.push(boss_type("old"));
        tl.boss_ability_instances.push(instance("old", 5.0));
        let msg = boss_import_confirmation(&tl, &imported("  ", &[10.0, 20.0])).unwrap();
        assert_eq!(
            msg,
            "Plan: Unnamed boss (1 abilities, 2 placements)\n\nReplaces your current 1 boss abilities (1 placements)."
        );
    }

    #[test]
    fn extension_and_truncation_lines_use_timecodes_and_plurals() {
        let mut tl = new_timeline("x");
        tl.boss_ability_types.push(boss_type("old"));
        tl.metadata.fight_duration_sec = 600.0;
        let msg = boss_import_confirmation(&tl, &imported("Boss", &[900.0, 2000.0])).unwrap();
        assert!(
            msg.contains("Extends timeline duration: 10:00 → 30:00."),
            "{msg}"
        );
        assert!(
            msg.contains("1 placement past 30:00 will be dropped (timeline cap)."),
            "{msg}"
        );
        let msg = boss_import_confirmation(&tl, &imported("Boss", &[2000.0, 2100.0])).unwrap();
        assert!(msg.contains("2 placements past 30:00"), "{msg}");
    }

    #[test]
    fn existing_mit_placements_make_it_destructive() {
        let mut tl = new_timeline("x");
        tl.mitigation_instances
            .push(crate::domain::types::MitigationInstance {
                id: "m".to_string(),
                type_id: "war.rampart".to_string(),
                player_slot_id: tl.roster[0].id.clone(),
                effect_time: 1.0,
                target_slot_ids: vec![],
                charge_row: None,
                coverage_overrides: vec![],
                parent_instance_id: None,
                held_duration_seconds: None,
                end_after_seconds: None,
                only_slot_ids: None,
                crit: false,
                amount: None,
            });
        let msg = boss_import_confirmation(&tl, &imported("Boss", &[10.0])).unwrap();
        assert!(msg.contains("Removes 1 mit placements."), "{msg}");
    }
}
