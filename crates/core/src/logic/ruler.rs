//! Pure computations behind the ruler (time axis), the pre-pull shading and the
//! phase boundary lines.
//!
//! | Function | What |
//! |---|---|
//! | [`absolute_ticks`] | absolute ruler ticks (negative into the Pre-pull section) |
//! | [`show_phase_relative_row`], [`phase_relative_segments`] | the Phase Time row's segments |
//! | [`segment_ticks`] | ticks inside one phase segment |
//! | [`pre_pull_shade`] | shade width + pull-line x |
//! | [`phase_divider_xs`] | divider x per phase boundary |
//!
//! The ruler row shows a phantom gutter when `chip_position != Interleaved`
//! (`canvas::is_separated`).

use super::timeline_constants::{
    pick_label_interval_sec, pick_tick_interval_sec, seconds_to_timecode,
};
use crate::domain::types::Phase;

/// Row labels.
pub const ABSOLUTE_ROW_LABEL: &str = "Total Time";
pub const PHASE_ROW_LABEL: &str = "Phase Time";

#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    /// Time in seconds (absolute for the Total row, segment-relative for Phase Time).
    pub t: f64,
    pub left_px: f64,
    /// Labeled ticks are the major ticks and carry `label`.
    pub labeled: bool,
    /// `m:ss` text when `labeled`.
    pub label: Option<String>,
    /// The label flips so it doesn't overflow past the timeline's end.
    pub at_end: bool,
}

/// Ticks stay on whole multiples of the interval; a Pre-pull section extends them
/// into negative time (-0:30 ... -0:05) from the first multiple >= `start_sec`. The
/// loop accumulates `t += interval` (repeated addition, not multiplication).
pub fn absolute_ticks(px_per_sec: f64, lane_duration_sec: f64, start_sec: f64) -> Vec<Tick> {
    let tick_interval = pick_tick_interval_sec(px_per_sec);
    let label_interval = pick_label_interval_sec(tick_interval);
    let mut ticks = Vec::new();
    let first_tick = (start_sec / tick_interval).ceil() * tick_interval;
    let mut t = first_tick;
    while t <= lane_duration_sec {
        let labeled = t % label_interval == 0.0;
        ticks.push(Tick {
            t,
            left_px: (t - start_sec) * px_per_sec,
            labeled,
            label: labeled.then(|| seconds_to_timecode(t)),
            at_end: t == lane_duration_sec,
        });
        t += tick_interval;
    }
    ticks
}

/// The Phase Time row only exists with two or more phases.
pub fn show_phase_relative_row(phase_count: usize) -> bool {
    phase_count >= 2
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhaseSegment {
    pub phase_id: String,
    pub left_px: f64,
    pub width_px: f64,
    pub segment_duration_sec: f64,
    /// Ticks relative to the segment start (`left_px` of each = `t * px_per_sec`).
    pub ticks: Vec<Tick>,
}

/// One segment per phase (`[start, next start)`, the last runs to the lane end);
/// zero/negative-length segments are dropped. Phases start at 0, so a Pre-pull section
/// leaves the region left of the first segment blank: there is no phase before the
/// pull.
pub fn phase_relative_segments(
    phases: &[Phase],
    lane_duration_sec: f64,
    start_sec: f64,
    px_per_sec: f64,
) -> Vec<PhaseSegment> {
    phases
        .iter()
        .enumerate()
        .filter_map(|(idx, phase)| {
            let next_start = phases
                .get(idx + 1)
                .map_or(lane_duration_sec, |p| p.start_time);
            let segment_duration = next_start - phase.start_time;
            if segment_duration <= 0.0 {
                return None;
            }
            let is_last = idx == phases.len() - 1;
            Some(PhaseSegment {
                phase_id: phase.id.clone(),
                left_px: (phase.start_time - start_sec) * px_per_sec,
                width_px: segment_duration * px_per_sec,
                segment_duration_sec: segment_duration,
                ticks: segment_ticks(segment_duration, px_per_sec, is_last),
            })
        })
        .collect()
}

/// A tick that lands exactly on the segment's right edge collides with the next
/// segment's 0:00 (they share an x-position at the boundary). Drop it for all but the
/// final segment (`include_end_tick`) so only one label paints at each divider.
pub fn segment_ticks(
    segment_duration_sec: f64,
    px_per_sec: f64,
    include_end_tick: bool,
) -> Vec<Tick> {
    let tick_interval = pick_tick_interval_sec(px_per_sec);
    let label_interval = pick_label_interval_sec(tick_interval);
    let limit = if include_end_tick {
        segment_duration_sec
    } else {
        segment_duration_sec - 0.0001
    };
    let mut ticks = Vec::new();
    let mut t = 0.0;
    while t <= limit {
        let labeled = t % label_interval == 0.0;
        ticks.push(Tick {
            t,
            left_px: t * px_per_sec,
            labeled,
            label: labeled.then(|| seconds_to_timecode(t)),
            at_end: include_end_tick && t == segment_duration_sec,
        });
        t += tick_interval;
    }
    ticks
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrePullShade {
    /// Width of the tinted overlay marking `[start, 0)`; the pull line sits at
    /// `left = width_px`.
    pub width_px: f64,
}

/// `None` when the timeline has no Pre-pull section (`start_sec >= 0`).
pub fn pre_pull_shade(start_sec: f64, px_per_sec: f64) -> Option<PrePullShade> {
    (start_sec < 0.0).then(|| PrePullShade {
        width_px: -start_sec * px_per_sec,
    })
}

/// Vertical lines at each Phase boundary (every phase but the first); none with fewer
/// than two phases. `(phase id, left px)`.
pub fn phase_divider_xs(phases: &[Phase], start_sec: f64, px_per_sec: f64) -> Vec<(String, f64)> {
    if phases.len() < 2 {
        return Vec::new();
    }
    phases
        .iter()
        .skip(1)
        .map(|p| (p.id.clone(), (p.start_time - start_sec) * px_per_sec))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(id: &str, start: f64) -> Phase {
        Phase {
            id: id.into(),
            start_time: start,
            name: id.into(),
            kind: Default::default(),
        }
    }

    #[test]
    fn absolute_ticks_stay_on_interval_multiples_and_label_majors() {
        let px = 12.0;
        let interval = pick_tick_interval_sec(px);
        let label_interval = pick_label_interval_sec(interval);
        let ticks = absolute_ticks(px, 120.0, 0.0);
        assert_eq!(ticks[0].t, 0.0);
        assert_eq!(ticks[0].label.as_deref(), Some("0:00"));
        assert!(ticks.iter().all(|t| t.t % interval == 0.0));
        assert!(ticks
            .iter()
            .all(|t| t.labeled == (t.t % label_interval == 0.0)));
        assert_eq!(ticks[1].left_px, interval * px);
        assert!(ticks.last().is_some_and(|t| t.t <= 120.0));
        // 120 is a multiple of the 5s tick (and 30s label): the last tick is the end.
        assert!(ticks.last().is_some_and(|t| t.at_end && t.t == 120.0));
    }

    #[test]
    fn a_pre_pull_section_extends_ticks_into_negative_time() {
        let px = 12.0;
        let interval = pick_tick_interval_sec(px);
        let ticks = absolute_ticks(px, 60.0, -15.0);
        assert_eq!(ticks[0].t, (-15.0_f64 / interval).ceil() * interval);
        assert!(ticks[0].t >= -15.0);
        // x is measured from the track's (negative) left edge.
        assert_eq!(ticks[0].left_px, (ticks[0].t + 15.0) * px);
        let zero = ticks.iter().find(|t| t.t == 0.0).expect("0:00 tick");
        assert_eq!(zero.left_px, 15.0 * px);
        assert_eq!(zero.label.as_deref(), Some("0:00"));
        let neg = ticks.iter().find(|t| t.t < 0.0 && t.labeled);
        if let Some(n) = neg {
            assert!(n.label.as_deref().is_some_and(|l| l.starts_with('-')));
        }
    }

    #[test]
    fn phase_segments_cover_each_phase_and_drop_the_shared_boundary_tick() {
        let phases = [phase("a", 0.0), phase("b", 60.0)];
        let segs = phase_relative_segments(&phases, 100.0, 0.0, 12.0);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].left_px, 0.0);
        assert_eq!(segs[0].width_px, 60.0 * 12.0);
        assert_eq!(segs[1].left_px, 60.0 * 12.0);
        assert_eq!(segs[1].segment_duration_sec, 40.0);
        // 60 is a tick multiple: the first segment omits its right-edge tick, the
        // last segment keeps (and flips) it.
        assert!(!segs[0].ticks.iter().any(|t| t.t == 60.0));
        assert!(segs[1].ticks.iter().any(|t| t.t == 40.0 && t.at_end));
        assert_eq!(segs[1].ticks[0].t, 0.0);
        assert!(show_phase_relative_row(2) && !show_phase_relative_row(1));
    }

    #[test]
    fn empty_segments_are_dropped_and_prepull_offsets_the_first_segment() {
        let phases = [phase("a", 0.0), phase("b", 0.0), phase("c", 50.0)];
        let segs = phase_relative_segments(&phases, 100.0, -10.0, 10.0);
        // a: [0,0) is empty.
        assert_eq!(
            segs.iter().map(|s| s.phase_id.as_str()).collect::<Vec<_>>(),
            vec!["b", "c"]
        );
        assert_eq!(segs[0].left_px, 100.0); // blank 10s of pre-pull to the left
    }

    #[test]
    fn pre_pull_shade_and_dividers() {
        assert_eq!(pre_pull_shade(0.0, 12.0), None);
        assert_eq!(
            pre_pull_shade(-15.0, 12.0),
            Some(PrePullShade { width_px: 180.0 })
        );
        let phases = [phase("a", 0.0), phase("b", 60.0), phase("c", 90.0)];
        assert_eq!(
            phase_divider_xs(&phases, -15.0, 10.0),
            vec![("b".to_string(), 750.0), ("c".to_string(), 1050.0)]
        );
        assert!(phase_divider_xs(&phases[..1], 0.0, 10.0).is_empty());
    }
}
