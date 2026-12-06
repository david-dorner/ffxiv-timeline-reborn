//! The canvas frame the lanes draw into.
//!
//! `TimelineCanvas::render` computes one [`CanvasFrame`] per frame and stores it as a GPUI
//! global; every row (Ruler, Boss lane, player lanes, sub-lanes) reads it with
//! [`CanvasFrame::get`] while it renders. It carries the zoom, the scroll state and the
//! geometry rows need for sticky placement.
//!
//! * Time to pixel: `x = (t - start_sec) * px_per_sec` measured from the left edge of a track
//!   (the track starts at `start_sec`, which is negative with a Pre-pull section).
//! * Sticky columns: GPUI has no sticky positioning, so the frame reports the scroll offset
//!   and rows place their label / gutter with [`sticky_layer`], which paints above the
//!   scrolling tracks and stays clipped to the scroll viewport.
//! * Culling: only the track pixels in [`CanvasFrame::visible`] exist on screen; rows must
//!   not create elements outside it (a 30 min fight at 80 px/s is 144 000 px wide).

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, fill, point, prelude::*, px, size, AnyElement, App, Bounds, Element, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, ScrollHandle, Window,
};

use ffxiv_timeline_core::logic::{
    boss_lane::pinned_offset,
    canvas::tick_spacing_px,
    timeline_constants::{snap_x_to_second, LANE_LABEL_WIDTH_PX},
    view_state::ChipPosition,
};

use super::palette::{CanvasPalette, GUTTER_WIDTH, LABEL_WIDTH};

/// Everything a row needs to know about the canvas this frame.
#[derive(Clone)]
pub struct CanvasFrame {
    pub px_per_sec: f64,
    /// Time at a track's left edge: `0`, or `-pre_pull_duration_sec`.
    pub start_sec: f64,
    /// The right edge of every track: Fight End, or the focused phase's end.
    pub lane_duration_sec: f64,
    /// The true Fight End; bars and drags clamp to it even when a focused phase
    /// shows only part of the fight.
    pub fight_end_sec: f64,
    /// `(lane_duration_sec - start_sec) * px_per_sec`.
    pub lane_width_px: f64,
    /// Width of the scrolled content: label region + track.
    pub content_width: f32,
    /// Chip position is Top or Bottom: a 28px job gutter sits left of the 140px label.
    pub separated: bool,
    pub palette: CanvasPalette,
    /// Gutter + label: x of the track's left edge inside the scrolled content.
    pub label_region_px: f32,
    /// Scroll offsets (>= 0) of the scroll region; sticky elements sit at these offsets.
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// Size of the scroll viewport (excluding the scrollbars).
    pub viewport: gpui::Size<Pixels>,
    /// Window-space origin of the scroll viewport.
    pub viewport_origin: gpui::Point<Pixels>,
    /// The scroll container's handle (set the offset to scroll programmatically).
    pub scroll: ScrollHandle,
    /// `show boss guides` toggle.
    pub boss_guides: bool,
    /// Effect times of every hit of the selected boss placement; their guides are highlighted.
    pub selected_hit_times: Rc<Vec<f64>>,
    /// Running programmatic smooth scroll, shared by
    /// every clone of the frame; `TimelineCanvas::render` advances it.
    pub scroll_anim: Rc<RefCell<Option<ScrollAnim>>>,
    /// Window bounds of the open placement picker (`None` when closed).
    pub picker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Height at the top of the viewport that the pinned ruler and boss lane cover once the
    /// boss lane has pinned (the boss lane sets it while it renders).
    pub pinned_top: Rc<Cell<f32>>,
}

/// A programmatic smooth scroll: ease-in-out from `from` to `to` (scroll offsets, `<= 0`).
pub struct ScrollAnim {
    from: Point<Pixels>,
    to: Point<Pixels>,
    start: Instant,
    duration: Duration,
}

impl ScrollAnim {
    /// Offset at `now` and whether the animation is finished. The duration (see
    /// [`CanvasFrame::scroll_smooth_to`]) grows with the square root of the distance.
    pub fn sample(&self, now: Instant) -> (Point<Pixels>, bool) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32().max(f32::EPSILON))
        .clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let at = |a: Pixels, b: Pixels| a + (b - a) * eased;
        (
            point(at(self.from.x, self.to.x), at(self.from.y, self.to.y)),
            t >= 1.0,
        )
    }
}

/// Advance the running smooth scroll one frame (called by `TimelineCanvas::render` before it
/// reads the offset). Returns whether it is still running (the caller then requests another frame).
pub fn advance_scroll(anim: &RefCell<Option<ScrollAnim>>, scroll: &ScrollHandle) -> bool {
    let mut slot = anim.borrow_mut();
    let Some(running) = slot.as_ref() else {
        return false;
    };
    let (offset, done) = running.sample(Instant::now());
    scroll.set_offset(offset);
    if done {
        *slot = None;
    }
    !done
}

/// The scroll top that brings the span `[top, bottom]` into a port showing
/// `[scroll, scroll + port]` with the least movement.
pub fn scroll_nearest(scroll: f32, port: f32, top: f32, bottom: f32) -> f32 {
    if top >= scroll && bottom <= scroll + port {
        scroll
    } else if top < scroll || bottom - top >= port {
        top
    } else {
        bottom - port
    }
}

impl gpui::Global for CanvasFrame {}

/// Whether a pill `room` px wide, placed `start` px right of a ghost at track x `x`, would run
/// past the visible end of the track (it then goes left of the ghost instead).
pub fn pill_flips(x: f32, start: f32, room: f32, visible_end: f32) -> bool {
    x + start + room > visible_end
}

/// Pixels of margin around the viewport in which rows still create elements, so a fast
/// scroll or a wide label never pops in late.
pub const CULL_MARGIN_PX: f32 = 240.0;

impl CanvasFrame {
    /// Whether a boss-hit guide at `effect_time` belongs to the selected placement.
    pub fn is_selected_hit(&self, effect_time: f64) -> bool {
        self.selected_hit_times
            .iter()
            .any(|t| (t - effect_time).abs() < 1e-6)
    }

    /// The frame of the canvas that is rendering. Panics only if no `TimelineCanvas` ever
    /// rendered (programmer error: rows are only built inside the canvas).
    pub fn get(cx: &App) -> CanvasFrame {
        cx.global::<CanvasFrame>().clone()
    }

    /// Track x of time `t` (relative to the track's left edge).
    pub fn x_of(&self, t: f64) -> f32 {
        ((t - self.start_sec) * self.px_per_sec) as f32
    }

    /// Track width in px.
    pub fn width(&self) -> f32 {
        self.lane_width_px as f32
    }

    /// Visible track pixels (left edge of the track = 0), widened by [`CULL_MARGIN_PX`]
    /// and clamped to the track.
    pub fn visible(&self) -> Range<f32> {
        let left = self.scroll_x - self.label_region_px - CULL_MARGIN_PX;
        let right =
            self.scroll_x - self.label_region_px + f32::from(self.viewport.width) + CULL_MARGIN_PX;
        left.max(0.0)..right.min(self.width()).max(0.0)
    }

    /// Whether track pixel `x` (a point) is inside [`CanvasFrame::visible`] widened by `extra`.
    pub fn is_visible(&self, x: f32, extra: f32) -> bool {
        let v = self.visible();
        x >= v.start - extra && x <= v.end + extra
    }

    /// The whole second under a pointer for a track whose left edge is
    /// at window x `track_left` (clamped to `[start_sec, lane_duration_sec]`).
    pub fn snap_second(&self, pointer_x: Pixels, track_left: Pixels) -> f64 {
        snap_x_to_second(
            f64::from(pointer_x),
            f64::from(track_left),
            self.px_per_sec,
            self.lane_duration_sec,
            self.start_sec,
        )
    }

    /// Smoothly scroll a zero-width marker at track x `x` spanning the content rows
    /// `[top, bottom]` into view: centred horizontally, nearest edge vertically (content
    /// coordinates: `y` counts from the top of the scrolled content), below the pinned ruler
    /// and boss lane. The scroll goes through the shared animation.
    pub fn scroll_marker_into_view(&self, window: &mut Window, x: f32, top: f32, bottom: f32) {
        let inset = self.pinned_top.get();
        let target_y = (scroll_nearest(
            self.scroll_y + inset,
            f32::from(self.viewport.height) - inset,
            top,
            bottom,
        ) - inset)
            .max(0.0);
        self.scroll_smooth_to(window, self.centred_scroll_x(x), target_y);
    }

    /// Smoothly scroll sideways only, centring track x `x`.
    pub fn scroll_x_into_view(&self, window: &mut Window, x: f32) {
        self.scroll_smooth_to(window, self.centred_scroll_x(x), self.scroll_y);
    }

    /// The scroll left that centres track x `x` (the scroll box clamps it to its range when
    /// it lays out).
    fn centred_scroll_x(&self, x: f32) -> f32 {
        (self.label_region_px + x - f32::from(self.viewport.width) / 2.0).max(0.0)
    }

    /// A window point in content coordinates (`x` counts from the left edge of the scrolled
    /// content, `y` from its top): add the scroll offset, subtract the viewport origin.
    pub fn window_to_content(&self, p: Point<Pixels>) -> (f32, f32) {
        (
            f32::from(p.x - self.viewport_origin.x) + self.scroll_x,
            f32::from(p.y - self.viewport_origin.y) + self.scroll_y,
        )
    }

    /// Smoothly scroll to the scroll position (`left`, `top`) (both `>= 0`).
    pub fn scroll_smooth_to(&self, window: &mut Window, left: f32, top: f32) {
        let from = self.scroll.offset();
        let to = point(px(-left), px(-top));
        let distance = f32::from(to.x - from.x).hypot(f32::from(to.y - from.y));
        if distance < 0.5 {
            return;
        }
        let secs = (distance.sqrt() / 60.0).clamp(0.1, 0.75);
        *self.scroll_anim.borrow_mut() = Some(ScrollAnim {
            from,
            to,
            start: Instant::now(),
            duration: Duration::from_secs_f32(secs),
        });
        // The canvas advances the animation while it renders; make sure a frame follows.
        window.request_animation_frame();
    }

    /// `label_region_px` for a chip position (what the zoom floor subtracts as well).
    pub fn label_region_for(chip_position: ChipPosition) -> f32 {
        let gutter = if chip_position == ChipPosition::Interleaved {
            0.0
        } else {
            GUTTER_WIDTH
        };
        gutter + LABEL_WIDTH.max(LANE_LABEL_WIDTH_PX as f32)
    }
}

// ─── Sticky layers ───────────────────────────────────────────────────────────

/// Which scroll offsets a [`StickyLayer`] cancels (pinned at 0 on the chosen axes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sticky {
    /// Scrolls with the content; only painted above everything else (a popover).
    None,
    /// Pinned to the left edge of the scroll viewport.
    X,
    /// Pinned to the top edge of the scroll viewport.
    Y,
    /// Pinned on both axes.
    XY,
    /// Scrolls up with the content for its first `after` px, then stays put; nothing of it
    /// paints above `clip_top` px from the top of the viewport (the pinned ruler sits there).
    /// `x` also pins it to the left edge.
    YAfter { after: f32, clip_top: f32, x: bool },
}

/// An element that keeps its place in the layout but is painted later than everything
/// that is not deferred, so it covers the scrolling tracks.
/// Unlike `gpui::deferred` it stays clipped to the content mask it was created in (the
/// scroll viewport), so a label scrolled half out of view does not paint over the toolbar.
/// The sticky axes cancel the scroll offset the scroll container applied, read in the same
/// prepaint pass, so they can never lag a frame behind the content.
pub struct StickyLayer {
    child: Option<AnyElement>,
    priority: usize,
    sticky: Sticky,
}

/// See [`StickyLayer`]. Priorities are in `palette::z`; equal priorities paint in call order.
pub fn sticky_layer(priority: usize, sticky: Sticky, child: impl IntoElement) -> StickyLayer {
    StickyLayer {
        child: Some(child.into_any_element()),
        priority,
        sticky,
    }
}

impl Element for StickyLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        match self.child.as_mut() {
            Some(child) => (child.request_layout(window, cx), ()),
            None => (window.request_layout(gpui::Style::default(), [], cx), ()),
        }
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.take() {
            let mut offset = window.element_offset();
            let mut mask = window.content_mask();
            if self.sticky != Sticky::None {
                let frame = cx.global::<CanvasFrame>();
                let scroll = frame.scroll.offset();
                if matches!(
                    self.sticky,
                    Sticky::X | Sticky::XY | Sticky::YAfter { x: true, .. }
                ) {
                    offset.x -= scroll.x.min(px(0.0));
                }
                if matches!(self.sticky, Sticky::Y | Sticky::XY) {
                    offset.y -= scroll.y.min(px(0.0));
                }
                if let Sticky::YAfter {
                    after, clip_top, ..
                } = self.sticky
                {
                    let scrolled = f64::from(-scroll.y.min(px(0.0)));
                    offset.y += px(pinned_offset(scrolled, f64::from(after)) as f32);
                    let b = mask.bounds;
                    let top = b.top().max(frame.viewport_origin.y + px(clip_top));
                    mask.bounds = Bounds::from_corners(
                        point(b.left(), top),
                        point(b.right(), b.bottom().max(top)),
                    );
                }
            }
            window.defer_draw(child, offset, self.priority, Some(mask));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

// ─── Gridlines ───────────────────────────────────────────────────────────────

/// A 1px line at the end of every tick period, shifted right by the pre-pull width and
/// painted for the visible pixels only. Absolutely positioned over the whole track: put it
/// first in a track, it ignores the pointer.
pub fn gridlines(frame: &CanvasFrame) -> impl IntoElement {
    let tick_px = tick_spacing_px(frame.px_per_sec);
    let shift = -frame.start_sec * frame.px_per_sec;
    let width = frame.lane_width_px;
    let visible = frame.visible();
    let colour = frame.palette.gridline;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if tick_px < 1.0 {
                return;
            }
            // The pattern is one tile as wide as the element, shifted right by `shift`; the
            // tile repeats to the left, so the part left of `shift` has its own phase.
            // Within a tile, lines sit at `origin + k * tick_px - 1`.
            let mut series = |origin: f64, lo: f64, hi: f64| {
                if hi <= lo {
                    return;
                }
                let mut k = ((lo - origin + 1.0) / tick_px).ceil();
                loop {
                    let line_x = origin + k * tick_px - 1.0;
                    if line_x >= hi {
                        break;
                    }
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.origin.x + px(line_x as f32), bounds.origin.y),
                            size(px(1.0), bounds.size.height),
                        ),
                        colour,
                    ));
                    k += 1.0;
                }
            };
            let (vis_lo, vis_hi) = (f64::from(visible.start), f64::from(visible.end));
            series(shift, vis_lo.max(shift), vis_hi.min(width));
            series(shift - width, vis_lo.max(0.0), vis_hi.min(shift));
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_flips_only_when_it_would_cross_the_visible_end() {
        assert!(!pill_flips(100.0, 20.0, 50.0, 200.0));
        assert!(!pill_flips(100.0, 20.0, 80.0, 200.0));
        assert!(pill_flips(100.0, 20.0, 81.0, 200.0));
    }

    #[test]
    fn label_region_matches_the_zoom_floor_rule() {
        assert_eq!(
            CanvasFrame::label_region_for(ChipPosition::Interleaved),
            140.0
        );
        assert_eq!(CanvasFrame::label_region_for(ChipPosition::Top), 168.0);
        assert_eq!(CanvasFrame::label_region_for(ChipPosition::Bottom), 168.0);
    }

    #[test]
    fn scroll_nearest_aligns_the_closest_edge() {
        // Already fully visible: stay put.
        assert_eq!(scroll_nearest(100.0, 200.0, 120.0, 180.0), 100.0);
        // Starts above the port: align the top edge.
        assert_eq!(scroll_nearest(100.0, 200.0, 80.0, 150.0), 80.0);
        // Ends below the port: align the bottom edge.
        assert_eq!(scroll_nearest(100.0, 200.0, 250.0, 320.0), 120.0);
        // Taller than the port: align the top edge.
        assert_eq!(scroll_nearest(100.0, 200.0, 150.0, 400.0), 150.0);
    }

    #[test]
    fn smooth_scroll_eases_from_start_to_target() {
        let start = Instant::now();
        let anim = ScrollAnim {
            from: point(px(0.0), px(40.0)),
            to: point(px(-200.0), px(-40.0)),
            start,
            duration: Duration::from_millis(400),
        };
        let (at_start, done) = anim.sample(start);
        assert_eq!((at_start.x, at_start.y, done), (px(0.0), px(40.0), false));
        let (mid, done) = anim.sample(start + Duration::from_millis(200));
        assert_eq!((mid.x, mid.y, done), (px(-100.0), px(0.0), false));
        let (end, done) = anim.sample(start + Duration::from_millis(900));
        assert_eq!((end.x, end.y, done), (px(-200.0), px(-40.0), true));
    }
}
