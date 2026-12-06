//! One roster slot's lane (header row with damage chips + its mit sub-lanes).
//! Called by `canvas/mod.rs`: `PlayerLane` once per slot in the interleaved layout,
//! `PlayerChipRow` / `SlotMitGroup` once per slot in the Top / Bottom layouts.
//!
//! Everything is driven by the cached evaluation (`damage_by_time` gives the chips and the
//! boss-hit guides, `per_instance` the bars); the sub-lanes are `mit_sub_lane.rs`, the chips
//! `damage_chip.rs`. The lane order and visibility of a job's mits come from
//! `logic::mit_lane_order` (the Mit lane layout preference); the job's gauge sub-lanes sit
//! above them.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyElement, App, FontWeight, Hsla, IntoElement, RenderOnce, SharedString,
    Window,
};

use ffxiv_timeline_core::{
    domain::types::{JobOrUnset, MitigationType, PlayerSlot},
    logic::{
        boss_lane::without_tank_buster_marks,
        canvas::{collapse_title, visible_slots},
        damage_chip::{slot_group_label, slot_label, DamageMark},
        gauge_sub_lane::GaugeLaneDef,
        mit_display::is_group_mitigation,
        mit_lane_order::{ordered_slot_gauges, ordered_slot_mits},
    },
};

use super::{
    damage_chip::DamageChip,
    frame::{sticky_layer, CanvasFrame, Sticky},
    gauge_sub_lane::GaugeSubLane,
    lane_model::LaneModel,
    mit_sub_lane::MitSubLane,
    palette::{z, CanvasPalette, LanePalette, GUTTER_WIDTH, LABEL_WIDTH, PLAYER_HEADER_ROW_HEIGHT},
    phase_dividers::PhaseDividers,
    pre_pull_shade::PrePullShade,
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::ButtonKind,
        controls::{AppButton, ButtonLook},
        shared::{job_color, JobIcon},
        theme::{self, rgb_hex},
    },
};

/// Width of the collapse toggle in the lane header. Fixed, so the toggle (or the spacer
/// that stands in for it on an unset slot) takes the same place in the expanded and the
/// collapsed state, whichever glyph it shows.
const TOGGLE_WIDTH: f32 = 24.0;

/// Content height of a 28px row (1px bottom border included in the 28px).
const ROW_CONTENT_HEIGHT: f32 = PLAYER_HEADER_ROW_HEIGHT - 1.0;
use super::palette::CHIP_LABEL_BG;

/// What a slot's lane shows, resolved from the shared state.
struct SlotView {
    /// The slot's index in the roster.
    index: usize,
    frame: CanvasFrame,
    model: Rc<LaneModel>,
    marks: Rc<Vec<DamageMark>>,
    mits: Vec<&'static MitigationType>,
    /// The gauge sub-lanes of the slot's job, shown above the mits.
    gauges: Vec<GaugeLaneDef>,
    /// The gauge and mit sub-lanes are folded away; the header row with the damage chips
    /// stays.
    collapsed: bool,
}

impl SlotView {
    /// Whether the slot has any sub-lane to show when expanded.
    fn has_sub_lanes(&self) -> bool {
        !self.mits.is_empty() || !self.gauges.is_empty()
    }

    /// Flex weight of the slot's sub-lanes in a Top / Bottom mit group: a gauge row is a
    /// full sub-lane high, like a mit sub-lane.
    fn sub_lane_weight(&self) -> f32 {
        (self.mits.len() + self.gauges.len()) as f32
    }
}

fn slot_view(slot: &PlayerSlot, index: usize, cx: &mut App) -> Option<SlotView> {
    let frame = CanvasFrame::get(cx);
    // Damage marks and sub-lanes are derived once per document.
    let model = LaneModel::current(cx)?;
    let mut marks = model.marks(index);
    // The slot's mits in the Mit lane layout order, and its visible gauges.
    let (mut mits, mut gauges, collapsed, group_only, hide_busters) = {
        let app = AppState::get(cx).read(cx);
        let view = app.view();
        (
            ordered_slot_mits(slot.job, app.mit_lane_layout()),
            ordered_slot_gauges(slot.job, app.mit_lane_layout()),
            view.lanes.is_collapsed(&slot.id),
            view.group_mitigation_only,
            view.hide_tank_busters,
        )
    };
    if group_only {
        mits.retain(|ty| is_group_mitigation(ty));
        gauges.clear();
    }
    if hide_busters {
        let tl = model.timeline();
        marks = Rc::new(without_tank_buster_marks(
            &marks,
            &tl.boss_ability_instances,
            &tl.boss_ability_types,
        ));
    }
    Some(SlotView {
        index,
        frame,
        model,
        marks,
        mits,
        gauges,
        collapsed,
    })
}

/// The chevron button that folds a slot's mit sub-lanes away and back; styled like the
/// roster's Hide / Show toggle.
fn collapse_toggle(slot: &PlayerSlot, collapsed: bool, tag: &str, cx: &App) -> AppButton {
    let state = AppState::get(cx);
    let slot_id = slot.id.clone();
    AppButton::new(
        SharedString::from(format!("lane-collapse-{tag}-{}", slot.id)),
        ButtonLook::Kind(ButtonKind::SlotVisibility),
    )
    .label(if collapsed { "\u{25b8}" } else { "\u{25be}" })
    .width(TOGGLE_WIDTH)
    .tooltip_live({
        let slot_id = slot.id.clone();
        move |cx| {
            let collapsed = AppState::get(cx)
                .read(cx)
                .view()
                .lanes
                .is_collapsed(&slot_id);
            collapse_title(collapsed).into()
        }
    })
    .on_click(move |_, _, cx| {
        state.update(cx, |s, cx| {
            s.update_view(cx, |v| v.lanes.toggle_collapsed(&slot_id));
        });
    })
}

/// The sub-lanes of a slot: the `GaugeSubLane`s, then the `MitSubLane`s in the Mit lane
/// layout order. None while the lane is collapsed.
fn sub_lanes(slot: &PlayerSlot, v: &SlotView) -> Vec<AnyElement> {
    if v.collapsed {
        return Vec::new();
    }
    let mit_count = v.mits.len();
    let gauge_count = v.gauges.len();
    let gauges = v.gauges.iter().enumerate().map(|(i, lane)| {
        GaugeSubLane::new(
            slot.clone(),
            v.index,
            lane.clone(),
            v.model.clone(),
            v.marks.clone(),
            mit_count == 0 && i + 1 == gauge_count,
        )
        .into_any_element()
    });
    let mits = v.mits.iter().enumerate().map(|(i, mt)| {
        MitSubLane::new(
            slot.clone(),
            mt,
            v.model.clone(),
            v.marks.clone(),
            i + 1 == mit_count,
        )
        .into_any_element()
    });
    gauges.chain(mits).collect()
}

/// The black chip track.
fn chip_track(slot: &PlayerSlot, v: &SlotView) -> gpui::Div {
    let frame = &v.frame;
    let unset = slot.job == JobOrUnset::Unset;
    let mut track = div()
        .relative()
        .flex_none()
        .w(px(frame.width()))
        .h(px(ROW_CONTENT_HEIGHT))
        .bg(frame.palette.player_header_track_bg)
        .child(PrePullShade::new())
        .child(PhaseDividers::new());
    if !unset {
        for m in v.marks.iter() {
            // A chip is 64px wide, centred on its second.
            if !frame.is_visible(frame.x_of(m.effect_time), 40.0) {
                continue;
            }
            track = track.child(DamageChip::new(
                m.clone(),
                slot.id.clone(),
                frame.px_per_sec,
                frame.start_sec,
            ));
        }
    }
    track
}

/// The job-tinted gutter column carrying the 18px job icon.
fn gutter_box(slot: &PlayerSlot, p: &CanvasPalette, height: Option<f32>) -> gpui::Div {
    let unset = slot.job == JobOrUnset::Unset;
    div()
        .w(px(GUTTER_WIDTH))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(if unset {
            p.gutter_bg
        } else {
            job_color(slot.job)
        })
        .border_r_1()
        .border_color(p.gutter_border)
        .when(unset, |d| d.opacity(0.55))
        .when_some(height, |d, h| d.h(px(h)))
}

fn job_gutter_icon(slot: &PlayerSlot, title: &str, tag: &str) -> JobIcon {
    JobIcon::new(
        SharedString::from(format!("gutter-icon-{tag}-{}", slot.id)),
        slot.job,
    )
    .size(px(18.0))
    .title(title.to_string())
}

/// A flex item that grows by `grow`, never shrinks and has a zero or auto basis; `Styled` has
/// no helper for it.
fn flex_grow_n(mut d: gpui::Div, grow: f32, basis_zero: bool) -> gpui::Div {
    let style = d.style();
    style.flex_grow = Some(grow);
    style.flex_shrink = Some(0.0);
    if basis_zero {
        style.flex_basis = Some(px(0.0).into());
    }
    d
}

// ─── PlayerLane (interleaved) ───────────────────────────────────────────────

#[derive(IntoElement)]
pub struct PlayerLane {
    pub slot: PlayerSlot,
    pub index: usize,
}

impl PlayerLane {
    pub fn new(slot: PlayerSlot, index: usize) -> Self {
        Self { slot, index }
    }
}

impl RenderOnce for PlayerLane {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("PlayerLane");
        let Some(v) = slot_view(&self.slot, self.index, cx) else {
            return div().into_any_element();
        };
        let slot = &self.slot;
        let p = v.frame.palette;
        let lp = LanePalette::of(p.light);
        let unset = slot.job == JobOrUnset::Unset;
        let label = slot_label(slot);

        // An assigned slot's label takes the job colour; an unset one takes the generic
        // label colours.
        let (label_bg, label_text): (Hsla, Hsla) = if unset {
            (p.label_bg, p.label_text)
        } else {
            (job_color(slot.job), lp.player_label_text)
        };
        let label_box = div()
            .w(px(LABEL_WIDTH))
            .h(px(ROW_CONTENT_HEIGHT))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_start()
            .gap(theme::rem(0.4))
            .px(theme::rem(0.5))
            .bg(label_bg)
            .border_r_1()
            .border_color(p.label_border)
            .text_size(theme::rem(0.78))
            .text_color(label_text)
            .font_weight(FontWeight::BOLD)
            .child(if unset {
                div().w(px(TOGGLE_WIDTH)).flex_none().into_any_element()
            } else {
                collapse_toggle(slot, v.collapsed, "lane", cx).into_any_element()
            })
            .child(
                JobIcon::new(
                    SharedString::from(format!("lane-icon-{}", slot.id)),
                    slot.job,
                )
                .size(px(22.0))
                .title(label.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label),
            );

        let header = div()
            .flex()
            .flex_row()
            .flex_none()
            .h(px(PLAYER_HEADER_ROW_HEIGHT))
            .border_b_1()
            .border_color(p.player_header_border)
            .child(sticky_layer(z::LABEL, Sticky::X, label_box))
            .child(chip_track(slot, &v));

        // Grow equally with a zero basis so the lanes share the free height equally; a
        // collapsed lane keeps its header height.
        flex_grow_n(
            div().flex().flex_col(),
            if v.collapsed { 0.0 } else { 1.0 },
            !v.collapsed,
        )
        .border_b_1()
        .border_color(p.row_border)
        .when(unset, |d| d.opacity(lp.unset_opacity))
        .child(header)
        .children(if unset {
            Vec::new()
        } else {
            sub_lanes(slot, &v)
        })
        .into_any_element()
    }
}

// ─── PlayerChipRow (Top / Bottom chip section) ──────────────────────────────

/// One slot's row of the Top / Bottom chip section. `canvas/mod.rs` wraps the rows in the
/// chip section (it owns the 10px boss-coloured border) and places the section above / below
/// the mit canvas.
#[derive(IntoElement)]
pub struct PlayerChipRow {
    pub slot: PlayerSlot,
    pub index: usize,
}

impl PlayerChipRow {
    pub fn new(slot: PlayerSlot, index: usize) -> Self {
        Self { slot, index }
    }
}

impl RenderOnce for PlayerChipRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("PlayerChipRow");
        let Some(v) = slot_view(&self.slot, self.index, cx) else {
            return div().into_any_element();
        };
        let slot = &self.slot;
        let p = v.frame.palette;
        let lp = LanePalette::of(p.light);
        let unset = slot.job == JobOrUnset::Unset;
        let label = slot_label(slot);

        let gutter = gutter_box(slot, &p, Some(ROW_CONTENT_HEIGHT))
            .id(SharedString::from(format!("chip-gutter-{}", slot.id)))
            .block_mouse_except_scroll()
            .child(job_gutter_icon(slot, &label, "chip"));
        // The empty 140px label cell (dark in both appearances).
        let chip_label = div()
            .w(px(LABEL_WIDTH))
            .h(px(ROW_CONTENT_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .px(theme::rem(0.5))
            .bg(rgb_hex(CHIP_LABEL_BG))
            .border_r_1()
            .border_color(p.label_border)
            .when(!unset, |d| {
                d.child(collapse_toggle(slot, v.collapsed, "chip", cx))
            });

        div()
            .flex()
            .flex_row()
            .flex_none()
            .h(px(PLAYER_HEADER_ROW_HEIGHT))
            .border_b_1()
            .border_color(lp.chip_row_border)
            .when(unset, |d| d.opacity(lp.unset_opacity))
            .child(sticky_layer(z::GUTTER_RULER, Sticky::X, gutter))
            .child(sticky_layer(z::LABEL, Sticky::X, chip_label))
            .child(chip_track(slot, &v))
            .into_any_element()
    }
}

// ─── SlotMitGroup (Top / Bottom mit canvas) ─────────────────────────────────

/// One slot's mit sub-lanes with its job gutter, a child of the Top / Bottom mit canvas
/// (`canvas/mod.rs` owns that column).
#[derive(IntoElement)]
pub struct SlotMitGroup {
    pub slot: PlayerSlot,
    pub index: usize,
}

impl SlotMitGroup {
    pub fn new(slot: PlayerSlot, index: usize) -> Self {
        Self { slot, index }
    }
}

impl RenderOnce for SlotMitGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("SlotMitGroup");
        let Some(v) = slot_view(&self.slot, self.index, cx) else {
            return div().into_any_element();
        };
        // A slot without sub-lanes (unset, every mit and gauge hidden, or collapsed) is absent
        // from the mit canvas.
        if !v.has_sub_lanes() || v.collapsed {
            return div().into_any_element();
        }
        let slot = &self.slot;
        let p = v.frame.palette;
        let label = slot_group_label(slot);

        // The 4px separator sits on every group that has a group before it (slots without
        // sub-lanes render nothing).
        let has_previous = {
            let app = AppState::get(cx).read(cx);
            match app.timeline() {
                Some(tl) => visible_slots(&tl.roster, &app.view().lanes.hidden_slot_ids)
                    .into_iter()
                    .filter(|(i, _)| *i < self.index)
                    .any(|(_, s)| {
                        !app.view().lanes.is_collapsed(&s.id)
                            && (!ordered_slot_mits(s.job, app.mit_lane_layout()).is_empty()
                                || !ordered_slot_gauges(s.job, app.mit_lane_layout()).is_empty())
                    }),
                None => false,
            }
        };

        // The gutter spans the group's height (a stretched flex item).
        let gutter = gutter_box(slot, &p, None)
            .id(SharedString::from(format!("slot-gutter-{}", slot.id)))
            .block_mouse_except_scroll()
            .child(job_gutter_icon(slot, &label, "group"));

        let rows = div()
            .flex()
            .flex_col()
            .flex_auto()
            .min_w_0()
            .children(sub_lanes(slot, &v));

        // Grows in proportion to the sub-lane count; never shrinks; auto basis.
        flex_grow_n(div().flex().flex_row(), v.sub_lane_weight(), false)
            .when(has_previous, |d| {
                d.border_t(px(4.0)).border_color(p.slot_group_border)
            })
            .child(sticky_layer(z::GUTTER_RULER, Sticky::X, gutter))
            .child(rows)
            .into_any_element()
    }
}
