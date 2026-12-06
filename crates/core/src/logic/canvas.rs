//! Pure computations behind the canvas shell and its zoom toolbar.
//!
//! | Function | What |
//! |---|---|
//! | [`label_region_px`], [`min_px_per_sec_for_viewport`] | zoom floor "full fight fits in the visible track region" |
//! | [`wheel_zoom`] | Ctrl/Alt + wheel zoom around the cursor |
//! | [`visible_slots`], [`is_separated`] | lane list / chip layout split |
//! | [`slot_of_mit`], [`collapse_title`] | the lane a mit sits in / the lane collapse toggle's tooltip |
//! | [`tick_spacing_px`], [`pre_pull_offset_px`] | gridline spacing / pre-pull gridline offset |
//! | [`zoom_percent`], [`tick_label`], [`zoom_readout`] | toolbar readout `"100% · 5s"` |
//! | [`CHIP_POSITION_OPTIONS`], [`BOSS_LINE_OPTIONS`], [`MITIGATION_FILTER_OPTIONS`], [`TANK_BUSTER_OPTIONS`] | toolbar toggle groups |
//! | [`has_clearable_content`], [`clear_button_title`] | Clear Timeline button enable / tooltip |
//!
//! The scroll surface itself (scroll offset, resize observation) is view
//! code: feed the viewport width into [`min_px_per_sec_for_viewport`] on every
//! resize and call `ZoomState::set_min_px_per_sec` with the result.

use std::collections::HashSet;

use super::timeline_constants::{
    clamp_zoom, pick_tick_interval_sec, DEFAULT_PX_PER_SEC, JOB_GUTTER_PX, LANE_LABEL_WIDTH_PX,
    ZOOM_WHEEL_FACTOR,
};
use super::view_state::ChipPosition;
use crate::domain::types::round_half_up;
use crate::domain::types::{PlayerSlot, TimelineFile};
use crate::util::format_number;

/// Width of the label region left of the tracks: the 140px lane label, plus the job
/// gutter column when the chip layout is separated (top / bottom).
pub fn label_region_px(chip_position: ChipPosition) -> f64 {
    if chip_position == ChipPosition::Interleaved {
        LANE_LABEL_WIDTH_PX
    } else {
        LANE_LABEL_WIDTH_PX + JOB_GUTTER_PX
    }
}

/// Floor zoom at "the full fight fits in the visible track region" so users can
/// never zoom out into empty space past the end of the timeline. Re-run whenever the
/// viewport resizes, the fight duration changes, or the chip layout adds/removes the
/// job gutter column. `None` when the track width or span is not positive (the
/// zoom floor is then left unchanged).
pub fn min_px_per_sec_for_viewport(
    viewport_width: f64,
    chip_position: ChipPosition,
    fight_duration_sec: f64,
    pre_pull_sec: f64,
) -> Option<f64> {
    let track_width = (viewport_width - label_region_px(chip_position)).max(0.0);
    let span_sec = fight_duration_sec + pre_pull_sec;
    if track_width <= 0.0 || span_sec <= 0.0 {
        return None;
    }
    Some(track_width / span_sec)
}

/// Result of a Ctrl/Alt + wheel step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelZoom {
    pub new_px_per_sec: f64,
    /// The scroll offset that keeps the time under the cursor fixed, computed from the
    /// post-zoom geometry.
    pub new_scroll_left: f64,
}

/// Ctrl/Alt + wheel zooms around the cursor. The wheel only acts when Ctrl or Alt is
/// held (otherwise the event scrolls normally: don't call this). `delta_y < 0` zooms
/// in. `track_left` = the left edge of the ruler track; `cursor_x` = the cursor.
/// `None` when the clamped zoom equals the old one (already at a limit).
pub fn wheel_zoom(
    old_px_per_sec: f64,
    min_px_per_sec: f64,
    delta_y: f64,
    cursor_x: f64,
    track_left: f64,
    old_scroll_left: f64,
) -> Option<WheelZoom> {
    let time_at_cursor = (cursor_x - track_left) / old_px_per_sec;
    let factor = if delta_y < 0.0 {
        ZOOM_WHEEL_FACTOR
    } else {
        1.0 / ZOOM_WHEEL_FACTOR
    };
    let new_px_per_sec = clamp_zoom(old_px_per_sec * factor, min_px_per_sec);
    if new_px_per_sec == old_px_per_sec {
        return None;
    }
    Some(WheelZoom {
        new_px_per_sec,
        new_scroll_left: old_scroll_left + time_at_cursor * (new_px_per_sec - old_px_per_sec),
    })
}

/// Roster slots that are not hidden, with their roster index (used as the damage
/// result index).
pub fn visible_slots<'a>(
    roster: &'a [PlayerSlot],
    hidden_slot_ids: &HashSet<String>,
) -> Vec<(usize, &'a PlayerSlot)> {
    roster
        .iter()
        .enumerate()
        .filter(|(_, s)| !hidden_slot_ids.contains(&s.id))
        .collect()
}

/// The slot a mit instance belongs to (a child instance carries its own slot id too).
pub fn slot_of_mit<'a>(timeline: &'a TimelineFile, mit_id: &str) -> Option<&'a PlayerSlot> {
    let owner = &timeline
        .mitigation_instances
        .iter()
        .find(|m| m.id == mit_id)?
        .player_slot_id;
    timeline.roster.iter().find(|s| &s.id == owner)
}

/// The lane collapse toggle's `title`.
pub fn collapse_title(collapsed: bool) -> &'static str {
    if collapsed {
        "Show this job's mitigations"
    } else {
        "Collapse this job's mitigations"
    }
}

/// Top / bottom chip layouts split chips from the mit canvas.
pub fn is_separated(chip_position: ChipPosition) -> bool {
    chip_position != ChipPosition::Interleaved
}

/// Gridline spacing.
pub fn tick_spacing_px(px_per_sec: f64) -> f64 {
    pick_tick_interval_sec(px_per_sec) * px_per_sec
}

/// Pre-pull gridline offset: gridlines anchor to the track's left edge; with a Pre-pull section
/// that edge sits at `-pre_pull_sec`, so the repeating pattern shifts right to keep
/// gridlines on whole tick multiples.
pub fn pre_pull_offset_px(pre_pull_sec: f64, px_per_sec: f64) -> f64 {
    pre_pull_sec * px_per_sec
}

/// Zoom as a percentage of the default scale, rounded half up.
pub fn zoom_percent(px_per_sec: f64) -> f64 {
    round_half_up(px_per_sec / DEFAULT_PX_PER_SEC * 100.0)
}

/// `"1m"` for >= 60s, else `"{n}s"`.
pub fn tick_label(tick_interval_sec: f64) -> String {
    if tick_interval_sec >= 60.0 {
        "1m".to_string()
    } else {
        format!("{}s", format_number(tick_interval_sec))
    }
}

/// The zoom readout button text: `"{percent}% · {tick label}"`.
pub fn zoom_readout(px_per_sec: f64) -> String {
    format!(
        "{}% · {}",
        format_number(zoom_percent(px_per_sec)),
        tick_label(pick_tick_interval_sec(px_per_sec))
    )
}

/// Toolbar toggle group: (value, label) in display order.
/// Spatial order: Top (chips above mit canvas) -> Interleaved -> Bottom.
pub const CHIP_POSITION_OPTIONS: [(ChipPosition, &str); 3] = [
    (ChipPosition::Top, "Top"),
    (ChipPosition::Interleaved, "Interleaved"),
    (ChipPosition::Bottom, "Bottom"),
];
/// `BossGuidesState::visible` value -> label.
pub const BOSS_LINE_OPTIONS: [(bool, &str); 2] = [(true, "Shown"), (false, "Hidden")];
/// `ViewSettings::group_mitigation_only` value -> label.
pub const MITIGATION_FILTER_OPTIONS: [(bool, &str); 2] = [(false, "All"), (true, "Group only")];
/// `ViewSettings::hide_tank_busters` value -> label.
pub const TANK_BUSTER_OPTIONS: [(bool, &str); 2] = [(false, "Shown"), (true, "Hidden")];
/// `ViewSettings::pin_boss_lane` value -> label.
pub const PIN_BOSS_LANE_OPTIONS: [(bool, &str); 2] = [(true, "On"), (false, "Off")];

pub const ZOOM_OUT_TITLE: &str = "Zoom out (Ctrl/Alt + wheel)";
pub const ZOOM_IN_TITLE: &str = "Zoom in (Ctrl/Alt + wheel)";
pub const ZOOM_RESET_TITLE: &str = "Reset zoom to 100%";

/// Clear Timeline wipes boss ability types/instances, mitigation instances, and
/// phases (roster + metadata survive). The button is disabled when there's nothing to
/// clear; otherwise it opens the shared confirmation modal (also reachable from
/// Edit > Clear Timeline).
pub fn has_clearable_content(timeline: Option<&TimelineFile>) -> bool {
    timeline.is_some_and(|t| {
        !t.boss_ability_types.is_empty()
            || !t.boss_ability_instances.is_empty()
            || !t.mitigation_instances.is_empty()
            || !t.phases.is_empty()
    })
}

pub fn clear_button_title(has_content: bool) -> &'static str {
    if has_content {
        "Wipe boss abilities, mitigations, and phases (roster preserved)"
    } else {
        "Nothing to clear"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Job;
    use crate::domain::types::{DamageType, TargetPattern};
    use crate::state::timeline_store::{BossTypeInput, TimelineStore};

    #[test]
    fn zoom_floor_fits_the_whole_fight_in_the_track_region() {
        // 1140px viewport - 140px label = 1000px; 600s fight -> 1.666..px/s
        let v = min_px_per_sec_for_viewport(1140.0, ChipPosition::Interleaved, 600.0, 0.0);
        assert_eq!(v, Some(1000.0 / 600.0));
        // Separated layouts also lose the 28px gutter; pre-pull widens the span.
        let v = min_px_per_sec_for_viewport(1168.0, ChipPosition::Top, 585.0, 15.0);
        assert_eq!(v, Some(1000.0 / 600.0));
        // Viewport narrower than the label region: nothing to compute.
        assert_eq!(
            min_px_per_sec_for_viewport(100.0, ChipPosition::Interleaved, 600.0, 0.0),
            None
        );
        assert_eq!(
            min_px_per_sec_for_viewport(1140.0, ChipPosition::Interleaved, 0.0, 0.0),
            None
        );
    }

    #[test]
    fn wheel_zooms_around_the_cursor_and_clamps() {
        // 12 px/s, cursor 120px right of the track start => 10s at the cursor.
        let z = wheel_zoom(12.0, 1.0, -1.0, 220.0, 100.0, 50.0).expect("zoom in");
        assert!((z.new_px_per_sec - 13.2).abs() < 1e-9);
        // scroll shifts by (time at cursor) * delta px/s so 10s stays under the cursor.
        assert!((z.new_scroll_left - (50.0 + 10.0 * (13.2 - 12.0))).abs() < 1e-9);
        let out = wheel_zoom(12.0, 1.0, 1.0, 100.0, 100.0, 0.0).expect("zoom out");
        assert!((out.new_px_per_sec - 12.0 / 1.1).abs() < 1e-9);
        assert_eq!(out.new_scroll_left, 0.0);
        // At the max / min limit: no change, no scroll write.
        assert_eq!(wheel_zoom(80.0, 1.0, -1.0, 0.0, 0.0, 0.0), None);
        assert_eq!(wheel_zoom(5.0, 5.0, 1.0, 0.0, 0.0, 0.0), None);
    }

    #[test]
    fn readout_percent_and_tick_label() {
        assert_eq!(zoom_percent(12.0), 100.0);
        assert_eq!(zoom_percent(6.0), 50.0);
        assert_eq!(tick_label(60.0), "1m");
        assert_eq!(tick_label(30.0), "30s");
        assert_eq!(
            zoom_readout(12.0),
            format!("100% · {}", tick_label(pick_tick_interval_sec(12.0)))
        );
        assert_eq!(tick_spacing_px(12.0), pick_tick_interval_sec(12.0) * 12.0);
        assert_eq!(pre_pull_offset_px(15.0, 12.0), 180.0);
        assert!(is_separated(ChipPosition::Top) && !is_separated(ChipPosition::Interleaved));
    }

    #[test]
    fn visible_slots_keep_roster_indices() {
        let roster = [
            PlayerSlot::new("a", Job::PLD),
            PlayerSlot::new("b", Job::WAR),
            PlayerSlot::new("c", Job::WHM),
        ];
        let hidden = HashSet::from(["b".to_string()]);
        let v = visible_slots(&roster, &hidden);
        assert_eq!(v.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 2]);
    }

    #[test]
    fn a_mit_resolves_to_the_slot_it_sits_in() {
        use crate::domain::job_hp::JobHpDefaults;
        use crate::domain::types::JobOrUnset;
        use crate::state::timeline_store::MitInstanceInput;
        let mut store = TimelineStore::new();
        store.new_timeline("t");
        store.set_slot_job(0, JobOrUnset::Job(Job::DRK), &JobHpDefaults::new());
        store.set_slot_job(1, JobOrUnset::Job(Job::WAR), &JobHpDefaults::new());
        let slot_id = store.timeline().expect("timeline").roster[1].id.clone();
        let id = store
            .add_mitigation_instance(MitInstanceInput {
                type_id: "war.rampart".to_string(),
                player_slot_id: slot_id.clone(),
                effect_time: 10.0,
                target_slot_ids: Vec::new(),
                charge_row: None,
                parent_instance_id: None,
                held_duration_seconds: None,
            })
            .expect("added");
        let timeline = store.timeline().expect("timeline");
        assert_eq!(
            slot_of_mit(timeline, &id).map(|s| s.id.clone()),
            Some(slot_id)
        );
        assert!(slot_of_mit(timeline, "missing").is_none());
    }

    #[test]
    fn collapse_title_names_the_action() {
        assert!(collapse_title(false).starts_with("Collapse"));
        assert!(collapse_title(true).starts_with("Show"));
    }

    #[test]
    fn clear_button_enablement() {
        assert!(!has_clearable_content(None));
        let mut store = TimelineStore::new();
        store.new_timeline("t");
        assert!(!has_clearable_content(store.timeline().map(|t| &**t)));
        assert_eq!(clear_button_title(false), "Nothing to clear");
        store
            .add_boss_ability_type(BossTypeInput {
                name: "X".into(),
                base_damage: 1.0,
                damage_type: DamageType::Magical,
                target_pattern: TargetPattern::Raidwide,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            })
            .expect("type");
        assert!(has_clearable_content(store.timeline().map(|t| &**t)));
        assert!(clear_button_title(true).starts_with("Wipe boss abilities"));
    }
}
