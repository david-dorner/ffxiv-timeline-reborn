//! The in-app clipboard: one copied placement, kept in memory only. Pasting it goes
//! through [`TimelineStore::paste_clipboard_item`](super::timeline_store::TimelineStore::paste_clipboard_item).

use std::collections::HashMap;

use crate::data::mit_library::get_mit_by_id;
use crate::domain::damage::MitInstanceState;
use crate::domain::types::{BossAbilityInstance, MitigationInstance, TimelineFile};
use crate::logic::simple_grid_mit_picker::earliest_available_time;

/// A copied boss ability or mitigation placement, with every field it was edited to.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipboardItem {
    Boss(BossAbilityInstance),
    Mit(MitigationInstance),
}

impl ClipboardItem {
    /// Where the copied placement sits, in seconds from the pull.
    pub fn effect_time(&self) -> f64 {
        match self {
            ClipboardItem::Boss(b) => b.effect_time,
            ClipboardItem::Mit(m) => m.effect_time,
        }
    }
}

/// How far after the previous copy each paste lands.
pub const PASTE_STEP_SEC: f64 = 1.0;

/// The copied item and where its next paste goes: one step after the source, then one
/// step after each pasted copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Clipboard {
    pub item: ClipboardItem,
    pub next_time: f64,
}

impl Clipboard {
    pub fn new(item: ClipboardItem) -> Self {
        let next_time = item.effect_time() + PASTE_STEP_SEC;
        Self { item, next_time }
    }

    /// Where the next paste may legally land: `next_time` for a boss placement, and for
    /// a mitigation the first whole second at or after it where the cast is off
    /// cooldown with a charge free, like a placement from the Simple view. `None` when
    /// the cooldown does not free up before the End, so nothing should be pasted.
    pub fn paste_time(
        &self,
        timeline: &TimelineFile,
        mit_states: &HashMap<String, MitInstanceState>,
    ) -> Option<f64> {
        let ClipboardItem::Mit(src) = &self.item else {
            return Some(self.next_time);
        };
        let Some(mit_type) = get_mit_by_id(&src.type_id) else {
            return Some(self.next_time);
        };
        let end = timeline.metadata.fight_duration_sec;
        let pre_pull = timeline
            .metadata
            .pre_pull_duration_sec
            .unwrap_or(0.0)
            .max(0.0);
        earliest_available_time(
            mit_type,
            &src.player_slot_id,
            self.next_time.clamp(-pre_pull, end),
            end,
            &timeline.mitigation_instances,
            mit_states,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rampart_at(id: &str, t: f64) -> MitigationInstance {
        MitigationInstance {
            id: id.to_string(),
            type_id: "war.rampart".to_string(),
            player_slot_id: "s0".to_string(),
            effect_time: t,
            target_slot_ids: vec![],
            charge_row: Some(0.0),
            coverage_overrides: vec![],
            parent_instance_id: None,
            held_duration_seconds: None,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        }
    }

    fn timeline_with(mits: Vec<MitigationInstance>) -> TimelineFile {
        let mut tl = crate::persistence::serialize::new_timeline("t");
        tl.metadata.fight_duration_sec = 600.0;
        tl.mitigation_instances = mits;
        tl
    }

    #[test]
    fn a_rampart_pasted_one_second_after_itself_waits_out_its_cooldown() {
        let src = rampart_at("m1", 10.0);
        let tl = timeline_with(vec![src.clone()]);
        let clip = Clipboard::new(ClipboardItem::Mit(src));
        assert_eq!(clip.next_time, 11.0);
        assert_eq!(clip.paste_time(&tl, &HashMap::new()), Some(100.0));
    }

    #[test]
    fn a_paste_that_is_already_legal_stays_where_it_is() {
        let src = rampart_at("m1", 10.0);
        let tl = timeline_with(vec![src.clone()]);
        let mut clip = Clipboard::new(ClipboardItem::Mit(src));
        clip.next_time = 100.0;
        assert_eq!(clip.paste_time(&tl, &HashMap::new()), Some(100.0));
    }

    #[test]
    fn a_paste_is_refused_when_the_cooldown_outlasts_the_fight() {
        let src = rampart_at("m1", 10.0);
        let mut tl = timeline_with(vec![src.clone()]);
        tl.metadata.fight_duration_sec = 60.0;
        let clip = Clipboard::new(ClipboardItem::Mit(src));
        assert_eq!(clip.paste_time(&tl, &HashMap::new()), None);
    }

    #[test]
    fn a_boss_placement_pastes_at_the_next_step() {
        let tl = timeline_with(vec![]);
        let clip = Clipboard::new(ClipboardItem::Boss(BossAbilityInstance {
            effect_time: 5.0,
            ..Default::default()
        }));
        assert_eq!(clip.paste_time(&tl, &HashMap::new()), Some(6.0));
    }
}
