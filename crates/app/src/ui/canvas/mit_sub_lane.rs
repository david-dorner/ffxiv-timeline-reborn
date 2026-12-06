//! One (player slot, mit type) sub-lane. Called by `player_lane.rs`.
//!
//! A sub-lane is `[sticky label][charge-row tracks]`: one track per charge of the mit
//! (`max_charges`), each its own placement strip with the hover ghost, the click-to-place
//! gesture, the shared-recast bands, the boss-hit guides and the [`MitBar`]s of the row.
//! Legality (charge-row bucketing, blockers, partner windows) is `domain::placement`;
//! a card lane is also refused where the card is not in hand, and shows the stretches
//! in which it is.
//!
//! The ghost ([`Ghost`]) is what a click would do at the second under the pointer: place
//! a cast, cast again inside a selected bar, add a child or follow-up to a selected
//! parent, or (in a card lane) be refused with the reason. The track writes it while the
//! pointer is over free ground, a bar writes it while the pointer is over its open part.
//!
//! The mit jump (Conflicts panel "go to") is handled here, not in the bar:
//! a bar far outside the viewport is not built (culling), so the lane that owns the mit
//! scrolls its x into view and plays the flash; the bar only draws the ring it is handed.

use std::{cell::Cell, collections::HashSet, rc::Rc, time::Instant};

use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, Bounds, ClickEvent, Entity,
    MouseMoveEvent, Pixels, RenderOnce, SharedString, Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    domain::{
        placement::{legal_row_placement, SubLanePlacement},
        types::{
            instance_active_duration_seconds, JobOrUnset, MitigationInstance, MitigationType,
            PlayerSlot,
        },
    },
    logic::{
        damage_chip::DamageMark, mit_sub_lane::draw_ghost_label,
        timeline_constants::seconds_to_timecode,
    },
    state::timeline_store::MitInstanceInput,
};

use super::{
    frame::{gridlines, pill_flips, sticky_layer, CanvasFrame, Sticky},
    lane_model::{CardHand, LaneModel},
    mit_bar::{self, MitBar},
    palette::{bar, placement_ghost, z},
    phase_dividers::PhaseDividers,
    pre_pull_shade::PrePullShade,
    sub_lane_label::label_box,
};
use crate::{
    app::state::AppState,
    ui::{
        anim,
        icons::mit_icon,
        shared::job_ink,
        theme::{self, rgb_hex, rgba_hex},
    },
};

/// A generous width of one character of a ghost's words, and the padding around them.
const LABEL_CHAR_PX: f32 = 6.6;
const LABEL_PAD_PX: f32 = 16.0;
/// Inset of the hover ghost from the top and bottom of the track.
const GHOST_INSET: f32 = 2.0;
/// Height of a shared-cooldown band.
const SHARED_CD_HEIGHT: f32 = 13.0;
/// Pixels past the visible track in which bars / bands are still built.
const CULL_EXTRA: f32 = 40.0;
/// Pixels above and below the scroll viewport in which a track still builds its content.
const V_CULL_MARGIN: f32 = 100.0;

/// Whether a track whose last measured content-space span is `(top, bottom)` lies outside the
/// scroll viewport of `frame`. An unmeasured track (`(0, 0)`) counts as visible.
fn above_or_below_viewport(frame: &CanvasFrame, (top, bottom): (f32, f32)) -> bool {
    bottom > top
        && (bottom < frame.scroll_y - V_CULL_MARGIN
            || top > frame.scroll_y + f32::from(frame.viewport.height) + V_CULL_MARGIN)
}

#[derive(IntoElement)]
pub struct MitSubLane {
    pub slot: PlayerSlot,
    pub mit_type: &'static MitigationType,
    pub model: Rc<LaneModel>,
    pub damage_marks: Rc<Vec<DamageMark>>,
    /// The last sub-lane of a slot has no bottom border.
    pub last: bool,
}

impl MitSubLane {
    pub fn new(
        slot: PlayerSlot,
        mit_type: &'static MitigationType,
        model: Rc<LaneModel>,
        damage_marks: Rc<Vec<DamageMark>>,
        last: bool,
    ) -> Self {
        Self {
            slot,
            mit_type,
            model,
            damage_marks,
            last,
        }
    }
}

/// What a click at the second under the pointer would do.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ghost {
    pub sec: f64,
    pub kind: GhostKind,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum GhostKind {
    /// A new cast on free ground; a Draw says which cards it puts in hand.
    Place { label: Option<String> },
    /// Another cast inside a selected bar.
    Again { label: String },
    /// A child or follow-up of a selected parent bar, in charge row `row`.
    Child {
        type_id: String,
        name: String,
        row: u32,
        label: String,
    },
    /// A card that is not in hand: the reason.
    Refused { message: String },
}

impl Ghost {
    /// A ghost over a bar: the click casts again or adds a child there.
    pub fn over_bar(&self) -> bool {
        matches!(self.kind, GhostKind::Again { .. } | GhostKind::Child { .. })
    }
}

/// What a bar needs of its row to show the ghost over its open part and to place from it.
#[derive(Clone)]
pub(super) struct RowCtl {
    pub ui: Entity<RowUi>,
    /// Window bounds of the track, last paint.
    pub track: Rc<Cell<Bounds<Pixels>>>,
    /// The second at which a new cast of the lane can be made, if any.
    pub legal: Rc<dyn Fn(f64) -> Option<f64>>,
    pub placement: Rc<SubLanePlacement>,
    pub row_idx: usize,
}

impl RowCtl {
    /// Drops a ghost that a bar wrote (the pointer went onto something that is not the
    /// bar's open part); the track's own ghost stays.
    pub fn clear_bar_ghost(&self, cx: &mut App) {
        self.ui.update(cx, |u, cx| {
            if u.hover.as_ref().is_some_and(Ghost::over_bar) {
                u.hover = None;
                cx.notify();
            }
        });
    }

    /// Writes `next` as the row's ghost.
    pub fn set_ghost(&self, next: Option<Ghost>, cx: &mut App) {
        self.ui.update(cx, |u, cx| {
            if u.hover != next {
                u.hover = next;
                cx.notify();
            }
        });
    }
}

/// Adds a placement; `None` when the store refused it (instance cap). The id of the new
/// placement otherwise.
pub(super) fn add_cast(cx: &mut App, input: MitInstanceInput) -> Option<String> {
    AppState::get(cx).update(cx, |s, cx| {
        s.edit(cx, |store, _| store.add_mitigation_instance(input))
            .ok()
    })
}

/// Per charge-row interaction state.
pub(super) struct RowUi {
    /// What a click at the pointer would do.
    pub hover: Option<Ghost>,
    /// Window bounds of the track, last paint.
    track: Rc<Cell<Bounds<Pixels>>>,
    /// Content-space `(top, bottom)` of the track, last paint (the scroll target rows).
    content_y: Rc<Cell<(f32, f32)>>,
    /// `MitJump::generation` already handled by this row.
    seen_jump: u64,
    /// The running flash: the instance id and its start.
    flash: Option<(String, Instant)>,
}

impl RenderOnce for MitSubLane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("MitSubLane");
        let frame = CanvasFrame::get(cx);
        let p = frame.palette;
        let ty = self.mit_type;
        let (dims, jump, group_only) = {
            let app = AppState::get(cx).read(cx);
            (
                app.view().row_size.dimensions(),
                app.mit_jump().cloned(),
                app.view().group_mitigation_only,
            )
        };
        let model = self.model.clone();
        let (timeline, evaluation) = (model.timeline().clone(), model.evaluation().clone());
        let all_mits = &timeline.mitigation_instances;
        // With the Group mitigation filter on, casts that only land on their caster hide.
        let hidden = if group_only {
            model.non_group_mit_ids()
        } else {
            Default::default()
        };
        let lane_key = format!("{}-{}", self.slot.id, ty.id);

        // Legality for this sub-lane, resolved once per document.
        let lane = model.lane(&self.slot, ty);
        let placement = lane.placement.clone();
        let partner_instances = lane.partner_instances.clone();
        let layouts = lane.layouts(
            &frame,
            ty,
            &timeline,
            &evaluation,
            dims.mit_bar_height as f32,
        );

        // The label is pinned at the left edge of the scroll viewport, above the tracks.
        let label = label_box(window, cx, &p, ty, &lane_key, dims.mit_icon_size as f32)
            .id(SharedString::from(format!("sub-lane-label-{lane_key}")))
            .block_mouse_except_scroll()
            .tooltip({
                let name = ty.name.clone();
                move |window, cx| Tooltip::new(name.clone()).build(window, cx)
            });

        // ── Charge rows ──
        let rows = placement.rows.len();
        let mut stack = div().flex().flex_col().flex_auto().min_w_0();
        for (row_idx, row_instances) in lane.rows.iter().enumerate() {
            let track = charge_row(
                RowCtx {
                    frame: &frame,
                    slot: &self.slot,
                    ty,
                    placement: &placement,
                    partner_instances: &partner_instances,
                    damage_marks: &self.damage_marks,
                    row_idx,
                    row_instances,
                    layouts: &layouts[row_idx],
                    card: lane.card.as_ref(),
                    icon_size: dims.mit_icon_size as f32,
                    model: &model,
                    all_mits,
                    roster: &timeline.roster,
                    jump: jump.as_ref(),
                    lane_key: &lane_key,
                    border_below: ty.max_charges > 1 && row_idx + 1 < rows,
                    hidden: &hidden,
                },
                window,
                cx,
            );
            stack = stack.child(track);
        }

        let min_h = dims.sub_lane_height as f32 * ty.max_charges.max(1) as f32;
        div()
            .flex()
            .flex_row()
            .flex_auto()
            .flex_shrink_0()
            .min_h(px(min_h))
            .when(!self.last, |d| {
                d.border_b_1().border_color(p.sub_lane_border)
            })
            .child(sticky_layer(z::LABEL, Sticky::X, label))
            .child(stack)
            .into_any_element()
    }
}

struct RowCtx<'a> {
    frame: &'a CanvasFrame,
    slot: &'a PlayerSlot,
    ty: &'static MitigationType,
    placement: &'a Rc<ffxiv_timeline_core::domain::placement::SubLanePlacement>,
    partner_instances: &'a Rc<Vec<MitigationInstance>>,
    /// Casts left off the lane by the Group mitigation filter.
    hidden: &'a HashSet<String>,
    damage_marks: &'a Rc<Vec<DamageMark>>,
    row_idx: usize,
    row_instances: &'a Rc<Vec<MitigationInstance>>,
    /// The layout of each of `row_instances` at rest.
    layouts: &'a [Rc<mit_bar::BarLayout>],
    /// Set when the lane plays a card of the slot.
    card: Option<&'a Rc<CardHand>>,
    /// The Timeline icon size.
    icon_size: f32,
    model: &'a LaneModel,
    all_mits: &'a [MitigationInstance],
    roster: &'a [PlayerSlot],
    jump: Option<&'a crate::app::state::MitJump>,
    lane_key: &'a str,
    border_below: bool,
}

/// One charge-row track.
fn charge_row(c: RowCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let frame = c.frame;
    let p = frame.palette;
    let ty = c.ty;
    let (px_per_sec, lane_duration, start_sec) =
        (frame.px_per_sec, frame.lane_duration_sec, frame.start_sec);
    let key = SharedString::from(format!("sub-lane-row-{}-{}", c.lane_key, c.row_idx));
    let ui = window.use_keyed_state(key.clone(), cx, {
        let seen = c.jump.map_or(0, |j| j.generation);
        move |_, _| RowUi {
            hover: None,
            track: Rc::new(Cell::new(Bounds::default())),
            content_y: Rc::new(Cell::new((0.0, 0.0))),
            seen_jump: seen,
            flash: None,
        }
    });

    // The mit jump: this row owns the target when it is one of its bars or a child on one.
    let (track_cell, content_y_cell, hover, flash) = {
        let u = ui.read(cx);
        (
            u.track.clone(),
            u.content_y.clone(),
            u.hover.clone(),
            u.flash.clone(),
        )
    };
    let mut flash = flash;
    if let Some(j) = c.jump {
        let seen = ui.read(cx).seen_jump;
        if j.generation != seen {
            let target_t = c
                .row_instances
                .iter()
                .find(|m| m.id == j.mit_id)
                .map(|m| (m, true))
                .or_else(|| {
                    let child = c.all_mits.iter().find(|m| m.id == j.mit_id)?;
                    let parent_id = child.parent_instance_id.as_deref()?;
                    c.row_instances
                        .iter()
                        .find(|m| m.id == parent_id)
                        .map(|_| (child, false))
                });
            if let Some((target, is_bar)) = target_t {
                let x = if is_bar {
                    match c.row_instances.iter().position(|m| m.id == target.id) {
                        Some(i) => c.layouts[i].left + c.layouts[i].total_w / 2.0,
                        None => frame.x_of(target.effect_time),
                    }
                } else {
                    frame.x_of(target.effect_time)
                };
                let (top, bottom) = content_y_cell.get();
                frame.scroll_marker_into_view(window, x, top, bottom);
                flash = Some((j.mit_id.clone(), Instant::now()));
            }
            let generation = j.generation;
            let flash_now = flash.clone();
            ui.update(cx, |u, _| {
                u.seen_jump = generation;
                u.flash = flash_now;
            });
        }
    }
    let flash_strength = flash.as_ref().and_then(|(id, started)| {
        let elapsed = started.elapsed().as_secs_f32();
        let total = theme::FLASH_MS as f32 / 1000.0;
        if elapsed >= total {
            return None;
        }
        window.request_animation_frame();
        Some((id.clone(), anim::flash_animation().sample(elapsed / total)))
    });

    // Mits may sit anywhere in [start, End] where the row is free (and, for a card, where
    // it is in hand).
    let placement = c.placement.clone();
    let row_idx = c.row_idx;
    let place_ghost: Rc<dyn Fn(f64) -> Option<Ghost>> = Rc::new({
        let placement = placement.clone();
        let card = c.card.cloned();
        let (timeline, evaluation) = (c.model.timeline().clone(), c.model.evaluation().clone());
        let slot = c.slot.clone();
        move |raw: f64| {
            if raw < start_sec
                || raw > lane_duration
                || !legal_row_placement(&placement, row_idx, raw)
            {
                return None;
            }
            let refusal = card
                .as_ref()
                .and_then(|card| card.lane.refusal(&timeline, &evaluation, raw));
            let kind = match refusal {
                Some(message) => GhostKind::Refused { message },
                None => GhostKind::Place {
                    label: draw_ghost_label(&timeline, &evaluation, &slot, ty, raw),
                },
            };
            Some(Ghost { sec: raw, kind })
        }
    });
    let legal: Rc<dyn Fn(f64) -> Option<f64>> = {
        let place_ghost = place_ghost.clone();
        Rc::new(move |raw| {
            place_ghost(raw)
                .filter(|g| matches!(g.kind, GhostKind::Place { .. }))
                .map(|g| g.sec)
        })
    };

    // ── Track: gridlines, shade, dividers, guides, shared-cd, ghost, bars ──
    let lane_w = frame.width();
    let visible = frame.visible();
    // A track scrolled out of view keeps its box but builds none of its content (it is all
    // absolutely positioned, so the layout is unchanged); bars that are busy stay.
    let off_screen = above_or_below_viewport(frame, content_y_cell.get());
    let mut track = div()
        .id(key)
        .relative()
        .flex_1()
        .min_h_0()
        .w(px(lane_w))
        .bg(p.sub_lane_track_bg)
        .when(
            hover
                .as_ref()
                .is_some_and(|g| matches!(g.kind, GhostKind::Refused { .. })),
            |d| d.cursor_not_allowed(),
        )
        .when(
            !hover
                .as_ref()
                .is_some_and(|g| matches!(g.kind, GhostKind::Refused { .. })),
            |d| d.cursor_crosshair(),
        )
        .when(c.border_below, |d| {
            d.border_b_1().border_color(p.sub_lane_border)
        })
        .child({
            let (measure_frame, check_frame) = (frame.clone(), frame.clone());
            let track_cell = track_cell.clone();
            let content_y_measured = content_y_cell.clone();
            let content_y_checked = content_y_cell.clone();
            canvas(
                move |bounds, _, _| {
                    track_cell.set(bounds);
                    let (_, top) = measure_frame.window_to_content(bounds.origin);
                    content_y_measured.set((top, top + f32::from(bounds.size.height)));
                },
                // The track moved into or out of view since it was built (a layout change):
                // build it again with its new position.
                move |_, _, window, _| {
                    if above_or_below_viewport(&check_frame, content_y_checked.get()) != off_screen
                    {
                        window.request_animation_frame();
                    }
                },
            )
            .absolute()
            .size_full()
        })
        .when(!off_screen, |t| {
            t.child(gridlines(frame))
                .child(PrePullShade::new())
                .child(PhaseDividers::new())
        });

    // A card lane: the stretches in which the card is in hand.
    if let Some(card) = c.card.filter(|_| !off_screen) {
        let ink = job_ink(JobOrUnset::Job(ty.job));
        let visible = frame.visible();
        for &(from, to) in &card.spans {
            let left = frame.x_of(from.max(start_sec));
            let width = ((to.min(lane_duration) - from.max(start_sec)) * px_per_sec) as f32;
            if width <= 0.0
                || left > visible.end + CULL_EXTRA
                || left + width < visible.start - CULL_EXTRA
            {
                continue;
            }
            track = track.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(left))
                    .w(px(width))
                    .bg(ink.opacity(if p.light { 0.12 } else { 0.08 }))
                    .border_l_1()
                    .border_r_1()
                    .border_color(ink.opacity(0.35)),
            );
        }
    }

    if frame.boss_guides && !off_screen {
        for m in c.damage_marks.iter() {
            let x = frame.x_of(m.effect_time);
            if !frame.is_visible(x, 4.0) {
                continue;
            }
            let selected = frame.is_selected_hit(m.effect_time);
            let (colour, glow) = if selected {
                (p.marker_selected_ring, Some(selected_glow(&p)))
            } else if m.lethal {
                (p.damage_guide_lethal, Some(lethal_glow()))
            } else {
                (p.damage_guide, None)
            };
            track = track.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(x - if selected { 0.5 } else { 0.0 }))
                    .w(px(if selected { 2.0 } else { 1.0 }))
                    .bg(colour)
                    .when_some(glow, |d, g| d.shadow(vec![g])),
            );
        }
    }

    let lane_pal = super::palette::LanePalette::of(p.light);
    for (partner, window_) in c
        .partner_instances
        .iter()
        .zip(c.placement.partner_windows.iter())
        .filter(|_| !off_screen)
    {
        let _ = partner;
        let left_sec = start_sec.max(window_.start_sec);
        let width_sec = (window_.end_sec.min(lane_duration) - left_sec).max(0.0);
        if width_sec <= 0.0 {
            continue;
        }
        let left = ((left_sec - start_sec) * px_per_sec) as f32;
        let width = (width_sec * px_per_sec) as f32;
        if left > visible.end + CULL_EXTRA || left + width < visible.start - CULL_EXTRA {
            continue;
        }
        track = track.child(
            mit_bar::cooldown_fill(&lane_pal)
                .absolute()
                .left(px(left))
                .top(relative(0.5))
                .mt(px(-SHARED_CD_HEIGHT / 2.0 + mit_bar::SNAP_UP))
                .w(px(width))
                .h(px(SHARED_CD_HEIGHT))
                .border_1()
                .rounded(px(theme::RADIUS_SM)),
        );
    }

    // Bars. A bar outside the viewport is not built unless it is busy (dragging, picker open).
    let row_ctl = RowCtl {
        ui: ui.clone(),
        track: track_cell.clone(),
        legal: legal.clone(),
        placement: placement.clone(),
        row_idx,
    };
    for (inst, rest) in c.row_instances.iter().zip(c.layouts) {
        let (left, width) = (rest.left, rest.total_w);
        crate::ui::perf::count("n_bars_seen");
        if c.hidden.contains(&inst.id) {
            continue;
        }
        let children = c.model.children(&inst.id);
        let states = {
            let _perf = crate::ui::perf::scope("bar_states");
            mit_bar::bar_states(window, cx, inst, ty, c.roster, &children)
        };
        if !states.busy
            && (off_screen
                || left > visible.end + CULL_EXTRA
                || left + width < visible.start - CULL_EXTRA)
        {
            continue;
        }
        track = track.child(
            MitBar::new(
                inst.clone(),
                ty,
                c.row_instances.clone(),
                c.partner_instances.clone(),
                states,
                children,
                rest.clone(),
                row_ctl.clone(),
            )
            .flash(flash_strength.clone()),
        );
    }

    // The ghost is painted over the bars: it shows what a click would do wherever the
    // pointer is, a bar's open part included.
    if let Some(ghost) = hover.filter(|_| !off_screen) {
        let viewport_end = frame.scroll_x - frame.label_region_px + f32::from(frame.viewport.width);
        track = track.child(ghost_element(
            &ghost,
            ty,
            frame,
            &p,
            c.icon_size,
            viewport_end,
        ));
    }

    // ── Pointer: ghost on a legal second, click places ──
    let slot_id = c.slot.id.clone();
    let type_id = ty.id.clone();
    let track = track
        .on_mouse_move({
            let ui = ui.clone();
            let frame = frame.clone();
            let track_cell = track_cell.clone();
            move |ev: &MouseMoveEvent, _, cx| {
                let raw = frame.snap_second(ev.position.x, track_cell.get().origin.x);
                let next = place_ghost(raw);
                ui.update(cx, |u, cx| {
                    if u.hover != next {
                        u.hover = next;
                        cx.notify();
                    }
                });
            }
        })
        .on_hover({
            let ui = ui.clone();
            move |hovered: &bool, _, cx| {
                if !*hovered {
                    ui.update(cx, |u, cx| {
                        // A ghost a bar wrote is that bar's to clear.
                        if u.hover.as_ref().is_some_and(|g| !g.over_bar()) {
                            u.hover = None;
                            cx.notify();
                        }
                    });
                }
            }
        })
        .on_click({
            let ui = ui.clone();
            let frame = frame.clone();
            move |ev: &ClickEvent, _, cx| {
                let raw = frame.snap_second(ev.position().x, track_cell.get().origin.x);
                let Some(sec) = legal(raw) else {
                    return;
                };
                // A refused placement (instance cap) leaves the document untouched.
                let _ = add_cast(
                    cx,
                    MitInstanceInput {
                        type_id: type_id.clone(),
                        player_slot_id: slot_id.clone(),
                        effect_time: sec,
                        target_slot_ids: Vec::new(),
                        charge_row: Some(row_idx as u32),
                        parent_instance_id: None,
                        held_duration_seconds: None,
                    },
                );
                ui.update(cx, |u, cx| {
                    u.hover = None;
                    cx.notify();
                });
            }
        });
    track.into_any_element()
}

/// The ghost of a click at `ghost.sec`: the box a new cast takes, with the entry's icon
/// when the click goes into a bar, and the words of what it does or why it is refused.
fn ghost_element(
    ghost: &Ghost,
    ty: &MitigationType,
    frame: &CanvasFrame,
    p: &super::palette::CanvasPalette,
    icon_size: f32,
    visible_end: f32,
) -> AnyElement {
    let (px_per_sec, lane_duration) = (frame.px_per_sec, frame.lane_duration_sec);
    let sec = ghost.sec;
    let x = frame.x_of(sec);
    let default_active = instance_active_duration_seconds(ty, None);
    let active_px = (default_active.min(lane_duration - sec)).max(0.0) * px_per_sec;
    let tail_px =
        ((ty.cooldown_seconds - default_active).min(lane_duration - sec - default_active)).max(0.0)
            * px_per_sec;
    let refused = matches!(ghost.kind, GhostKind::Refused { .. });
    let mut root = div().absolute().top_0().bottom_0().left(px(x));

    // The box: what the cast would look like. A child is only its icon.
    if !matches!(ghost.kind, GhostKind::Child { .. }) {
        let mut b = div()
            .absolute()
            .top(px(GHOST_INSET))
            .bottom(px(GHOST_INSET))
            .left_0()
            .flex()
            .flex_row();
        b = b.child(if refused {
            div()
                .h_full()
                .w(px((active_px as f32).max(px_per_sec as f32)))
                .flex_none()
                .border_1()
                .border_dashed()
                .border_color(rgb_hex(bar::NEEDS_TARGET))
                .rounded(px(theme::RADIUS_SM))
        } else {
            div()
                .h_full()
                .w(px(active_px as f32))
                .flex_none()
                .border_1()
                .border_color(rgba_hex(placement_ghost::ACTIVE_BORDER))
                .bg(rgba_hex(placement_ghost::ACTIVE_FILL))
                .rounded_tl(px(theme::RADIUS_SM))
                .rounded_bl(px(theme::RADIUS_SM))
        });
        if tail_px > 0.0 && !refused {
            b = b.child(
                div()
                    .h(relative(0.5))
                    .self_center()
                    .w(px(tail_px as f32))
                    .flex_none()
                    .border_t_1()
                    .border_r_1()
                    .border_b_1()
                    .border_color(rgba_hex(placement_ghost::COOLDOWN_BORDER))
                    .bg(rgba_hex(placement_ghost::COOLDOWN_FILL))
                    .rounded_tr(px(theme::RADIUS_SM))
                    .rounded_br(px(theme::RADIUS_SM)),
            );
        }
        root = root.child(b);
    }

    // The icon of the entry that would be cast, in the first second's cell like a bar's.
    let icon_name = match &ghost.kind {
        GhostKind::Child { name, .. } => Some(name.as_str()),
        GhostKind::Again { .. } => Some(ty.name.as_str()),
        _ => None,
    };
    if let Some(name) = icon_name {
        root = root.child(
            div()
                .absolute()
                .left_0()
                .top(relative(0.5))
                .mt(px(-icon_size / 2.0))
                .opacity(0.55)
                .child(mit_icon(name, px(icon_size))),
        );
        // The "+" of an addition, at the icon's corner.
        root = root.child(
            div()
                .absolute()
                .left(px(icon_size - 7.0))
                .top(px(GHOST_INSET - 1.0))
                .size(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb_hex(theme::SELECTION))
                .text_color(rgb_hex(theme::TEXT_ON_SOLID))
                .text_size(px(11.0))
                .line_height(px(11.0))
                .font_weight(gpui::FontWeight::BOLD)
                .child("+"),
        );
    }

    let label = match &ghost.kind {
        GhostKind::Place { label } => label.clone(),
        GhostKind::Again { label } | GhostKind::Child { label, .. } => Some(label.clone()),
        GhostKind::Refused { message } => Some(message.clone()),
    };
    // The snapped time always shows; the words follow it when there are any.
    let time = seconds_to_timecode(sec);
    let text = match &label {
        Some(label) => format!("{time} · {label}"),
        None => time,
    };
    let accent = if refused {
        rgb_hex(bar::NEEDS_TARGET)
    } else {
        p.sub_lane_border
    };
    let text_color = if refused {
        rgb_hex(bar::BADGE_UNSET_TEXT)
    } else if label.is_some() {
        rgb_hex(theme::TEXT)
    } else {
        rgb_hex(theme::TEXT_MUTED)
    };
    let pill = div()
        .h(px(18.0))
        .px(px(6.0))
        .flex()
        .flex_none()
        .items_center()
        .whitespace_nowrap()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(accent)
        .bg(rgb_hex(theme::BG_POPOVER))
        .text_color(text_color)
        .text_size(px(11.0))
        .line_height(px(14.0))
        .child(text.clone());
    // Right of the ghost's icon cell; left of it when the words would run past the
    // visible part of the track. The box that holds the words is wider than they are
    // and right-aligned, so the words end next to the ghost either way.
    let start = icon_size + 6.0;
    let room = LABEL_CHAR_PX * text.chars().count() as f32 + LABEL_PAD_PX;
    let flip = pill_flips(x, start, room, visible_end);
    root = root.child(
        div()
            .absolute()
            .left(px(if flip { -room - 4.0 } else { start }))
            .top(relative(0.5))
            .mt(px(-9.0))
            .w(px(room))
            .flex()
            .when(flip, |d| d.justify_end())
            .child(pill),
    );
    root.into_any_element()
}

/// Glow of the selected placement's boss-hit guides: the selection ring colour.
pub(super) fn selected_glow(p: &super::palette::CanvasPalette) -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: p.marker_selected_ring,
        offset: gpui::point(px(0.0), px(0.0)),
        blur_radius: px(4.0),
        spread_radius: px(0.0),
        inset: false,
    }
}

/// Glow of a lethal boss-hit guide: 3px blur.
pub(super) fn lethal_glow() -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: rgba_hex(super::palette::LETHAL_GUIDE_GLOW),
        offset: gpui::point(px(0.0), px(0.0)),
        blur_radius: px(3.0),
        spread_radius: px(0.0),
        inset: false,
    }
}
