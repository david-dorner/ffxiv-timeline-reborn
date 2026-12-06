//! Ephemeral per-viewer UI state: editor-view, zoom, view (hidden and collapsed slots),
//! row-size, column-width, simple-icon-size, coverage-markers, chip-layout,
//! boss-guides, appearance.
//!
//! PERSISTENCE: none of these is persisted, anywhere. Each is per-viewer, independent
//! of the timeline file (no schema bump) and of the timeline store, and resets to its
//! default on every app launch. There is no storage key/file for any of them; do not
//! add one. (Persisted prefs live in `crate::prefs`.)
//!
//! Each is a plain struct (`Default` = the initial state) with methods for the
//! state actions. The UI owns one instance of each (e.g. in a GPUI
//! model) and notifies observers after calling a mutator.

use std::collections::HashSet;

use super::timeline_constants::{
    clamp_zoom, DEFAULT_PX_PER_SEC, FALLBACK_MIN_PX_PER_SEC, ZOOM_BUTTON_FACTOR,
};
use crate::domain::types::{round_half_up, Phase, TimelineFile, DEFAULT_FIGHT_DURATION_SEC};

/// Rounds half up, then clamps to `[min, max]`, for the slider-backed stores.
/// A NaN input returns `None` (the caller keeps the current value). Infinities
/// clamp.
fn clamp_round(next: f64, min: f64, max: f64) -> Option<f64> {
    if next.is_nan() {
        return None;
    }
    Some(max.min(round_half_up(next)).max(min))
}

// ─── Phase focus ────────────────────────────────────────────────────────────

/// The `(start, end)` seconds of the focused phase, or `None` when nothing is
/// focused, there are no phases, or the focused id no longer exists. The first
/// phase starts at `-pre_pull_sec` (it owns the pre-pull lead-in) and the last
/// ends at `fight_end_sec`.
pub fn focused_phase_range(
    phases: &[Phase],
    focus_id: Option<&str>,
    fight_end_sec: f64,
    pre_pull_sec: f64,
) -> Option<(f64, f64)> {
    let id = focus_id?;
    let index = phases.iter().position(|p| p.id == id)?;
    let start = if index == 0 {
        -pre_pull_sec
    } else {
        phases[index].start_time
    };
    let end = phases
        .get(index + 1)
        .map_or(fight_end_sec, |next| next.start_time);
    Some((start, end))
}

// ─── Editor view ────────────────────────────────────────────────────────────

/// Ephemeral per-viewer toggle between the canvas ("advanced mode") and the Simple
/// Timeline View grid. Swaps only the editor-main content; the side panels stay
/// visible in both. Not part of the shareable timeline file; defaults to canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorView {
    #[default]
    Canvas,
    Simple,
}

impl EditorView {
    /// The string value (`"canvas"` / `"simple"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            EditorView::Canvas => "canvas",
            EditorView::Simple => "simple",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditorViewState {
    pub view: EditorView,
}

impl EditorViewState {
    pub fn set_view(&mut self, next: EditorView) {
        self.view = next;
    }
}

// ─── Zoom ───────────────────────────────────────────────────────────────────

/// Ephemeral UI state for the timeline canvas zoom level. Deliberately separate from
/// the timeline store: zoom is per-viewer, not part of the shareable timeline file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomState {
    pub px_per_sec: f64,
    /// Dynamic floor: `viewport_width / fight_duration_sec`. Recomputed by the canvas
    /// as the viewport resizes or the fight duration changes. Bootstraps to
    /// [`FALLBACK_MIN_PX_PER_SEC`] until the canvas measures itself.
    pub min_px_per_sec: f64,
}

impl Default for ZoomState {
    fn default() -> Self {
        ZoomState {
            px_per_sec: DEFAULT_PX_PER_SEC,
            min_px_per_sec: FALLBACK_MIN_PX_PER_SEC,
        }
    }
}

impl ZoomState {
    pub fn set_zoom(&mut self, next: f64) {
        self.px_per_sec = clamp_zoom(next, self.min_px_per_sec);
    }
    pub fn zoom_by(&mut self, factor: f64) {
        self.px_per_sec = clamp_zoom(self.px_per_sec * factor, self.min_px_per_sec);
    }
    pub fn zoom_in(&mut self) {
        self.px_per_sec = clamp_zoom(self.px_per_sec * ZOOM_BUTTON_FACTOR, self.min_px_per_sec);
    }
    pub fn zoom_out(&mut self) {
        self.px_per_sec = clamp_zoom(self.px_per_sec / ZOOM_BUTTON_FACTOR, self.min_px_per_sec);
    }
    pub fn reset(&mut self) {
        self.px_per_sec = clamp_zoom(DEFAULT_PX_PER_SEC, self.min_px_per_sec);
    }
    /// A non-finite or non-positive floor falls back to [`FALLBACK_MIN_PX_PER_SEC`];
    /// the current zoom is re-clamped against the new floor.
    pub fn set_min_px_per_sec(&mut self, next: f64) {
        let min = if next.is_finite() && next > 0.0 {
            next
        } else {
            FALLBACK_MIN_PX_PER_SEC
        };
        self.min_px_per_sec = min;
        self.px_per_sec = clamp_zoom(self.px_per_sec, min);
    }

    /// The derived values for the loaded timeline (`None` = no
    /// timeline: default fight duration, no pre-pull).
    pub fn metrics(&self, timeline: Option<&TimelineFile>) -> ZoomMetrics {
        let lane_duration_sec = timeline.map_or(DEFAULT_FIGHT_DURATION_SEC, |t| {
            t.metadata.fight_duration_sec
        });
        let start_sec = -timeline
            .and_then(|t| t.metadata.pre_pull_duration_sec)
            .unwrap_or(0.0);
        ZoomMetrics {
            px_per_sec: self.px_per_sec,
            lane_duration_sec,
            start_sec,
            lane_width_px: (lane_duration_sec - start_sec) * self.px_per_sec,
        }
    }

    /// [`metrics`](Self::metrics) narrowed to `range` (a focused phase's
    /// `(start, end)` seconds); the lane then spans only that range. `None` is
    /// the full fight.
    pub fn metrics_in(
        &self,
        timeline: Option<&TimelineFile>,
        range: Option<(f64, f64)>,
    ) -> ZoomMetrics {
        let full = self.metrics(timeline);
        let Some((start_sec, lane_duration_sec)) = range else {
            return full;
        };
        ZoomMetrics {
            px_per_sec: full.px_per_sec,
            lane_duration_sec,
            start_sec,
            lane_width_px: (lane_duration_sec - start_sec) * full.px_per_sec,
        }
    }
}

/// Zoom state plus the derived lane bounds: current px/s and the bounds. `start_sec` is
/// the timeline's Start (0, or negative when a Pre-pull section exists); every track
/// spans `[start_sec, lane_duration_sec]`, so a time t renders at
/// `(t - start_sec) * px_per_sec` and `lane_width_px` covers the full span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomMetrics {
    pub px_per_sec: f64,
    pub lane_duration_sec: f64,
    pub start_sec: f64,
    pub lane_width_px: f64,
}

// ─── Hidden slots ───────────────────────────────────────────────────────────

/// Ephemeral per-slot lane visibility. Visibility is per-viewer, not part of the
/// shareable timeline file. Mit math is unaffected: hidden lanes are visual-only;
/// their mits still mitigate. A collapsed lane keeps its header row (name and damage
/// chips) and folds its gauge and mit sub-lanes away; likewise visual-only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewState {
    pub hidden_slot_ids: HashSet<String>,
    pub collapsed_slot_ids: HashSet<String>,
}

impl ViewState {
    pub fn toggle_slot(&mut self, slot_id: &str) {
        if !self.hidden_slot_ids.remove(slot_id) {
            self.hidden_slot_ids.insert(slot_id.to_string());
        }
    }
    pub fn is_hidden(&self, slot_id: &str) -> bool {
        self.hidden_slot_ids.contains(slot_id)
    }
    pub fn toggle_collapsed(&mut self, slot_id: &str) {
        if !self.collapsed_slot_ids.remove(slot_id) {
            self.collapsed_slot_ids.insert(slot_id.to_string());
        }
    }
    pub fn is_collapsed(&self, slot_id: &str) -> bool {
        self.collapsed_slot_ids.contains(slot_id)
    }
    /// Unfolds a collapsed lane; returns whether it was collapsed.
    pub fn expand(&mut self, slot_id: &str) -> bool {
        self.collapsed_slot_ids.remove(slot_id)
    }
}

// ─── Row size ───────────────────────────────────────────────────────────────

/// Slider bounds for the canvas icon size in pixels. The bar and sub-lane min-height
/// derive from the icon so the three grow together: bar height = icon + 2, sub-lane
/// min-height = icon + 4. With auto-fit, sub-lanes can grow
/// past min-height when the roster is short; the bar stays at this size and centers
/// vertically.
pub const ICON_SIZE_MIN: f64 = 16.0;
pub const ICON_SIZE_MAX: f64 = 50.0;
/// The default ("Medium") size.
pub const ICON_SIZE_DEFAULT: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowSizeState {
    pub icon_size: f64,
}

impl Default for RowSizeState {
    fn default() -> Self {
        RowSizeState {
            icon_size: ICON_SIZE_DEFAULT,
        }
    }
}

/// Row-size dimensions derived from the icon size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowSizeDimensions {
    pub icon_size: f64,
    pub sub_lane_height: f64,
    pub mit_bar_height: f64,
    pub mit_icon_size: f64,
}

impl RowSizeState {
    /// Rounds (`round_half_up`) then clamps to `[ICON_SIZE_MIN, ICON_SIZE_MAX]`.
    pub fn set_icon_size(&mut self, next: f64) {
        if let Some(v) = clamp_round(next, ICON_SIZE_MIN, ICON_SIZE_MAX) {
            self.icon_size = v;
        }
    }

    pub fn dimensions(&self) -> RowSizeDimensions {
        RowSizeDimensions {
            icon_size: self.icon_size,
            sub_lane_height: self.icon_size + 4.0,
            mit_bar_height: self.icon_size + 2.0,
            mit_icon_size: self.icon_size,
        }
    }
}

// ─── Column width ───────────────────────────────────────────────────────────

/// Slider bounds for the Simple view's Slot-column width in pixels. This fixes the
/// pixel width of each job's mit column so adding chips wraps them onto new rows
/// (growing the cell's height) rather than widening the column.
pub const COLUMN_WIDTH_MIN: f64 = 48.0;
pub const COLUMN_WIDTH_MAX: f64 = 240.0;
pub const COLUMN_WIDTH_DEFAULT: f64 = 90.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnWidthState {
    pub column_width: f64,
}

impl Default for ColumnWidthState {
    fn default() -> Self {
        ColumnWidthState {
            column_width: COLUMN_WIDTH_DEFAULT,
        }
    }
}

impl ColumnWidthState {
    pub fn set_column_width(&mut self, next: f64) {
        if let Some(v) = clamp_round(next, COLUMN_WIDTH_MIN, COLUMN_WIDTH_MAX) {
            self.column_width = v;
        }
    }
}

// ─── Simple icon size ───────────────────────────────────────────────────────

/// Slider bounds for the Simple view's chip icon size in pixels. Default is 18.
pub const SIMPLE_ICON_SIZE_MIN: f64 = 16.0;
pub const SIMPLE_ICON_SIZE_MAX: f64 = 50.0;
pub const SIMPLE_ICON_SIZE_DEFAULT: f64 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpleIconSizeState {
    pub icon_size: f64,
}

impl Default for SimpleIconSizeState {
    fn default() -> Self {
        SimpleIconSizeState {
            icon_size: SIMPLE_ICON_SIZE_DEFAULT,
        }
    }
}

impl SimpleIconSizeState {
    pub fn set_icon_size(&mut self, next: f64) {
        if let Some(v) = clamp_round(next, SIMPLE_ICON_SIZE_MIN, SIMPLE_ICON_SIZE_MAX) {
            self.icon_size = v;
        }
    }
}

// ─── Coverage markers ───────────────────────────────────────────────────────

/// Toggle for Coverage marker visibility in the Simple view. When hidden, only each
/// instance's editable Home cell chip remains; the projection and mit math are
/// untouched: purely a display filter. Shown by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoverageMarkersState {
    pub show_coverage_markers: bool,
}

impl Default for CoverageMarkersState {
    fn default() -> Self {
        CoverageMarkersState {
            show_coverage_markers: true,
        }
    }
}

impl CoverageMarkersState {
    pub fn toggle_coverage_markers(&mut self) {
        self.show_coverage_markers = !self.show_coverage_markers;
    }
}

// ─── Chip layout ────────────────────────────────────────────────────────────

/// Where damage chips appear on the timeline canvas: interleaved inside each
/// player's header row (default), grouped above the mit canvas, or grouped below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipPosition {
    Top,
    #[default]
    Interleaved,
    Bottom,
}

impl ChipPosition {
    pub const ALL: [ChipPosition; 3] = [
        ChipPosition::Top,
        ChipPosition::Interleaved,
        ChipPosition::Bottom,
    ];

    /// The string value (`"top"` / `"interleaved"` / `"bottom"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            ChipPosition::Top => "top",
            ChipPosition::Interleaved => "interleaved",
            ChipPosition::Bottom => "bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChipLayoutState {
    pub position: ChipPosition,
}

impl ChipLayoutState {
    pub fn set_position(&mut self, next: ChipPosition) {
        self.position = next;
    }
}

// ─── Boss guides ────────────────────────────────────────────────────────────

/// Whether the faint vertical damage-guide lines (drawn at each boss hit's effect
/// time, running down through a player's mit sub-lanes) are painted. Hiding them
/// declutters the player lanes; the boss-lane pin stays. Visible by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BossGuidesState {
    pub visible: bool,
}

impl Default for BossGuidesState {
    fn default() -> Self {
        BossGuidesState { visible: true }
    }
}

impl BossGuidesState {
    pub fn set_visible(&mut self, next: bool) {
        self.visible = next;
    }
}

// ─── Appearance ─────────────────────────────────────────────────────────────

/// The colour set the whole app is drawn with (see `prefs::appearance` for the
/// stored choice, which may also be "follow the system").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceTheme {
    Light,
    #[default]
    Dark,
}

impl AppearanceTheme {
    /// The string value (`"light"` / `"dark"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            AppearanceTheme::Light => "light",
            AppearanceTheme::Dark => "dark",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::mit_library::get_mits_for_job;
    use crate::domain::job_hp::JobHpDefaults;
    use crate::domain::types::{DamageType, Job, PhaseKind, TargetPattern};
    use crate::persistence::serialize::serialize;
    use crate::state::timeline_store::{
        BossInstanceInput, BossTypeInput, MitInstanceInput, TimelineStore,
    };

    // ─── Editor view ────────────────────────────────────────────────────────

    fn timeline_json(store: &TimelineStore) -> String {
        let Some(tl) = store.timeline() else {
            panic!("expected a timeline");
        };
        serialize(tl)
    }

    #[test]
    fn defaults_to_the_canvas_view() {
        assert_eq!(EditorViewState::default().view, EditorView::Canvas);
    }

    #[test]
    fn toggling_canvas_simple_leaves_the_timeline_file_byte_identical_no_staging_no_apply_step() {
        let mut view = EditorViewState::default();
        let mut store = TimelineStore::new();
        store.new_timeline("toggle-test");
        // Populate real data so the equality check has something to protect: a job,
        // a boss type + instance, and a mit. The view choice lives in a separate
        // ephemeral state, so flipping it must not touch this serialized state.
        store.set_fight_duration(120.0);
        store.set_slot_job(0, Job::DRK.into(), &JobHpDefaults::default());
        let slot_id = store
            .timeline()
            .map(|t| t.roster[0].id.clone())
            .expect("expected slot 0 to exist");

        let boss_type_id = store
            .add_boss_ability_type(BossTypeInput {
                name: "Cleave".into(),
                base_damage: 80_000.0,
                damage_type: DamageType::Physical,
                target_pattern: TargetPattern::Raidwide,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            })
            .expect("boss type");
        store
            .add_boss_ability_instance(BossInstanceInput {
                type_id: boss_type_id,
                effect_time: 30.0,
                target_slot_ids: vec![],
                ..Default::default()
            })
            .expect("boss instance");

        let mit_type = get_mits_for_job(Job::DRK)[0];
        store
            .add_mitigation_instance(MitInstanceInput {
                type_id: mit_type.id.clone(),
                player_slot_id: slot_id,
                effect_time: 28.0,
                target_slot_ids: vec![],
                charge_row: None,
                parent_instance_id: None,
                held_duration_seconds: None,
            })
            .expect("mit instance");

        let before = timeline_json(&store);

        view.set_view(EditorView::Simple);
        view.set_view(EditorView::Canvas);
        view.set_view(EditorView::Simple);
        assert_eq!(view.view, EditorView::Simple);

        assert_eq!(timeline_json(&store), before);
    }

    // ─── Other states' defaults, clamps, transitions ────────────────────────

    #[test]
    fn zoom_defaults_clamps_and_transitions() {
        let mut z = ZoomState::default();
        assert_eq!(z.px_per_sec, 12.0);
        assert_eq!(z.min_px_per_sec, 1.0);
        z.zoom_in();
        assert_eq!(z.px_per_sec, 15.0);
        z.zoom_out();
        z.zoom_out();
        assert_eq!(z.px_per_sec, 12.0 / 1.25);
        z.set_zoom(1000.0);
        assert_eq!(z.px_per_sec, 80.0);
        z.set_zoom(0.0);
        assert_eq!(z.px_per_sec, 1.0);
        z.set_zoom(f64::NAN);
        assert_eq!(z.px_per_sec, 12.0); // non-finite -> max(default, min)
        z.zoom_by(1.1);
        assert!((z.px_per_sec - 13.2).abs() < 1e-9);
        z.reset();
        assert_eq!(z.px_per_sec, 12.0);
    }

    #[test]
    fn zoom_min_floor_reclamps_and_falls_back() {
        let mut z = ZoomState::default();
        z.set_min_px_per_sec(20.0);
        assert_eq!(z.min_px_per_sec, 20.0);
        assert_eq!(z.px_per_sec, 20.0); // 12 re-clamped up to the new floor
        z.set_zoom(5.0);
        assert_eq!(z.px_per_sec, 20.0);
        z.reset();
        assert_eq!(z.px_per_sec, 20.0);
        z.set_min_px_per_sec(f64::NAN);
        assert_eq!(z.min_px_per_sec, 1.0);
        z.set_min_px_per_sec(-3.0);
        assert_eq!(z.min_px_per_sec, 1.0);
        z.set_min_px_per_sec(0.0);
        assert_eq!(z.min_px_per_sec, 1.0);
    }

    #[test]
    fn zoom_metrics_use_the_default_duration_without_a_timeline() {
        let z = ZoomState::default();
        let m = z.metrics(None);
        assert_eq!(m.lane_duration_sec, 600.0);
        assert_eq!(m.start_sec, 0.0);
        assert_eq!(m.lane_width_px, 600.0 * 12.0);
    }

    #[test]
    fn zoom_metrics_widen_the_lane_for_a_pre_pull_section() {
        let mut store = TimelineStore::new();
        store.new_timeline("t");
        store.set_fight_duration(100.0);
        let mut tl = store.timeline().map(|t| (**t).clone()).expect("timeline");
        tl.metadata.pre_pull_duration_sec = Some(15.0);
        let m = ZoomState::default().metrics(Some(&tl));
        assert_eq!(m.lane_duration_sec, 100.0);
        assert_eq!(m.start_sec, -15.0);
        assert_eq!(m.lane_width_px, 115.0 * 12.0);
    }

    #[test]
    fn zoom_metrics_in_a_focused_range_span_only_that_range() {
        let mut tl = TimelineStore::new();
        tl.new_timeline("t");
        tl.set_fight_duration(300.0);
        let tl = tl.timeline().map(|t| (**t).clone()).expect("timeline");
        let z = ZoomState::default();
        assert_eq!(z.metrics_in(Some(&tl), None), z.metrics(Some(&tl)));
        let m = z.metrics_in(Some(&tl), Some((100.0, 160.0)));
        assert_eq!(m.start_sec, 100.0);
        assert_eq!(m.lane_duration_sec, 160.0);
        assert_eq!(m.lane_width_px, 60.0 * 12.0);
    }

    #[test]
    fn a_focused_range_sets_the_zoom_floor_from_its_own_span() {
        use crate::logic::canvas::min_px_per_sec_for_viewport;
        let (s, e) = (100.0, 160.0);
        let full = min_px_per_sec_for_viewport(1000.0, ChipPosition::Interleaved, 300.0, 0.0);
        let focused = min_px_per_sec_for_viewport(1000.0, ChipPosition::Interleaved, e, -s);
        assert!(focused.unwrap() > full.unwrap());
        let track = 1000.0 - crate::logic::canvas::label_region_px(ChipPosition::Interleaved);
        assert!((focused.unwrap() - track / 60.0).abs() < 1e-9);
    }

    #[test]
    fn view_toggles_hidden_slots() {
        let mut v = ViewState::default();
        assert!(!v.is_hidden("s1"));
        v.toggle_slot("s1");
        assert!(v.is_hidden("s1"));
        v.toggle_slot("s2");
        v.toggle_slot("s1");
        assert!(!v.is_hidden("s1"));
        assert!(v.is_hidden("s2"));
    }

    #[test]
    fn view_toggles_collapsed_slots_independently_of_hidden_ones() {
        let mut v = ViewState::default();
        assert!(!v.is_collapsed("s1"));
        v.toggle_collapsed("s1");
        v.toggle_collapsed("s2");
        assert!(v.is_collapsed("s1") && v.is_collapsed("s2"));
        assert!(!v.is_hidden("s1"));
        v.toggle_collapsed("s1");
        assert!(!v.is_collapsed("s1") && v.is_collapsed("s2"));
        v.toggle_slot("s2");
        assert!(v.is_hidden("s2") && v.is_collapsed("s2"));
    }

    #[test]
    fn expand_reports_whether_the_lane_was_collapsed() {
        let mut v = ViewState::default();
        assert!(!v.expand("s1"));
        v.toggle_collapsed("s1");
        assert!(v.expand("s1"));
        assert!(!v.is_collapsed("s1"));
        assert!(!v.expand("s1"));
    }

    #[test]
    fn row_size_rounds_clamps_and_derives_heights() {
        let mut r = RowSizeState::default();
        assert_eq!(r.icon_size, 24.0);
        r.set_icon_size(30.4);
        assert_eq!(r.icon_size, 30.0);
        r.set_icon_size(30.5);
        assert_eq!(r.icon_size, 31.0);
        r.set_icon_size(2.0);
        assert_eq!(r.icon_size, 16.0);
        r.set_icon_size(999.0);
        assert_eq!(r.icon_size, 50.0);
        r.set_icon_size(f64::NAN);
        assert_eq!(r.icon_size, 50.0); // NaN ignored
        r.set_icon_size(24.0);
        assert_eq!(
            r.dimensions(),
            RowSizeDimensions {
                icon_size: 24.0,
                sub_lane_height: 28.0,
                mit_bar_height: 26.0,
                mit_icon_size: 24.0
            }
        );
    }

    #[test]
    fn column_width_and_simple_icon_size_clamp() {
        let mut c = ColumnWidthState::default();
        assert_eq!(c.column_width, 90.0);
        c.set_column_width(10.0);
        assert_eq!(c.column_width, 48.0);
        c.set_column_width(1000.0);
        assert_eq!(c.column_width, 240.0);
        c.set_column_width(100.6);
        assert_eq!(c.column_width, 101.0);

        let mut s = SimpleIconSizeState::default();
        assert_eq!(s.icon_size, 18.0);
        s.set_icon_size(1.0);
        assert_eq!(s.icon_size, 16.0);
        s.set_icon_size(51.0);
        assert_eq!(s.icon_size, 50.0);
        s.set_icon_size(20.5);
        assert_eq!(s.icon_size, 21.0);
    }

    #[test]
    fn small_toggle_states_have_their_defaults() {
        let mut m = CoverageMarkersState::default();
        assert!(m.show_coverage_markers);
        m.toggle_coverage_markers();
        assert!(!m.show_coverage_markers);
        m.toggle_coverage_markers();
        assert!(m.show_coverage_markers);

        let mut c = ChipLayoutState::default();
        assert_eq!(c.position, ChipPosition::Interleaved);
        c.set_position(ChipPosition::Top);
        assert_eq!(c.position.as_str(), "top");

        let mut g = BossGuidesState::default();
        assert!(g.visible);
        g.set_visible(false);
        assert!(!g.visible);

        assert_eq!(AppearanceTheme::default(), AppearanceTheme::Dark);
        assert_eq!(AppearanceTheme::Light.as_str(), "light");
        assert_eq!(EditorView::Simple.as_str(), "simple");
    }

    // ─── Phase focus ────────────────────────────────────────────────────────

    fn phase(id: &str, start_time: f64) -> Phase {
        Phase {
            id: id.to_string(),
            start_time,
            name: id.to_string(),
            kind: PhaseKind::Phase,
        }
    }

    #[test]
    fn focused_phase_range_covers_first_middle_and_last_phases() {
        let phases = [phase("a", 0.0), phase("b", 60.0), phase("c", 150.0)];
        let range = |id| focused_phase_range(&phases, Some(id), 400.0, 10.0);
        assert_eq!(range("a"), Some((-10.0, 60.0)));
        assert_eq!(range("b"), Some((60.0, 150.0)));
        assert_eq!(range("c"), Some((150.0, 400.0)));
    }

    #[test]
    fn a_single_phase_spans_the_whole_fight() {
        let phases = [phase("a", 0.0)];
        assert_eq!(
            focused_phase_range(&phases, Some("a"), 300.0, 5.0),
            Some((-5.0, 300.0))
        );
    }

    #[test]
    fn focused_phase_range_is_none_without_a_matching_phase() {
        let phases = [phase("a", 0.0), phase("b", 60.0)];
        assert_eq!(focused_phase_range(&phases, None, 300.0, 5.0), None);
        assert_eq!(focused_phase_range(&phases, Some("gone"), 300.0, 5.0), None);
        assert_eq!(focused_phase_range(&[], Some("a"), 300.0, 5.0), None);
    }
}
