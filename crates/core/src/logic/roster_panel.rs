//! Pure rules of the roster panel: texts, the HP field's display and range, the
//! reorder buttons and the focus that follows a reorder. The strip view lives in the app
//! crate.

use std::collections::HashMap;

use crate::{
    domain::{
        barrier_size::{MIND_DEFAULT, MIND_MAX, MIND_MIN, STRENGTH_MAX, STRENGTH_MIN},
        damage::PLAYER_MAX_HP,
        job_hp::job_has_strength,
        types::{round_half_up, JobOrUnset, MitigationInstance, PlayerSlot},
    },
    state::timeline_store::{SLOT_HP_MAX, SLOT_HP_MIN},
};

/// The slot's `name_label`, else its job (an unset slot reads `unset`).
pub fn slot_name(slot: &PlayerSlot) -> String {
    slot.name_label
        .clone()
        .unwrap_or_else(|| slot.job.as_str().to_string())
}

/// The accessible label of the trigger button.
pub fn trigger_label(slot_index: usize, slot: &PlayerSlot) -> String {
    if slot.job == JobOrUnset::Unset {
        format!("Add job to slot {}", slot_index + 1)
    } else {
        format!(
            "Change job in slot {} (currently {})",
            slot_index + 1,
            slot_name(slot)
        )
    }
}

/// The glyph of the trigger's hover badge: `+` for an unset slot, `↻` otherwise.
pub fn hover_glyph(job: JobOrUnset) -> &'static str {
    if job == JobOrUnset::Unset {
        "+"
    } else {
        "↻"
    }
}

/// The HP field's label / `title` (`HP for slot 3`).
pub fn hp_field_label(slot_index: usize) -> String {
    format!("HP for slot {}", slot_index + 1)
}

/// The slot's HP, else `PLAYER_MAX_HP`: the value the HP field is committed to.
pub fn committed_hp(hp: Option<f64>) -> f64 {
    hp.unwrap_or(PLAYER_MAX_HP)
}

/// HP text: `150000` reads `150k` (HP is at least `SLOT_HP_MIN`, so the suffix
/// never collapses to a bare number).
pub fn format_hp(hp: f64) -> String {
    format!(
        "{}k",
        crate::util::format_number(round_half_up(hp / 1000.0))
    )
}

/// The HP field's validity: `n >= SLOT_HP_MIN && n <= SLOT_HP_MAX`.
pub fn hp_in_range(n: f64) -> bool {
    (SLOT_HP_MIN..=SLOT_HP_MAX).contains(&n)
}

/// The Mind field's label / `title` (`Mind for slot 3`).
pub fn mind_field_label(slot_index: usize) -> String {
    format!("Mind for slot {}", slot_index + 1)
}

/// The slot's Mind, else `MIND_DEFAULT`: the value the Mind field is committed to.
pub fn committed_mind(mind: Option<f64>) -> f64 {
    mind.unwrap_or(MIND_DEFAULT)
}

/// The Mind field's validity: `n >= MIND_MIN && n <= MIND_MAX`.
pub fn mind_in_range(n: f64) -> bool {
    (MIND_MIN..=MIND_MAX).contains(&n)
}

/// The Strength field's label / `title` (`Strength for slot 3`).
pub fn strength_field_label(slot_index: usize) -> String {
    format!("Strength for slot {}", slot_index + 1)
}

/// The Strength field's tooltip: what the optional value does.
pub fn strength_field_hint(slot_index: usize) -> String {
    format!(
        "{} (optional). Sizes potency barriers; empty uses the percent-of-max-HP estimate.",
        strength_field_label(slot_index)
    )
}

/// The slot's Strength as the field holds it: `None` is an empty field (no Strength
/// given, potency barriers use their percent estimate).
pub fn committed_strength(strength: Option<f64>) -> Option<f64> {
    strength.filter(|s| s.is_finite())
}

/// The Strength field's validity: `n >= STRENGTH_MIN && n <= STRENGTH_MAX`.
pub fn strength_in_range(n: f64) -> bool {
    (STRENGTH_MIN..=STRENGTH_MAX).contains(&n)
}

/// Whether the slot shows a Strength field: a tank holds one, no other job does.
pub fn shows_strength(slot: &PlayerSlot) -> bool {
    slot.job.job().is_some_and(job_has_strength)
}

/// The lane visibility toggle's `title`.
pub fn visibility_title(hidden: bool) -> &'static str {
    if hidden {
        "Show this lane on the timeline"
    } else {
        "Hide this lane from the timeline"
    }
}

/// Mitigation instances bound to each slot id.
pub fn mit_count_by_slot(mits: &[MitigationInstance]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for mit in mits {
        *counts.entry(mit.player_slot_id.clone()).or_insert(0) += 1;
    }
    counts
}

/// Right-half slots (`i >= roster.length / 2`) pin the picker to the tile's
/// right edge.
pub fn anchor_right(slot_index: usize, roster_len: usize) -> bool {
    slot_index as f64 >= roster_len as f64 / 2.0
}

/// A reorder arrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDir {
    Left,
    Right,
}

impl MoveDir {
    pub fn opposite(self) -> MoveDir {
        match self {
            MoveDir::Left => MoveDir::Right,
            MoveDir::Right => MoveDir::Left,
        }
    }

    /// `◀` / `▶`.
    pub fn glyph(self) -> &'static str {
        match self {
            MoveDir::Left => "◀",
            MoveDir::Right => "▶",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            MoveDir::Left => "left",
            MoveDir::Right => "right",
        }
    }
}

/// Where a slot at `index` goes when moved, `None` when the arrow is disabled
/// (the first slot cannot move left, the last cannot move right).
pub fn move_target(index: usize, dir: MoveDir, roster_len: usize) -> Option<usize> {
    match dir {
        MoveDir::Left => index.checked_sub(1),
        MoveDir::Right => (index + 1 < roster_len).then_some(index + 1),
    }
}

/// The arrow to refocus after slot `index` moved with `dir`: the same
/// arrow, unless it is now disabled (the slot reached an end), then the opposite one.
pub fn refocus_dir(new_index: usize, dir: MoveDir, roster_len: usize) -> MoveDir {
    if move_target(new_index, dir, roster_len).is_some() {
        dir
    } else {
        dir.opposite()
    }
}

/// The accessible label of a reorder arrow.
pub fn move_label(slot: &PlayerSlot, dir: MoveDir) -> String {
    format!("Move {} {}", slot_name(slot), dir.word())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Job;

    fn slot(job: JobOrUnset, label: Option<&str>) -> PlayerSlot {
        let mut s = PlayerSlot::new("s", job);
        s.name_label = label.map(str::to_string);
        s
    }

    #[test]
    fn hp_is_shown_in_thousands() {
        assert_eq!(format_hp(150_000.0), "150k");
        assert_eq!(format_hp(90_400.0), "90k");
        assert_eq!(format_hp(90_500.0), "91k");
        assert_eq!(format_hp(1_000.0), "1k");
    }

    #[test]
    fn an_unset_slot_shows_the_party_default() {
        assert_eq!(committed_hp(None), PLAYER_MAX_HP);
        assert_eq!(committed_hp(Some(123_000.0)), 123_000.0);
        assert_eq!(format_hp(committed_hp(None)), "100k");
    }

    #[test]
    fn hp_range_matches_the_store_clamp() {
        assert!(hp_in_range(1_000.0));
        assert!(hp_in_range(999_000.0));
        assert!(!hp_in_range(999.0));
        assert!(!hp_in_range(1_000_000.0));
    }

    #[test]
    fn mind_field_texts_and_default() {
        assert_eq!(mind_field_label(0), "Mind for slot 1");
        assert_eq!(mind_field_label(7), "Mind for slot 8");
        assert_eq!(committed_mind(None), 6_490.0);
        assert_eq!(committed_mind(Some(7_000.0)), 7_000.0);
    }

    #[test]
    fn mind_range_matches_the_clamp() {
        assert!(mind_in_range(100.0));
        assert!(mind_in_range(6_490.0));
        assert!(mind_in_range(20_000.0));
        assert!(!mind_in_range(99.0));
        assert!(!mind_in_range(20_001.0));
        assert!(!mind_in_range(f64::NAN));
    }

    #[test]
    fn strength_field_texts_and_empty_value() {
        assert_eq!(strength_field_label(0), "Strength for slot 1");
        assert_eq!(strength_field_label(7), "Strength for slot 8");
        assert_eq!(
            strength_field_hint(2),
            "Strength for slot 3 (optional). Sizes potency barriers; empty uses the percent-of-max-HP estimate."
        );
        assert_eq!(committed_strength(None), None);
        assert_eq!(committed_strength(Some(6_127.0)), Some(6_127.0));
        assert_eq!(committed_strength(Some(f64::NAN)), None);
    }

    #[test]
    fn strength_range_matches_the_clamp() {
        assert!(strength_in_range(100.0));
        assert!(strength_in_range(6_127.0));
        assert!(strength_in_range(20_000.0));
        assert!(!strength_in_range(99.0));
        assert!(!strength_in_range(20_001.0));
        assert!(!strength_in_range(f64::NAN));
    }

    #[test]
    fn only_a_tank_slot_shows_a_strength_field() {
        assert!(shows_strength(&slot(JobOrUnset::Job(Job::WAR), None)));
        assert!(shows_strength(&slot(JobOrUnset::Job(Job::GNB), None)));
        assert!(!shows_strength(&slot(JobOrUnset::Job(Job::WHM), None)));
        assert!(!shows_strength(&slot(JobOrUnset::Job(Job::BLM), None)));
        assert!(!shows_strength(&slot(JobOrUnset::Unset, None)));
    }

    #[test]
    fn trigger_texts() {
        assert_eq!(
            trigger_label(0, &slot(JobOrUnset::Unset, None)),
            "Add job to slot 1"
        );
        assert_eq!(
            trigger_label(2, &slot(JobOrUnset::Job(Job::WHM), Some("H1"))),
            "Change job in slot 3 (currently H1)"
        );
        assert_eq!(
            trigger_label(2, &slot(JobOrUnset::Job(Job::WHM), None)),
            "Change job in slot 3 (currently WHM)"
        );
        assert_eq!(slot_name(&slot(JobOrUnset::Unset, None)), "unset");
        assert_eq!(hover_glyph(JobOrUnset::Unset), "+");
        assert_eq!(hover_glyph(JobOrUnset::Job(Job::PLD)), "↻");
    }

    #[test]
    fn visibility_texts() {
        assert_eq!(visibility_title(true), "Show this lane on the timeline");
        assert_eq!(visibility_title(false), "Hide this lane from the timeline");
        assert_eq!(hp_field_label(7), "HP for slot 8");
    }

    #[test]
    fn the_picker_pins_right_for_the_right_half() {
        let flags: Vec<bool> = (0..8).map(|i| anchor_right(i, 8)).collect();
        assert_eq!(flags, [false, false, false, false, true, true, true, true]);
    }

    #[test]
    fn arrows_are_disabled_at_the_ends() {
        assert_eq!(move_target(0, MoveDir::Left, 8), None);
        assert_eq!(move_target(1, MoveDir::Left, 8), Some(0));
        assert_eq!(move_target(7, MoveDir::Right, 8), None);
        assert_eq!(move_target(6, MoveDir::Right, 8), Some(7));
    }

    #[test]
    fn focus_follows_the_same_arrow_unless_it_became_disabled() {
        // Slot moved left from 1 to 0: the left arrow is disabled now.
        assert_eq!(refocus_dir(0, MoveDir::Left, 8), MoveDir::Right);
        assert_eq!(refocus_dir(3, MoveDir::Left, 8), MoveDir::Left);
        assert_eq!(refocus_dir(7, MoveDir::Right, 8), MoveDir::Left);
        assert_eq!(refocus_dir(4, MoveDir::Right, 8), MoveDir::Right);
        assert_eq!(
            move_label(&slot(JobOrUnset::Job(Job::PLD), None), MoveDir::Left),
            "Move PLD left"
        );
    }

    #[test]
    fn mit_counts_group_by_slot() {
        let mk = |slot: &str| MitigationInstance {
            player_slot_id: slot.to_string(),
            ..Default::default()
        };
        let counts = mit_count_by_slot(&[mk("a"), mk("b"), mk("a")]);
        assert_eq!(counts.get("a"), Some(&2));
        assert_eq!(counts.get("b"), Some(&1));
        assert_eq!(counts.get("c"), None);
    }
}
