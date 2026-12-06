//! One mitigation placement bar (drag, resize, select). Called by `mit_sub_lane.rs`.
//!
//! The bar is one absolutely positioned box (height = Timeline icon size + 2) centred in its
//! charge-row track. Its active part is drawn from the engine's effect spans: one row per
//! effect (see `logic::mit_bar_geometry::compute_effect_rows`), with the marks that end or
//! cut them. Around it sit the held / execution-zone extensions and the hatched cooldown
//! tail; over it the tier overlays, the "+" marker, the centred icon, the gated child icons
//! and the target picker popover. Everything numeric comes from `logic::mit_bar_geometry` /
//! `logic::mit_bar`; legality and drag ranges from `domain::placement`.
//!
//! Gestures (`DRAG_THRESHOLD_PX` click-vs-drag, whole-second snapping, clamping) are
//! `logic::mit_bar::DragGesture`s held in per-bar keyed state; while one is active a `canvas`
//! painted inside the bar registers window-level move / up listeners (they keep the
//! gesture going when the pointer leaves the bar, see `ui/drag.rs`).

use std::{collections::HashSet, rc::Rc};

use gpui::{
    canvas, div, point, prelude::*, px, relative, App, ContentMask, DispatchPhase, ElementId,
    Entity, FontWeight, Hsla, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, PathBuilder,
    Pixels, RenderOnce, SharedString, Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    data::mit_library::{get_gated_children_of, get_mit_by_id},
    domain::{
        barrier_size::{resolved_barrier, slot_strength},
        cast_resolution::{ResolvedCast, WindowEndCause},
        damage::{effective_cooldown_seconds, state_active_seconds, state_recast_seconds},
        effects::EffectSpan,
        evaluate_timeline::TimelineEvaluation,
        placement::{
            bar_drag_range, child_drag_range, child_zone, parent_window_for_child,
            BarDragRangeArgs, ChildDragRangeArgs,
        },
        targeting::targeting_for_mit,
        types::{
            instance_active_duration_seconds, JobOrUnset, MitAffects, MitigationInstance,
            MitigationType, TimelineFile,
        },
    },
    logic::{
        mit_bar::{
            applies_to, armed_title, bar_icon_candidates, bar_magnitude, bar_name, bar_notes,
            bar_target_state, bar_title, bar_zone, child_add_time, child_icon_title,
            child_render_times, conditional_marker, free_child_row, held_extension_title, icon_key,
            mark_title, no_shield_kind, no_shield_note, open_zone_start_px, resize_handle_title,
            span_lines, BarNoteArgs, BarTitleArgs, ChildAddArgs, DragGesture, GestureEnd,
            SpanWords, Zone, REMOVE_CHILD_TITLE, TARGET_BADGE_TITLE,
        },
        mit_bar_geometry::{
            child_icon_left_px, compute_bar_geometry, compute_effect_rows, BarGeometry, ChildSpans,
            ComputeBarGeometryArgs, EffectGeometry, EffectPiece, EffectRowsArgs, MarkKind,
            PieceLook,
        },
        target_picker::slot_label,
        timeline_constants::seconds_to_timecode,
    },
    state::timeline_store::{MitInstanceInput, MitInstancePatch, SelectedKind},
};

use super::{
    frame::CanvasFrame,
    mit_sub_lane::{add_cast, Ghost, GhostKind, RowCtl},
    palette::{bar, CanvasPalette, LanePalette},
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::ButtonKind,
        controls::{AppButton, ButtonLook},
        focus::offset_outline,
        icons::{icon, mit_icon, IconName},
        panels::target_picker::{TargetPicker, TargetPickerProps, POPOVER_PRIORITY},
        popover_fit::fit_popover,
        shared::{job_ink, MitIcon},
        theme::{self, rgb_hex, rgba_hex},
    },
};

/// Minimum width of the active band.
const MIN_DURATION_PX: f32 = 8.0;
/// gpui floors a half-pixel position. Centring a box in an odd free space lands on `k + .5`,
/// which must round up: centring offsets add this.
pub(super) const SNAP_UP: f32 = 0.5;
/// Gap between the bar and its popover.
const POPOVER_GAP: f32 = 4.0;
/// Width of the held-duration resize handle (centred on the active band's right edge).
const HANDLE_WIDTH: f32 = 6.0;
/// Width and height of the target badge.
const BADGE_SIZE: f32 = 18.0;
/// Width and height of the "3/8" badge of an instance limited to some slots.
const SLOT_BADGE_WIDTH: f32 = 24.0;
const SLOT_BADGE_HEIGHT: f32 = 14.0;

/// The thinnest stretch of an effect row that is still drawn.
const MIN_PIECE_PX: f32 = 2.0;
/// The hourglass of an armed row: its size, and the smallest row and stretch that carry it.
const HOURGLASS_PX: f32 = 9.0;
const HOURGLASS_MIN_ROW_PX: f32 = 10.0;
const HOURGLASS_MIN_PIECE_PX: f32 = 14.0;

/// Ids of the bars that were ever rendered in this session (the target picker auto-opens
/// only for a bar that is seen for the first time, never when it re-appears).
#[derive(Default)]
struct SeenBars(HashSet<String>);
impl gpui::Global for SeenBars {}

/// Per-bar interaction state (drag time, held duration, picker open, the gestures).
#[derive(Default)]
pub(super) struct BarUi {
    drag: Option<DragGesture>,
    drag_time: Option<f64>,
    held: Option<DragGesture>,
    drag_held: Option<f64>,
    picker_open: bool,
    /// What the click that started the running gesture adds, when the bar was selected
    /// and the press was over ground where a cast or a child can be added.
    place: Option<Ghost>,
    /// The pointer is over the bar, or over its "+" badge.
    hovered: bool,
    badge_hovered: bool,
}

impl BarUi {
    fn active(&self) -> bool {
        self.drag.is_some() || self.held.is_some()
    }
}

/// Per-child-icon gesture state.
#[derive(Default)]
pub(super) struct ChildUi {
    drag: Option<DragGesture>,
    drag_t: Option<f64>,
}

#[derive(IntoElement)]
pub struct MitBar {
    pub instance: MitigationInstance,
    pub mit_type: &'static MitigationType,
    /// Other placements on this bar's charge-row (may include the bar itself).
    pub row_siblings: Rc<Vec<MitigationInstance>>,
    /// Placements of shared-recast partner mits on the same slot.
    pub partner_instances: Rc<Vec<MitigationInstance>>,
    /// Flash of the bar (or of one of its child icons): the instance id and the
    /// strength 0..1 of the running animation.
    pub flash: Option<(String, f32)>,
    /// The interaction state of the bar and of its children (see [`bar_states`]).
    pub states: BarStates,
    /// The placements gated on this bar, in document order.
    pub children: Rc<Vec<MitigationInstance>>,
    /// The bar's layout at rest, used while no gesture moves or resizes it.
    pub rest: Rc<BarLayout>,
    /// The bar's row: the ghost and the placement of a cast or child inside the bar.
    pub(super) row: RowCtl,
}

impl MitBar {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        instance: MitigationInstance,
        mit_type: &'static MitigationType,
        row_siblings: Rc<Vec<MitigationInstance>>,
        partner_instances: Rc<Vec<MitigationInstance>>,
        states: BarStates,
        children: Rc<Vec<MitigationInstance>>,
        rest: Rc<BarLayout>,
        row: RowCtl,
    ) -> Self {
        Self {
            instance,
            mit_type,
            row_siblings,
            partner_instances,
            flash: None,
            states,
            children,
            rest,
            row,
        }
    }

    pub fn flash(mut self, flash: Option<(String, f32)>) -> Self {
        self.flash = flash;
        self
    }
}

/// Diagonal stripes of `colour` over the element, alternating with gaps of the same width:
/// paint the gap colour as the background and pass the stripe colour. The stripes run
/// from top-left to bottom-right ("\"), start at the element's bottom-left corner and are
/// `band` px thick measured across the stripe. (gpui's `pattern_slash` runs the other way.)
pub(super) fn hatch(band: f32, colour: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            // Only the part inside the clip (the scroll viewport) is worth tessellating.
            let mask = window.content_mask().bounds.intersect(&bounds);
            let (vx0, vx1) = (
                f32::from(mask.left() - bounds.left()),
                f32::from(mask.right() - bounds.left()),
            );
            if vx1 <= vx0 {
                return;
            }
            // A stripe is the band `c0 <= x - y <= c1` with `c0 = k * period - h`.
            let width = band * std::f32::consts::SQRT_2;
            let period = 2.0 * width;
            let k0 = (((vx0 - width) / period).floor() as i32).max(0);
            let k1 = ((vx1 + h) / period).floor() as i32;
            let mut path = PathBuilder::fill();
            let (ox, oy) = (bounds.origin.x, bounds.origin.y);
            for k in k0..=k1 {
                let c0 = k as f32 * period - h;
                let c1 = c0 + width;
                path.move_to(point(ox + px(c0 - 1.0), oy - px(1.0)));
                path.line_to(point(ox + px(c1 - 1.0), oy - px(1.0)));
                path.line_to(point(ox + px(c1 + h + 1.0), oy + px(h + 1.0)));
                path.line_to(point(ox + px(c0 + h + 1.0), oy + px(h + 1.0)));
                path.close();
            }
            if let Ok(path) = path.build() {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_path(path, colour)
                });
            }
        },
    )
    .absolute()
    .size_full()
}

/// The stripe colour that composites over the background `b` to give the target colour `a`.
fn stripe_over(a: Hsla, b: Hsla) -> Hsla {
    Hsla {
        a: ((a.a - b.a) / (1.0 - b.a)).clamp(0.0, 1.0),
        ..a
    }
}

/// A cooldown stripe fill (6px stripes of `a` over `b`) with its border; the caller positions
/// it and sets the radii.
pub(super) fn cooldown_fill(pal: &LanePalette) -> gpui::Div {
    div()
        .relative()
        .bg(pal.cooldown_b)
        .border_color(pal.cooldown_border)
        .child(hatch(6.0, stripe_over(pal.cooldown_a, pal.cooldown_b)))
}

/// The boxes of a bar: the geometry plus the x of every segment inside the bar.
pub struct BarLayout {
    geo: BarGeometry,
    /// The effect rows of the cast and of its gated children.
    fx: EffectGeometry,
    /// The cast's own spans (the partner ring of a hand-over reads them).
    spans: Vec<EffectSpan>,
    /// The tooltip of each mark of `fx`, and of each child's piece.
    mark_titles: Vec<SharedString>,
    child_titles: Vec<SharedString>,
    /// The bar's tooltip; empty while a gesture moves the bar.
    title: SharedString,
    /// The cast should have shielded someone and put no shield anywhere.
    no_shield: bool,
    pub(super) left: f32,
    pub(super) total_w: f32,
    /// The envelope of the active rows.
    dur_w: f32,
    held_w: f32,
    tail_w: f32,
    x_held: f32,
    x_tail: f32,
}

/// What a bar's layout is computed from.
pub(super) struct LayoutInput<'a> {
    pub frame: &'a CanvasFrame,
    pub inst: &'a MitigationInstance,
    pub ty: &'static MitigationType,
    pub timeline: &'a TimelineFile,
    pub evaluation: &'a TimelineEvaluation,
    /// The placements gated on the cast, in document order.
    pub children: &'a [MitigationInstance],
    /// The bar's height: the Timeline icon size + 2.
    pub bar_h: f32,
}

/// The name and the effect time of the cast with this instance id.
fn cast_named(all_mits: &[MitigationInstance], id: &str) -> Option<(String, f64)> {
    let m = all_mits.iter().find(|m| m.id == id)?;
    let ty = get_mit_by_id(&m.type_id)?;
    Some((ty.name.clone(), m.effect_time))
}

/// The natural length of a cast's barrier.
fn barrier_natural(
    inst: &MitigationInstance,
    ty: &MitigationType,
    resolved: Option<&ResolvedCast>,
) -> Option<f64> {
    resolved_barrier(ty, resolved).map(|b| {
        b.duration_seconds
            .unwrap_or_else(|| instance_active_duration_seconds(ty, Some(inst)))
    })
}

/// `held_override` is the held duration while it is dragged; `child_shifts` moves each
/// child's effects relative to the cast (a child icon that is dragged); `titles` builds
/// the tooltips (a bar that a gesture moves has none).
fn layout(
    input: &LayoutInput<'_>,
    render_t: f64,
    held_override: Option<f64>,
    child_shifts: &[f64],
    titles: bool,
) -> BarLayout {
    let LayoutInput {
        frame,
        inst,
        ty,
        timeline,
        evaluation,
        children,
        bar_h,
    } = *input;
    let all_mits = &timeline.mitigation_instances;
    let states = &evaluation.per_instance;
    let effective_cd =
        effective_cooldown_seconds(inst, ty, all_mits, &|id| get_mit_by_id(id), states);
    let child_types = get_gated_children_of(&ty.id);
    let state = states.get(&inst.id);
    let resolved = evaluation.resolution.get(&inst.id);
    let blocked = evaluation.blocked_ids.contains(&inst.id);
    let dispelled_at = state.and_then(|s| s.dispelled_at);

    let mut spans: Vec<EffectSpan> = evaluation
        .effects
        .get(&inst.id)
        .cloned()
        .unwrap_or_default();
    if let Some(held) = held_override {
        // The held duration that is dragged is the window's length.
        for s in spans.iter_mut().filter(|s| s.main) {
            s.end = s.start + held;
        }
    }
    let child_spans: Vec<&[EffectSpan]> = children
        .iter()
        .map(|c| evaluation.effects.get(&c.id).map_or(&[][..], Vec::as_slice))
        .collect();
    let shift_of = |i: usize| child_shifts.get(i).copied().unwrap_or(0.0);
    let last_end = spans
        .iter()
        .map(|s| s.end)
        .chain(
            child_spans
                .iter()
                .enumerate()
                .flat_map(|(i, spans)| spans.iter().map(move |s| (i, s)))
                .map(|(i, s)| s.end + shift_of(i)),
        )
        .reduce(f64::max);
    let active_sec = match last_end {
        Some(end) => (end - inst.effect_time).max(0.0),
        None => held_override.unwrap_or_else(|| state_active_seconds(states, inst, ty)),
    };

    let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
        effect_time: render_t,
        ty,
        px_per_sec: frame.px_per_sec,
        lane_duration_sec: frame.lane_duration_sec,
        lane_start_sec: Some(frame.start_sec),
        effective_cd_sec: effective_cd,
        dispelled_at,
        active_sec,
        child_types: &child_types,
    });
    let icon_size = f64::from(bar_h) - 2.0;
    let child_args: Vec<ChildSpans<'_>> = child_spans
        .iter()
        .enumerate()
        .map(|(i, spans)| ChildSpans {
            spans,
            shift_sec: shift_of(i),
        })
        .collect();
    let fx = compute_effect_rows(&EffectRowsArgs {
        cast_time: inst.effect_time,
        spans: &spans,
        children: &child_args,
        px_per_sec: frame.px_per_sec,
        lane_end_sec: frame.lane_duration_sec - (render_t - inst.effect_time),
        bar_height_px: f64::from(bar_h),
        icon_right_px: icon_size,
    });

    let dur_w = (geo.duration_px.max(fx.end_px) as f32).max(MIN_DURATION_PX.max(icon_size as f32));
    let held_w = geo.held_extension_px as f32;
    // Effects of a follow-up can run past the cast's own active band; the recast
    // still ends at the cooldown, so the tail gives up what they cover.
    let covered_past_active = (dur_w - geo.duration_px as f32).max(0.0);
    let tail_w = (geo.cooldown_tail_px as f32 - covered_past_active).max(0.0);
    let x_held = dur_w;
    let x_tail = dur_w + held_w;

    let no_shield = no_shield_kind(ty, resolved, state, blocked).is_some();
    let mut mark_titles = Vec::new();
    let mut child_titles = Vec::new();
    let mut title = SharedString::default();
    if titles {
        let slot_name = |id: &str| timeline.roster.iter().find(|s| s.id == id).map(slot_label);
        let cast = |id: &str| cast_named(all_mits, id);
        let holder = inst
            .target_slot_ids
            .first()
            .and_then(|id| slot_name(id))
            .or_else(|| slot_name(&inst.player_slot_id))
            .unwrap_or_else(|| "the holder".to_string());
        let words = SpanWords {
            ty,
            cast: &cast,
            holder: &holder,
            barrier_natural: barrier_natural(inst, ty, resolved),
        };
        let child_words: Vec<(String, f64)> = children
            .iter()
            .map(|c| {
                let cty = get_mit_by_id(&c.type_id);
                let name = cty.map(|t| t.name.clone()).unwrap_or_default();
                (name, c.effect_time)
            })
            .collect();
        let mut span_text: Vec<String> = Vec::new();
        for span in &spans {
            if span.armed_until.is_some_and(|a| a > span.start) {
                span_text.push(armed_title(span, &words));
            }
            span_text.extend(span_lines(span, &words));
        }
        mark_titles = fx
            .marks
            .iter()
            .filter_map(|m| {
                let text = match m.of.child {
                    None => mark_title(m, spans.get(m.of.span)?, &words),
                    Some(c) => {
                        let cinst = children.get(c)?;
                        let cty = get_mit_by_id(&cinst.type_id)?;
                        let cspan = child_spans.get(c)?.get(m.of.span)?;
                        let cholder = holder.clone();
                        let cwords = SpanWords {
                            ty: cty,
                            cast: &cast,
                            holder: &cholder,
                            barrier_natural: barrier_natural(
                                cinst,
                                cty,
                                evaluation.resolution.get(&cinst.id),
                            ),
                        };
                        mark_title(m, cspan, &cwords)
                    }
                };
                Some(SharedString::from(text))
            })
            .collect();
        child_titles = children
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let cty = get_mit_by_id(&c.type_id);
                let (name, _) = &child_words[i];
                let lines: Vec<String> = match cty {
                    Some(cty) => {
                        let cwords = SpanWords {
                            ty: cty,
                            cast: &cast,
                            holder: &holder,
                            barrier_natural: barrier_natural(
                                c,
                                cty,
                                evaluation.resolution.get(&c.id),
                            ),
                        };
                        child_spans[i]
                            .iter()
                            .flat_map(|s| span_lines(s, &cwords))
                            .collect()
                    }
                    None => Vec::new(),
                };
                SharedString::from(
                    format!("{name}\n{}", lines.join("\n"))
                        .trim_end()
                        .to_string(),
                )
            })
            .collect();

        let instance_name = |id: &str| cast_named(all_mits, id).map(|(n, _)| n);
        let no_shield_line = no_shield_kind(ty, resolved, state, blocked).map(|kind| {
            let prime = resolved
                .and_then(|r| r.primed_by.first())
                .and_then(|id| instance_name(id));
            let holder = state
                .and_then(|s| s.pools.iter().find_map(|p| p.ended_by.as_deref()))
                .and_then(instance_name);
            no_shield_note(kind, prime.as_deref(), holder.as_deref())
        });
        let notes = bar_notes(&BarNoteArgs {
            inst,
            ty,
            resolved,
            roster: &timeline.roster,
            follow_up: resolved
                .and_then(|r| r.ended_by_follow_up.as_deref())
                .and_then(instance_name)
                .as_deref(),
            used_by: resolved
                .and_then(|r| r.consumed_by.as_ref())
                .and_then(|(id, _)| instance_name(id))
                .as_deref(),
            no_shield: no_shield_line,
        });
        let target = bar_target_state(inst, ty, &timeline.roster);
        title = bar_title(&BarTitleArgs {
            ty,
            name: bar_name(ty, resolved),
            magnitude: &bar_magnitude(
                ty,
                resolved,
                timeline
                    .roster
                    .iter()
                    .find(|s| s.id == inst.player_slot_id)
                    .and_then(slot_strength),
            ),
            effect_time: render_t,
            // The length of the main window; the span lines say how long the
            // other effects run.
            active_sec: spans
                .iter()
                .find(|s| s.main)
                .map_or(active_sec, |s| (s.end - s.start).max(0.0)),
            recast_sec: state_recast_seconds(states, inst, ty),
            target_unset: target.target_unset,
            spans: &span_text,
            notes: &notes,
        })
        .into();
    }

    BarLayout {
        left: geo.left_px as f32,
        total_w: x_tail + tail_w,
        geo,
        fx,
        spans,
        mark_titles,
        child_titles,
        title,
        no_shield,
        dur_w,
        held_w,
        tail_w,
        x_held,
        x_tail,
    }
}

/// The layout of a bar at rest (culling, the bar itself, the mit-jump scroll target).
pub(super) fn rest_layout(input: &LayoutInput<'_>) -> BarLayout {
    layout(input, input.inst.effect_time, None, &[], true)
}

/// The interaction state of a bar and of its gated children, held by the lane (the state key
/// depends on where in the element tree it is created, and the lane needs the state to decide
/// whether a bar scrolled out of view may be dropped).
#[derive(Clone)]
pub struct BarStates {
    ui: Entity<BarUi>,
    children: Vec<(String, Entity<ChildUi>)>,
    /// A gesture is running on the bar or one of its children, or its picker is open.
    pub busy: bool,
}

/// Creates (or finds) the state of a bar the lane is about to render or cull. The state is
/// created the first time the lane sees the bar: a placed mit that still
/// needs a target opens its picker then, never for an instance that comes back through
/// undo / redo, never for one the opened document came with, never when the bar scrolls
/// into view later.
pub(super) fn bar_states(
    window: &mut Window,
    cx: &mut App,
    inst: &MitigationInstance,
    ty: &'static MitigationType,
    roster: &[ffxiv_timeline_core::domain::types::PlayerSlot],
    gated_children: &[MitigationInstance],
) -> BarStates {
    let seen = cx.default_global::<SeenBars>();
    let first_mount = !seen.0.contains(inst.id.as_str()) && seen.0.insert(inst.id.clone());
    let auto_open = first_mount
        && bar_target_state(inst, ty, roster).target_unset
        && !AppState::get(cx).read(cx).is_restored_view()
        && !AppState::get(cx).read(cx).came_with_document(&inst.id);
    let ui = window.use_keyed_state(bar_key(&inst.id), cx, move |_, _| BarUi {
        picker_open: auto_open,
        ..BarUi::default()
    });
    let mut busy = {
        let u = ui.read(cx);
        u.active() || u.picker_open
    };
    let mut children = Vec::new();
    for m in gated_children {
        let c = window.use_keyed_state(
            SharedString::from(format!("mit-child-{}", m.id)),
            cx,
            |_, _| ChildUi::default(),
        );
        busy |= c.read(cx).drag.is_some();
        children.push((m.id.clone(), c));
    }
    BarStates { ui, children, busy }
}

fn bar_key(id: &str) -> ElementId {
    SharedString::from(format!("mit-bar-{id}")).into()
}

fn patch(cx: &mut App, id: &str, patch: MitInstancePatch) {
    AppState::get(cx).update(cx, |s, cx| {
        s.edit(cx, |store, _| store.update_mitigation_instance(id, patch));
    });
}

fn select(cx: &mut App, id: &str) {
    AppState::get(cx).update(cx, |s, cx| s.select_mit_instance(id, cx));
}

/// What a finished gesture asks the store to do (applied after the view state is cleared).
enum Finish {
    Select,
    Place(Ghost),
    Move(f64),
    Held(f64),
    Nothing,
}

/// `colour` with its alpha scaled by `factor`.
fn faded(colour: Hsla, factor: f32) -> Hsla {
    Hsla {
        a: colour.a * factor,
        ..colour
    }
}

/// The box of a stretch of one effect row: left and width are pixels from the cast.
fn piece_box(piece: &EffectPiece, geo: &EffectGeometry) -> (f32, f32, f32, f32) {
    let row = geo.rows[piece.row];
    let min_w = if piece.left_px <= 0.0 && piece.row == 0 {
        MIN_DURATION_PX
    } else {
        MIN_PIECE_PX
    };
    (
        piece.left_px as f32,
        (piece.width_px as f32).max(min_w),
        row.top_px as f32,
        row.height_px as f32,
    )
}

/// One stretch of an effect row, drawn as its look says (the kind of an effect is never
/// told by colour alone: a barrier has its own rim, a heal over time a dashed edge, an
/// effect that waits for its trigger an outline with the hourglass).
fn piece_element(
    piece: &EffectPiece,
    geo: &EffectGeometry,
    ink: Hsla,
    p: &CanvasPalette,
    pal: &LanePalette,
    icon_right: f32,
) -> gpui::Div {
    let (left, width, top, height) = piece_box(piece, geo);
    let strength = piece.strength as f32;
    let base = div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height));
    let rounded = |d: gpui::Div| {
        if left <= 0.0 {
            d.rounded_tl(px(theme::RADIUS_SM))
                .rounded_bl(px(theme::RADIUS_SM))
        } else {
            d
        }
    };
    let piece_div = match piece.look {
        PieceLook::Mitigation => base
            .bg(ink.opacity(p.mit_fill_active * strength))
            .border_1()
            .border_color(pal.bar_border),
        PieceLook::Extension => base
            .bg(ink.opacity(p.mit_fill_faint * strength))
            .border_1()
            .border_color(pal.bar_border),
        PieceLook::Barrier => {
            let d = base
                .bg(faded(rgba_hex(bar::BARRIER_FILL), strength))
                .border_color(rgb_hex(bar::BARRIER_RIM));
            if height < 10.0 {
                d.border_1()
            } else {
                d.border_2()
            }
        }
        PieceLook::Regen => {
            let d = base
                .bg(ink.opacity(p.mit_fill_faint * strength))
                .border_1()
                .border_color(pal.held_dash);
            // A 1px dash blurs in a row this low; the lighter fill and the edge colour
            // still tell it from a mitigation row.
            if height >= 12.0 {
                d.border_dashed()
            } else {
                d
            }
        }
        PieceLook::Armed => {
            let d = base
                .bg(ink.opacity(0.5 * p.mit_fill_faint))
                .border_1()
                .border_color(pal.handle);
            // Right of the cast's icon, which covers the first stretch of the bar.
            let glass_x = (icon_right + 3.0 - left).max(3.0);
            if height >= HOURGLASS_MIN_ROW_PX
                && width >= HOURGLASS_MIN_PIECE_PX
                && width >= glass_x + HOURGLASS_PX + 2.0
            {
                d.child(
                    div()
                        .absolute()
                        .left(px(glass_x))
                        .top(px((height - HOURGLASS_PX) / 2.0 - 1.0))
                        .child(icon(IconName::Hourglass, px(HOURGLASS_PX), pal.handle)),
                )
            } else {
                d
            }
        }
    };
    rounded(piece_div)
}

/// A thin diagonal from corner to corner of a `w` x `h` box.
fn strike(colour: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let (ox, oy) = (bounds.origin.x, bounds.origin.y);
            let t = 1.4;
            let mut path = PathBuilder::fill();
            path.move_to(point(ox + px(1.0), oy + px(1.0)));
            path.line_to(point(ox + px(1.0 + t), oy + px(1.0)));
            path.line_to(point(ox + px(w - 1.0), oy + px(h - 1.0 - t)));
            path.line_to(point(ox + px(w - 1.0 - t), oy + px(h - 1.0)));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .absolute()
    .size_full()
}

impl RenderOnce for MitBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("MitBar");
        crate::ui::perf::count("n_MitBar");
        let frame = CanvasFrame::get(cx);
        let pal = LanePalette::of(frame.palette.light);
        let inst = self.instance;
        let ty = self.mit_type;
        let (px_per_sec, start_sec) = (frame.px_per_sec, frame.start_sec);

        // ── Everything read from the shared state, owned so the borrow ends here ──
        let app_entity = AppState::get(cx);
        let (timeline, evaluation, dims, selected_id) = {
            let app = app_entity.read(cx);
            let Some(timeline) = app.timeline() else {
                return div().into_any_element();
            };
            (
                timeline,
                app.evaluation(),
                app.view().row_size.dimensions(),
                app.selected_instance()
                    .filter(|s| s.kind == SelectedKind::Mit)
                    .map(|s| s.id.clone()),
            )
        };
        let (bar_h, icon_size) = (dims.mit_bar_height as f32, dims.mit_icon_size as f32);
        let icon_right = icon_size;
        let roster = &timeline.roster;
        let state_of = evaluation.per_instance.get(&inst.id);
        let resolved = evaluation.resolution.get(&inst.id);
        let selected = selected_id.as_deref() == Some(inst.id.as_str());
        let in_conflict = evaluation.conflicted_ids.contains(&inst.id);
        let target = bar_target_state(&inst, ty, roster);
        let target_slot = target.target_slot_index.and_then(|i| roster.get(i));
        let color = job_ink(JobOrUnset::Job(ty.job));

        let ui = self.states.ui.clone();
        let (drag, drag_time, held_gesture, drag_held, picker_open) = {
            let u = ui.read(cx);
            (u.drag, u.drag_time, u.held, u.drag_held, u.picker_open)
        };

        let render_t = drag_time.unwrap_or(inst.effect_time);
        let drag_delta = render_t - inst.effect_time;
        let is_held_ability = ty.min_duration_seconds.is_some();
        let held_sec =
            drag_held.unwrap_or(state_active_seconds(&evaluation.per_instance, &inst, ty));
        let dragging = drag.is_some_and(|g| g.dragging);
        let resizing = held_gesture.is_some_and(|g| g.dragging);
        // A tooltip is built once per hover, so while a gesture moves the bar it would keep the
        // text of the moment it appeared; hide them until the gesture ends.
        let gesture = dragging || resizing;

        let children: Vec<(MitigationInstance, &'static MitigationType)> = self
            .children
            .iter()
            .filter_map(|m| get_mit_by_id(&m.type_id).map(|t| (m.clone(), t)))
            .collect();
        let child_instances = self.children.clone();

        // The child icons that are dragged, and where each child's effects sit relative
        // to the cast.
        let mut child_state: Vec<ChildRender> = Vec::new();
        for (child, _) in &children {
            let Some((_, cui)) = self.states.children.iter().find(|(id, _)| *id == child.id) else {
                continue;
            };
            let (c_drag, c_drag_t) = {
                let u = cui.read(cx);
                (u.drag, u.drag_t)
            };
            let (render_child_t, render_parent_t) =
                child_render_times(child.effect_time, inst.effect_time, c_drag_t, drag_delta);
            let shift = (render_child_t - render_parent_t) - (child.effect_time - inst.effect_time);
            child_state.push(ChildRender {
                ui: cui.clone(),
                drag: c_drag,
                render_t: render_child_t,
                shift,
            });
        }
        let child_shifts: Vec<f64> = child_state.iter().map(|c| c.shift).collect();

        let dispelled_at = state_of.and_then(|s| s.dispelled_at);
        let input = LayoutInput {
            frame: &frame,
            inst: &inst,
            ty,
            timeline: &timeline,
            evaluation: &evaluation,
            children: &child_instances,
            bar_h,
        };
        let at_rest = render_t == inst.effect_time
            && drag_held.is_none()
            && child_shifts.iter().all(|s| *s == 0.0);
        let lay = if at_rest {
            self.rest.clone()
        } else {
            Rc::new(layout(&input, render_t, drag_held, &child_shifts, false))
        };
        let geo = &lay.geo;
        let fx = &lay.fx;
        let (dur_w, held_w, tail_w) = (lay.dur_w, lay.held_w, lay.tail_w);
        let (x_held, x_tail, total_w, left) = (lay.x_held, lay.x_tail, lay.total_w, lay.left);
        let no_shield = lay.no_shield;

        // Where a click on this bar adds something: a cast again in its open part, a child
        // or follow-up where the child's zone allows. Only a selected bar does either.
        let row = self.row.clone();
        let open_start = open_zone_start_px(
            ty.gcd,
            f64::from(icon_right),
            row.placement.footprint_at(inst.effect_time),
            px_per_sec,
            f64::from(dur_w),
        );
        let parent_window = parent_window_for_child(&inst, ty, resolved);
        let free_children: Vec<(&'static MitigationType, u32)> = get_gated_children_of(&ty.id)
            .into_iter()
            .filter_map(|ct| free_child_row(ct, &child_instances).map(|r| (ct, r)))
            .collect();
        let pointer_ghost: Rc<dyn Fn(Pixels) -> Option<Ghost>> = Rc::new({
            let frame = frame.clone();
            let row = row.clone();
            let inst = inst.clone();
            let child_instances = child_instances.clone();
            let free_children = free_children.clone();
            move |x: Pixels| {
                let track_x = row.track.get().origin.x;
                let sec = frame.snap_second(x, track_x);
                for (ct, child_row) in &free_children {
                    let args = ChildAddArgs {
                        parent: &inst,
                        parent_type: ty,
                        child_type: ct,
                        parent_window: &parent_window,
                        siblings: child_instances.as_slice(),
                        fight_duration_sec: frame.fight_end_sec,
                    };
                    if let Some(t) = child_add_time(&args, *child_row, Some(sec)) {
                        let at = seconds_to_timecode(t);
                        let label = if ct.ends_parent {
                            format!("{} @ {at}, ends {} there", ct.name, ty.name)
                        } else {
                            format!("{} @ {at}", ct.name)
                        };
                        return Some(Ghost {
                            sec: t,
                            kind: GhostKind::Child {
                                type_id: ct.id.clone(),
                                name: ct.name.clone(),
                                row: *child_row,
                                label,
                            },
                        });
                    }
                }
                let local = f64::from(x - track_x) - f64::from(left);
                if bar_zone(local, open_start, f64::from(dur_w)) == Zone::Open {
                    if let Some(t) = (row.legal)(sec) {
                        return Some(Ghost {
                            sec: t,
                            kind: GhostKind::Again {
                                label: format!("Cast again at {}", seconds_to_timecode(t)),
                            },
                        });
                    }
                }
                None
            }
        });
        let ghost_here = row.ui.read(cx).hover.as_ref().is_some_and(Ghost::over_bar);
        let cast_ctx = CastCtx {
            row: row.clone(),
            instance_id: inst.id.clone(),
            slot_id: inst.player_slot_id.clone(),
            type_id: inst.type_id.clone(),
        };
        // A blocking part of the bar takes the pointer from the bar itself: the ghost the
        // bar wrote is dropped when the pointer enters it.
        let drop_ghost = {
            let row = row.clone();
            move |hovered: &bool, _: &mut Window, cx: &mut App| {
                if *hovered {
                    row.clear_bar_ghost(cx);
                }
            }
        };

        let p = frame.palette;

        let needs_dashed = target.target_unset || in_conflict;
        let inset_ring = |c: Hsla| gpui::BoxShadow {
            color: c,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            // Painted under the 1px border, so the visible ring is the 1px inside it.
            spread_radius: px(2.0),
            inset: true,
        };
        // A bar with an open part says how to cast again inside it.
        let title = match open_start {
            Some(_) if !lay.title.is_empty() => {
                let hint = if selected {
                    "Click the bar to cast again there."
                } else {
                    "Select it, then click the bar to cast again there."
                };
                SharedString::from(format!(
                    "{}
{hint}",
                    lay.title
                ))
            }
            _ => lay.title.clone(),
        };
        let mut root = div()
            .id(SharedString::from(format!("mit-bar-root-{}", inst.id)))
            .absolute()
            .left(px(left))
            .top(relative(0.5))
            .mt(px(-bar_h / 2.0 + SNAP_UP))
            .w(px(total_w))
            .h(px(bar_h))
            .block_mouse_except_scroll()
            .when(dragging, |d| d.opacity(0.85).cursor_grabbing())
            .when(!dragging && ghost_here, |d| d.cursor_crosshair())
            .when(!dragging && !ghost_here, |d| d.cursor_grab());

        // Flow boxes first (they paint under the positioned ones).
        if held_w > 0.0 {
            root = root.child(
                div()
                    .id("mit-bar-held-extension")
                    .absolute()
                    .left(px(x_held))
                    .top_0()
                    .w(px(held_w))
                    .h(px(bar_h))
                    .bg(color.opacity(p.mit_fill_faint))
                    .border_t_1()
                    .border_b_1()
                    .border_r_1()
                    .border_color(pal.held_border)
                    .when(!gesture, |d| {
                        let t: SharedString = held_extension_title(ty).into();
                        d.tooltip(move |window, cx| Tooltip::new(t.clone()).build(window, cx))
                    })
                    // The right edge is dashed: gpui has one border style per quad, so the
                    // dashed edge is its own overlay.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-1.0))
                            .w(px(1.0))
                            .border_r_1()
                            .border_dashed()
                            .border_color(pal.held_dash),
                    ),
            );
        }
        if tail_w > 0.0 {
            let tail_h = bar_h / 2.0;
            let mut tail = cooldown_fill(&pal)
                .absolute()
                .left(px(x_tail))
                .top(px((bar_h - tail_h) / 2.0 + SNAP_UP))
                .w(px(tail_w))
                .h(px(tail_h))
                .border_t_1()
                .border_b_1()
                .border_r_1()
                .rounded_tr(px(theme::RADIUS_SM))
                .rounded_br(px(theme::RADIUS_SM));
            if selected {
                tail = tail
                    .border_color(pal.select)
                    .shadow(vec![inset_ring(pal.select_inset)]);
            }
            root = root.child(tail);
        }

        // ── The active part: one row per effect ──
        if fx.pieces.is_empty() {
            // A cast with no effect to draw: a plain band of its window, an outline with a
            // strike when it should have shielded and shielded no one.
            let outline = no_shield;
            let mut band = div()
                .absolute()
                .left_0()
                .top_0()
                .w(px(dur_w))
                .h(px(bar_h))
                .when(!outline, |d| d.bg(color.opacity(p.mit_fill_active)))
                .rounded_tl(px(theme::RADIUS_SM))
                .rounded_bl(px(theme::RADIUS_SM))
                .border_1()
                .border_color(pal.bar_border)
                .when(outline, |d| d.border_dashed());
            if outline {
                band = band.child(strike(pal.bar_border));
            }
            root = root.child(band);
        }
        for piece in fx.pieces.iter().filter(|pc| pc.of.child.is_none()) {
            root = root.child(piece_element(piece, fx, color, &p, &pal, icon_right));
        }
        // The pieces of the gated children share the bottom row; a click on one selects
        // the child, as a click on its icon does.
        for piece in &fx.pieces {
            let Some(c) = piece.of.child else { continue };
            let Some((child, child_type)) = children.get(c) else {
                continue;
            };
            let child_ink = job_ink(JobOrUnset::Job(child_type.job));
            let child_id = child.id.clone();
            let tip = lay.child_titles.get(c).cloned().unwrap_or_default();
            let child_dragging = child_state
                .get(c)
                .is_some_and(|s| s.drag.is_some_and(|g| g.dragging));
            root = root.child(
                piece_element(piece, fx, child_ink, &p, &pal, icon_right)
                    .id(SharedString::from(format!(
                        "mit-child-piece-{}-{}",
                        child.id, piece.of.span
                    )))
                    .block_mouse_except_scroll()
                    .cursor_pointer()
                    .on_hover(drop_ghost.clone())
                    .when(!child_dragging && !gesture, |d| {
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| select(cx, &child_id)),
            );
        }

        // The ring of the envelope: selection, a missing target, a conflict.
        if selected || needs_dashed {
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(dur_w))
                    .h(px(bar_h))
                    .rounded_tl(px(theme::RADIUS_SM))
                    .rounded_bl(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(if needs_dashed {
                        rgb_hex(bar::NEEDS_TARGET)
                    } else {
                        pal.select
                    })
                    .when(needs_dashed, |d| d.border_dashed())
                    .when(selected && !needs_dashed, |d| {
                        d.shadow(vec![inset_ring(pal.select_inset)])
                    }),
            );
        }
        // The partner of a hand-over: the other bar's Galvanize row is ringed while this
        // bar (or its partner) is selected.
        if let Some(selected_id) = selected_id.as_deref().filter(|_| !selected) {
            for (i, span) in lay.spans.iter().enumerate() {
                let linked = span.continues_on.as_deref() == Some(selected_id)
                    || span.continued_from.as_deref() == Some(selected_id);
                if !linked {
                    continue;
                }
                let boxes: Vec<(f32, f32, f32, f32)> = fx
                    .pieces
                    .iter()
                    .filter(|pc| pc.of.child.is_none() && pc.of.span == i)
                    .map(|pc| piece_box(pc, fx))
                    .collect();
                let (Some(first), Some(last)) = (boxes.first(), boxes.last()) else {
                    continue;
                };
                root = root.child(
                    div()
                        .absolute()
                        .left(px(first.0))
                        .top(px(first.2))
                        .w(px(last.0 + last.1 - first.0))
                        .h(px(first.3))
                        .border_1()
                        .border_color(pal.select),
                );
            }
        }

        // Has-target outline: a 2px dashed border in the target's job colour, inside the bar.
        if let Some(slot) = target_slot {
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(dur_w))
                    .h(px(bar_h))
                    .border_2()
                    .border_dashed()
                    .border_color(job_ink(slot.job))
                    .rounded_tl(px(theme::RADIUS_SM))
                    .rounded_bl(px(theme::RADIUS_SM)),
            );
        }

        // Inner execution-zone borders, tier overlays (inside the main row).
        let (main_top, main_h) = fx
            .rows
            .first()
            .map_or((0.0, bar_h), |r| (r.top_px as f32, r.height_px as f32));
        if let Some(zone_inner) = geo.zone_inner_px {
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(zone_inner as f32))
                    .h(px(bar_h))
                    .border_t_1()
                    .border_b_1()
                    .border_color(pal.zone_inner),
            );
        }
        for tier in &geo.tiers {
            root = root.child(
                div()
                    .absolute()
                    .left(px(tier.left_px as f32))
                    .top(px(main_top))
                    .w(px(tier.width_px as f32))
                    .h(px(main_h))
                    .bg(color.opacity(p.mit_fill_strong)),
            );
        }

        // The marks: caps, ticks, result blocks.
        let track_colour = p.sub_lane_track_bg;
        for (i, m) in fx.marks.iter().enumerate() {
            let row = fx.rows[m.row];
            let (top, row_h) = (row.top_px as f32, row.height_px as f32);
            let tip = lay.mark_titles.get(i).cloned().unwrap_or_default();
            let hover_pad = if matches!(m.kind, MarkKind::BreakTick | MarkKind::StackTick) {
                2.0
            } else {
                0.0
            };
            let line = |c: Hsla| {
                div()
                    .absolute()
                    .left(px(hover_pad))
                    .top_0()
                    .bottom_0()
                    .w(px(m.width_px as f32))
                    .bg(c)
            };
            let mut mark = div()
                .id(SharedString::from(format!("mit-bar-mark-{i}")))
                .absolute()
                .left(px(m.left_px as f32 - hover_pad))
                .top(px(top))
                .w(px(m.width_px as f32 + 2.0 * hover_pad))
                .h(px(row_h))
                .when(!gesture && !tip.is_empty(), |d| {
                    d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                });
            mark = match m.kind {
                MarkKind::AbsorbedCap | MarkKind::BreakTick => {
                    mark.child(line(rgb_hex(bar::BARRIER_RIM)))
                }
                MarkKind::StackTick | MarkKind::TriggerTick => mark.child(line(pal.handle_active)),
                MarkKind::HandOverTo | MarkKind::HandOverFrom => {
                    let s = (row_h - 3.0).clamp(6.0, 12.0);
                    mark.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb_hex(bar::BARRIER_RIM))
                            .child(icon(IconName::ArrowRight, px(s), track_colour)),
                    )
                }
                MarkKind::ResultBlock => mark.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(color.opacity(p.mit_fill_strong))
                        .border_1()
                        .border_color(pal.held_dash),
                ),
            };
            if let (true, Some(stacks)) = (m.show_number, m.stacks_left) {
                mark = mark.child(
                    div()
                        .absolute()
                        .left(px(m.width_px as f32 + hover_pad + 3.0))
                        .top_0()
                        .h(px(row_h))
                        .flex()
                        .items_center()
                        .text_size(px(10.0))
                        .line_height(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb_hex(theme::TEXT))
                        .child(format!("{stacks}")),
                );
            }
            root = root.child(mark);
        }
        if resolved.is_some_and(|r| r.window_end_cause == WindowEndCause::Override) {
            // A squared cap where the planner cut the effect short.
            root = root.child(
                div()
                    .absolute()
                    .left(px(dur_w - 2.0))
                    .top_0()
                    .w(px(2.0))
                    .h(px(bar_h))
                    .bg(pal.handle),
            );
        }

        // The "+" bonus marker and the centred icon.
        if let Some(marker) = conditional_marker(
            ty.conditional_bonus.is_some(),
            state_of.is_some_and(|s| s.conditional_bonus_applied == Some(true)),
            state_of.is_some_and(|s| s.dispel_bonus_applied == Some(true)),
            geo.right_of_active_px,
        ) {
            root = root.child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .right(px(marker.right_px as f32))
                    .text_size(px(10.0))
                    .line_height(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.marker)
                    .child("+"),
            );
        }
        // The icon of the form the cast resolved to, when that form has its own image.
        let icon_candidates = bar_icon_candidates(ty, resolved);
        let icon_name = icon_candidates
            .split_last()
            .and_then(|(_, forms)| {
                forms
                    .iter()
                    .find(|n| crate::assets::exists(&format!("mits/{}.png", icon_key(n))))
            })
            .copied()
            .unwrap_or(ty.name.as_str());
        let icon_left = 0.0_f32;
        root = root.child(
            div()
                .absolute()
                .left(px(icon_left))
                .top(relative(0.5))
                .mt(px(-icon_size / 2.0))
                .child(mit_icon(icon_name, px(icon_size))),
        );
        // "3/8" after the icon on an instance limited to some slots, when the band is wide
        // enough to hold it (the tooltip names the slots either way).
        if let Some((badge, _)) = applies_to(&inst, ty, roster) {
            let badge_left = icon_left + icon_size + 3.0;
            if dur_w >= badge_left + SLOT_BADGE_WIDTH + 2.0 {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(badge_left))
                        .top(relative(0.5))
                        .mt(px(-SLOT_BADGE_HEIGHT / 2.0))
                        .w(px(SLOT_BADGE_WIDTH))
                        .h(px(SLOT_BADGE_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(rgba_hex(theme::ROLE_BADGE_BORDER))
                        .bg(rgba_hex(theme::ROLE_BADGE_BG))
                        .text_color(rgb_hex(theme::TEXT))
                        .text_size(px(10.0))
                        .line_height(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .child(badge),
                );
            }
        }

        // The "?" target badge sits at the right end of the active rows.
        if target.needs_target && target_slot.is_none() && !picker_open {
            let ui_badge = ui.clone();
            let badge_left = (dur_w - BADGE_SIZE - 3.0).max(icon_left + icon_size + 3.0);
            root = root.child(
                div()
                    .id("mit-bar-target-badge")
                    .on_hover(drop_ghost.clone())
                    .absolute()
                    .left(px(badge_left))
                    .top(relative(0.5))
                    .mt(px(-BADGE_SIZE / 2.0))
                    .block_mouse_except_scroll()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(BADGE_SIZE))
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(rgb_hex(bar::NEEDS_TARGET))
                    .bg(rgba_hex(bar::BADGE_UNSET_BG))
                    .text_color(rgb_hex(bar::BADGE_UNSET_TEXT))
                    .text_size(theme::rem(0.72))
                    .line_height(theme::line_height(1.0, 0.72))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .tooltip(|window, cx| Tooltip::new(TARGET_BADGE_TITLE).build(window, cx))
                    .on_click(move |_, _, cx| {
                        ui_badge.update(cx, |u, cx| {
                            u.picker_open = !u.picker_open;
                            cx.notify();
                        });
                    })
                    .child("?"),
            );
        }

        // The "+" badge of a parent: adds its next free child or follow-up at the default
        // time. Always shown on a wide bar, else while the pointer or the selection is on it.
        if let Some((ct, child_row)) = free_children.first().copied().filter(|_| !gesture) {
            let args = ChildAddArgs {
                parent: &inst,
                parent_type: ty,
                child_type: ct,
                parent_window: &parent_window,
                siblings: child_instances.as_slice(),
                fight_duration_sec: frame.fight_end_sec,
            };
            let (hovered, badge_hovered) = {
                let u = ui.read(cx);
                (u.hovered, u.badge_hovered)
            };
            let wide = dur_w >= icon_size + 26.0;
            if let (Some(default_t), true) = (
                child_add_time(&args, child_row, None),
                wide || selected || hovered || badge_hovered,
            ) {
                let used = child_instances
                    .iter()
                    .filter(|m| m.type_id == ct.id)
                    .count() as u32;
                let tip: SharedString = if ct.max_charges > 1 {
                    format!(
                        "Add {} ({} of {} left)",
                        ct.name,
                        ct.max_charges.saturating_sub(used),
                        ct.max_charges
                    )
                } else {
                    format!("Add {}", ct.name)
                }
                .into();
                let mut right = dur_w - 3.0;
                if target.needs_target && target_slot.is_none() && !picker_open {
                    right -= BADGE_SIZE + 3.0;
                }
                if is_held_ability {
                    right -= HANDLE_WIDTH / 2.0;
                }
                let badge_left = (right - BADGE_SIZE).max(icon_left + icon_size + 3.0);
                let (ui_badge, row_badge, cast) = (ui.clone(), row.clone(), cast_ctx.clone());
                let ghost = Ghost {
                    sec: default_t,
                    kind: GhostKind::Child {
                        type_id: ct.id.clone(),
                        name: ct.name.clone(),
                        row: child_row,
                        label: String::new(),
                    },
                };
                root = root.child(
                    div()
                        .id("mit-bar-add-child")
                        .absolute()
                        .left(px(badge_left))
                        .top(relative(0.5))
                        .mt(px(-BADGE_SIZE / 2.0))
                        .block_mouse_except_scroll()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(BADGE_SIZE))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb_hex(theme::SELECTION))
                        .bg(rgb_hex(theme::BG_POPOVER))
                        .text_color(rgb_hex(theme::SELECTION))
                        .text_size(px(14.0))
                        .line_height(px(14.0))
                        .font_weight(FontWeight::BOLD)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb_hex(theme::BG_SELECTED)))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_hover(move |hovered: &bool, _, cx| {
                            ui_badge.update(cx, |u, cx| {
                                if u.badge_hovered != *hovered {
                                    u.badge_hovered = *hovered;
                                    cx.notify();
                                }
                            });
                            if *hovered {
                                row_badge.clear_bar_ghost(cx);
                            }
                        })
                        .on_click(move |_, _, cx| place_from_ghost(cx, &ghost, &cast))
                        // Drawn as two bars: a "+" glyph sits off centre in the font's line box.
                        .child(
                            div()
                                .relative()
                                .size(px(8.0))
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(px(3.0))
                                        .w(px(8.0))
                                        .h(px(2.0))
                                        .bg(rgb_hex(theme::SELECTION)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(3.0))
                                        .top_0()
                                        .w(px(2.0))
                                        .h(px(8.0))
                                        .bg(rgb_hex(theme::SELECTION)),
                                ),
                        ),
                );
            }
        }

        // The held-duration handle, then the child icons.
        if is_held_ability && geo.duration_px > 0.0 && dispelled_at.is_none() {
            let ui_handle = ui.clone();
            let (min_held, max_held) =
                (ty.min_duration_seconds.unwrap_or(0.0), ty.duration_seconds);
            let line_rest = (2.0_f32, 2.0_f32);
            let line_active = (1.0_f32, 4.0_f32);
            let handle_tip: SharedString = resize_handle_title(ty, held_sec).into();
            let line = |(x, w): (f32, f32), c: Hsla| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(x))
                    .w(px(w))
                    .bg(c)
            };
            root = root.child(
                div()
                    .id("mit-bar-resize-handle")
                    .on_hover(drop_ghost.clone())
                    .group("mit-bar-resize-handle")
                    .absolute()
                    .left(px(geo.duration_px as f32 - 3.0))
                    .top_0()
                    .w(px(HANDLE_WIDTH))
                    .h(px(bar_h))
                    .block_mouse_except_scroll()
                    .cursor_ew_resize()
                    .when(!gesture, |d| {
                        d.tooltip(move |window, cx| {
                            Tooltip::new(handle_tip.clone()).build(window, cx)
                        })
                    })
                    .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                        let g = DragGesture::begin(
                            f64::from(ev.position.x),
                            held_sec,
                            min_held,
                            max_held,
                        );
                        ui_handle.update(cx, |u, cx| {
                            u.held = Some(g);
                            cx.notify();
                        });
                    })
                    .child(
                        line(line_rest, pal.handle)
                            .when(resizing, |d| d.opacity(0.0))
                            .group_hover("mit-bar-resize-handle", |s| s.opacity(0.0)),
                    )
                    .child(
                        line(line_active, pal.handle_active)
                            .opacity(if resizing { 1.0 } else { 0.0 })
                            .group_hover("mit-bar-resize-handle", |s| s.opacity(1.0)),
                    ),
            );
        }

        // Child icons, centred on the child's effect time.
        let mut child_gesture = false;
        for (child, child_type) in &children {
            let Some(state) = child_state.iter().find(|s| {
                self.states
                    .children
                    .iter()
                    .any(|(id, ui)| *id == child.id && *ui == s.ui)
            }) else {
                continue;
            };
            let (cui, c_drag, render_child_t) = (state.ui.clone(), state.drag, state.render_t);
            let child_selected = selected_id.as_deref() == Some(child.id.as_str());
            let child_dragging = c_drag.is_some_and(|g| g.dragging);
            child_gesture |= child_dragging;
            let icon_left_px = child_icon_left_px(render_child_t, render_t, px_per_sec);
            let zone = child_zone(
                &inst,
                ty,
                child_type,
                &parent_window_for_child(&inst, ty, evaluation.resolution.get(&inst.id)),
            );
            let sub_flash = self
                .flash
                .as_ref()
                .filter(|(id, _)| *id == child.id)
                .map(|(_, a)| *a);
            let child_clone = child.clone();
            let child_type_ref: &'static MitigationType = child_type;
            let siblings = child_instances.clone();
            let cui_down = cui.clone();
            let mut child_icon = div()
                .id(SharedString::from(format!("mit-child-icon-{}", child.id)))
                .absolute()
                .left(px(icon_left_px as f32))
                .top(relative(0.5))
                .mt(px(-icon_size / 2.0))
                .size(px(icon_size))
                .block_mouse_except_scroll()
                .on_hover(drop_ghost.clone())
                .when(child_dragging, |d| d.opacity(0.85).cursor_grabbing())
                .when(!child_dragging, |d| d.cursor_grab())
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                    let range = child_drag_range(&ChildDragRangeArgs {
                        child: &child_clone,
                        child_type: child_type_ref,
                        zone,
                        fight_duration_sec: frame.fight_end_sec,
                        siblings: &siblings,
                    });
                    let g = DragGesture::begin(
                        f64::from(ev.position.x),
                        child_clone.effect_time,
                        range.min_sec,
                        range.max_sec,
                    );
                    cui_down.update(cx, |u, cx| {
                        u.drag = Some(g);
                        u.drag_t = None;
                        cx.notify();
                    });
                })
                .child(if child_dragging {
                    div()
                        .flex_none()
                        .child(mit_icon(&child_type.name, px(icon_size)))
                        .into_any_element()
                } else {
                    MitIcon::new(
                        SharedString::from(format!("mit-child-icon-img-{}", child.id)),
                        child_type.name.clone(),
                    )
                    .size(px(icon_size))
                    .title(child_icon_title(child_type, render_child_t, ty))
                    .into_any_element()
                });
            // A child the parent's window no longer reaches (or that is in conflict some
            // other way) keeps its icon at its time, in the conflict outline.
            if evaluation.conflicted_ids.contains(&child.id) {
                child_icon = child_icon.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(theme::RADIUS_SM))
                        .border_1()
                        .border_dashed()
                        .border_color(rgb_hex(bar::NEEDS_TARGET)),
                );
            }
            if child_selected {
                child_icon =
                    child_icon.child(offset_outline(2.0, pal.select, 1.0, theme::RADIUS_SM));
                let child_id = child.id.clone();
                child_icon = child_icon.child(
                    div()
                        .id(SharedString::from(format!("mit-child-x-wrap-{}", child.id)))
                        .on_hover(drop_ghost.clone())
                        .absolute()
                        .top(px(-7.0))
                        .right(px(-7.0))
                        .size(px(14.0))
                        .rounded_full()
                        .overflow_hidden()
                        .block_mouse_except_scroll()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb_hex(theme::BG_FIELD))
                        .child(
                            AppButton::new(
                                SharedString::from(format!("mit-child-x-{}", child.id)),
                                ButtonLook::Kind(ButtonKind::DeleteGlyph),
                            )
                            .label("\u{00d7}")
                            .width(14.0)
                            .tooltip(REMOVE_CHILD_TITLE)
                            .on_click(move |_, _, cx| {
                                AppState::get(cx).update(cx, |s, cx| {
                                    s.edit(cx, |store, _| {
                                        store.remove_mitigation_instance(&child_id)
                                    });
                                });
                            }),
                        ),
                );
            }
            if let Some(a) = sub_flash {
                child_icon = child_icon.child(flash_ring(a, icon_size, icon_size));
            }
            if c_drag.is_some() {
                child_icon = child_icon.child(child_listeners(
                    cui.clone(),
                    child.id.clone(),
                    child.effect_time,
                    px_per_sec,
                ));
            }
            root = root.child(child_icon);
        }

        // Flash-on-jump ring, then gesture listeners.
        if let Some((_, a)) = self.flash.as_ref().filter(|(id, _)| *id == inst.id) {
            root = root.child(flash_ring(*a, total_w, bar_h));
        }
        if ui.read(cx).active() {
            let effect_time = inst.effect_time;
            let held_original = instance_active_duration_seconds(ty, Some(&inst));
            root = root.child(bar_listeners(
                ui.clone(),
                cast_ctx.clone(),
                effect_time,
                held_original,
                px_per_sec,
            ));
        }

        // ── Press: snapshot the legal range and start the gesture ──
        let press = {
            let ui = ui.clone();
            let inst = inst.clone();
            let row_siblings = self.row_siblings.clone();
            let partners = self.partner_instances.clone();
            let pointer_ghost = pointer_ghost.clone();
            move |ev: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                // A press on a selected bar's open ground is a click that adds, unless it
                // turns into a drag.
                let place = if selected {
                    pointer_ghost(ev.position.x)
                } else {
                    None
                };
                let range = {
                    let app = AppState::get(cx).read(cx);
                    let Some(tl) = app.timeline() else { return };
                    let evaluation = app.evaluation();
                    bar_drag_range(&BarDragRangeArgs {
                        instance: &inst,
                        ty,
                        row_siblings: &row_siblings,
                        partner_instances: &partners,
                        child_instances: &child_instances,
                        fight_duration_sec: tl.metadata.fight_duration_sec,
                        min_sec: Some(start_sec),
                        all_mits: &tl.mitigation_instances,
                        lookup_mit_type: &|id| get_mit_by_id(id),
                        mit_states: &evaluation.per_instance,
                    })
                };
                let g = DragGesture::begin_bar(f64::from(ev.position.x), inst.effect_time, range);
                ui.update(cx, |u, cx| {
                    u.drag = Some(g);
                    u.drag_time = None;
                    u.place = place;
                    cx.notify();
                });
            }
        };
        root = root
            .when(!gesture && !child_gesture && !ghost_here, |d| {
                d.tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            })
            .on_mouse_move({
                let (row, pointer_ghost) = (row.clone(), pointer_ghost.clone());
                move |ev: &MouseMoveEvent, _, cx| {
                    let next = if selected && !gesture && !child_gesture {
                        pointer_ghost(ev.position.x)
                    } else {
                        None
                    };
                    row.set_ghost(next, cx);
                }
            })
            .on_hover({
                let (row, ui) = (row.clone(), ui.clone());
                move |hovered: &bool, _, cx| {
                    let hovered = *hovered;
                    ui.update(cx, |u, cx| {
                        if u.hovered != hovered {
                            u.hovered = hovered;
                            cx.notify();
                        }
                    });
                    if !hovered {
                        row.clear_bar_ghost(cx);
                    }
                }
            })
            .on_mouse_down(MouseButton::Left, press);

        // The target picker popover, below the bar (above it when there is no room).
        if picker_open && target.needs_target {
            let targeting = targeting_for_mit(&inst, ty);
            let props = TargetPickerProps {
                roster: roster.to_vec(),
                selected_ids: targeting.selection,
                max_selections: targeting.max_count,
                min_selections: Some(targeting.min_count),
                excluded_slot_ids: if ty.affects == MitAffects::Target {
                    vec![inst.player_slot_id.clone()]
                } else {
                    Vec::new()
                },
                on_change: {
                    let id = inst.id.clone();
                    Rc::new(move |ids, _, cx| {
                        patch(
                            cx,
                            &id,
                            MitInstancePatch {
                                target_slot_ids: Some(ids),
                                ..MitInstancePatch::default()
                            },
                        )
                    })
                },
                on_close: {
                    let ui = ui.clone();
                    Rc::new(move |_, cx| {
                        ui.update(cx, |u, cx| {
                            u.picker_open = false;
                            cx.notify();
                        });
                    })
                },
                dismiss_on_outside_click: true,
            };
            let picker = window.use_keyed_state(
                SharedString::from(format!("mit-bar-picker-{}", inst.id)),
                cx,
                {
                    let props = props.clone();
                    move |window, cx| TargetPicker::new(props, window, cx)
                },
            );
            picker.update(cx, |p, cx| p.set_props(props, cx));
            root = root.child(fit_popover(
                div()
                    .absolute()
                    .left_0()
                    .top(px(bar_h + POPOVER_GAP))
                    .child(picker),
                POPOVER_PRIORITY,
            ));
        }
        root.into_any_element()
    }
}

/// One gated child as the render of its parent bar sees it.
struct ChildRender {
    ui: Entity<ChildUi>,
    drag: Option<DragGesture>,
    /// Where the child's icon is drawn (its drag, or its place moved with the parent).
    render_t: f64,
    /// Where its effects sit relative to the cast, compared with their resting place.
    shift: f64,
}

/// The jump flash as a ring of width `4 * strength` px and colour `rgba(255,220,80,.75 * strength)`
/// around a `w` x `h` box (a spread shadow of a transparent box would be filled in gpui).
fn flash_ring(strength: f32, w: f32, h: f32) -> impl IntoElement {
    let shadow = crate::ui::anim::mit_bar_flash_shadow(strength);
    let spread = f32::from(shadow.spread_radius);
    div()
        .absolute()
        .left(px(-spread))
        .top(px(-spread))
        .w(px(w + 2.0 * spread))
        .h(px(h + 2.0 * spread))
        .border(px(spread))
        .border_color(shadow.color)
}

/// What a bar needs to add a cast or a child where its ghost says.
#[derive(Clone)]
struct CastCtx {
    row: RowCtl,
    instance_id: String,
    slot_id: String,
    type_id: String,
}

/// Adds what the ghost shows (another cast of the bar's lane, or a child of the bar) and
/// selects it, so the next click on the same bar keeps adding.
fn place_from_ghost(cx: &mut App, ghost: &Ghost, cast: &CastCtx) {
    let input = match &ghost.kind {
        GhostKind::Again { .. } => MitInstanceInput {
            type_id: cast.type_id.clone(),
            player_slot_id: cast.slot_id.clone(),
            effect_time: ghost.sec,
            target_slot_ids: Vec::new(),
            charge_row: Some(cast.row.row_idx as u32),
            parent_instance_id: None,
            held_duration_seconds: None,
        },
        GhostKind::Child { type_id, row, .. } => MitInstanceInput {
            type_id: type_id.clone(),
            player_slot_id: cast.slot_id.clone(),
            effect_time: ghost.sec,
            target_slot_ids: Vec::new(),
            charge_row: Some(*row),
            parent_instance_id: Some(cast.instance_id.clone()),
            held_duration_seconds: None,
        },
        GhostKind::Place { .. } | GhostKind::Refused { .. } => return,
    };
    cast.row.set_ghost(None, cx);
    if let Some(id) = add_cast(cx, input) {
        select(cx, &id);
    }
}

/// Ends the pending bar gesture (the move-drag or the held-duration resize) and
/// applies its result: a plain click selects (or places), a drag commits the move.
fn finish_bar_gesture(
    cx: &mut App,
    ui: &Entity<BarUi>,
    cast: &CastCtx,
    effect_time: f64,
    held_original: f64,
) {
    let id = cast.instance_id.as_str();
    let finish = ui.update(cx, |u, cx| {
        let place = u.place.take();
        let finish = if let Some(g) = u.drag.take() {
            match g.end(u.drag_time, effect_time) {
                GestureEnd::Select => place.map_or(Finish::Select, Finish::Place),
                GestureEnd::Commit(v) => Finish::Move(v),
                GestureEnd::NoChange => Finish::Nothing,
            }
        } else if let Some(g) = u.held.take() {
            match g.end(u.drag_held, held_original) {
                GestureEnd::Commit(v) => Finish::Held(v),
                _ => Finish::Nothing,
            }
        } else {
            Finish::Nothing
        };
        u.drag_time = None;
        u.drag_held = None;
        cx.notify();
        finish
    });
    match finish {
        Finish::Select => select(cx, id),
        Finish::Place(ghost) => place_from_ghost(cx, &ghost, cast),
        Finish::Move(t) => patch(
            cx,
            id,
            MitInstancePatch {
                effect_time: Some(t),
                ..MitInstancePatch::default()
            },
        ),
        Finish::Held(v) => patch(
            cx,
            id,
            MitInstancePatch {
                held_duration_seconds: Some(v),
                ..MitInstancePatch::default()
            },
        ),
        Finish::Nothing => {}
    }
}

/// Window-level move / up listeners of an active bar gesture (the move-drag or the
/// held-duration resize).
fn bar_listeners(
    ui: Entity<BarUi>,
    cast: CastCtx,
    effect_time: f64,
    held_original: f64,
    px_per_sec: f64,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event({
                let ui = ui.clone();
                let cast = cast.clone();
                move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // The button came up before these listeners existed (a very short
                    // click): end the gesture now instead of letting the bar follow the
                    // pointer.
                    if ev.pressed_button != Some(MouseButton::Left) {
                        finish_bar_gesture(cx, &ui, &cast, effect_time, held_original);
                        return;
                    }
                    let x = f64::from(ev.position.x);
                    ui.update(cx, |u, cx| {
                        let mut changed = false;
                        if let Some(g) = u.drag.as_mut() {
                            let was = g.dragging;
                            if let Some(v) = g.move_to(x, px_per_sec) {
                                if u.drag_time != Some(v) {
                                    u.drag_time = Some(v);
                                    changed = true;
                                }
                            }
                            changed |= was != g.dragging;
                        }
                        if let Some(g) = u.held.as_mut() {
                            let was = g.dragging;
                            if let Some(v) = g.move_to(x, px_per_sec) {
                                if u.drag_held != Some(v) {
                                    u.drag_held = Some(v);
                                    changed = true;
                                }
                            }
                            changed |= was != g.dragging;
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                }
            });
            window.on_mouse_event({
                let ui = ui.clone();
                let cast = cast.clone();
                move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    finish_bar_gesture(cx, &ui, &cast, effect_time, held_original);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// Ends the pending child-icon drag: a plain click selects, a drag commits the move.
fn finish_child_gesture(cx: &mut App, ui: &Entity<ChildUi>, id: &str, effect_time: f64) {
    let finish = ui.update(cx, |u, cx| {
        let finish =
            u.drag
                .take()
                .map_or(Finish::Nothing, |g| match g.end(u.drag_t, effect_time) {
                    GestureEnd::Select => Finish::Select,
                    GestureEnd::Commit(v) => Finish::Move(v),
                    GestureEnd::NoChange => Finish::Nothing,
                });
        u.drag_t = None;
        cx.notify();
        finish
    });
    match finish {
        Finish::Select => select(cx, id),
        Finish::Move(t) => patch(
            cx,
            id,
            MitInstancePatch {
                effect_time: Some(t),
                ..MitInstancePatch::default()
            },
        ),
        _ => {}
    }
}

/// Window-level move / up listeners of an active child-icon drag.
fn child_listeners(
    ui: Entity<ChildUi>,
    id: String,
    effect_time: f64,
    px_per_sec: f64,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event({
                let ui = ui.clone();
                let id = id.clone();
                move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    // The button came up before these listeners existed: end the gesture.
                    if ev.pressed_button != Some(MouseButton::Left) {
                        finish_child_gesture(cx, &ui, &id, effect_time);
                        return;
                    }
                    let x = f64::from(ev.position.x);
                    ui.update(cx, |u, cx| {
                        if let Some(g) = u.drag.as_mut() {
                            let was = g.dragging;
                            let mut changed = false;
                            if let Some(v) = g.move_to(x, px_per_sec) {
                                if u.drag_t != Some(v) {
                                    u.drag_t = Some(v);
                                    changed = true;
                                }
                            }
                            if changed || was != g.dragging {
                                cx.notify();
                            }
                        }
                    });
                }
            });
            window.on_mouse_event({
                let ui = ui.clone();
                let id = id.clone();
                move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    finish_child_gesture(cx, &ui, &id, effect_time);
                }
            });
        },
    )
    .absolute()
    .size_full()
}
