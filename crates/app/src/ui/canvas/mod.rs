//! The canvas view (toolbar, ruler, boss lane, player lanes, zoom).
//!
//! Entry: `cx.new(|cx| TimelineCanvas::new(window, cx))` (the editor main area, below the Canvas/Simple toggle).
//!
//! The scroll region is a GPUI `overflow_scroll` div inside a box that reserves room for the
//! 15px classic scrollbars. GPUI has no sticky positioning, so rows emulate sticky headers
//! through the [`frame::CanvasFrame`] global that `render` publishes.

pub mod boss_lane;
pub mod boss_placement_picker;
pub mod damage_chip;
pub mod frame;
pub mod gauge_sub_lane;
pub mod lane_model;
pub mod mit_bar;
pub mod mit_sub_lane;
pub mod palette;
pub mod phase_dividers;
pub mod player_lane;
pub mod pre_pull_shade;
pub mod ruler;
pub mod sub_lane_label;
pub mod toolbar;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    canvas, div, point, prelude::*, px, size, AnyElement, Bounds, Context, DispatchPhase, Entity,
    IntoElement, Pixels, Render, ScrollEvent, ScrollHandle, Subscription, Window,
};

use ffxiv_timeline_core::logic::{
    boss_lane::selected_hit_times,
    canvas::{min_px_per_sec_for_viewport, visible_slots, wheel_zoom},
    view_state::{focused_phase_range, ChipPosition},
};
use ffxiv_timeline_core::state::timeline_store::SelectedKind;

use crate::{
    app::state::AppState,
    ui::{scrollbar::classic_scrollbars, shared::observe_state, theme},
};
use boss_lane::BossLane;
use frame::CanvasFrame;
use palette::{CanvasPalette, BOSS_ROW_BORDER};
use player_lane::{PlayerChipRow, PlayerLane, SlotMitGroup};
use toolbar::ZoomToolbar;

/// Width of the classic scrollbars (`theme::SCROLLBAR_WIDTH`).
const SCROLLBAR: f32 = theme::SCROLLBAR_WIDTH;

/// What the wheel handler needs from the last render.
#[derive(Clone, Copy, Default)]
struct Geometry {
    label_region: f32,
    viewport_w: f32,
    /// `lane_duration_sec - start_sec`.
    span_sec: f64,
}

pub struct TimelineCanvas {
    state: Entity<AppState>,
    toolbar: Entity<ZoomToolbar>,
    boss_lane: Entity<BossLane>,
    scroll: ScrollHandle,
    /// The phase focus last rendered; a change scrolls back to the left edge.
    focus_seen: Option<String>,
    /// Window bounds of the scroll box (viewport plus the reserved scrollbars), last paint.
    outer: Rc<Cell<Bounds<Pixels>>>,
    geometry: Rc<Cell<Geometry>>,
    scroll_anim: Rc<RefCell<Option<frame::ScrollAnim>>>,
    /// Window bounds of the open placement picker; wheel events over it never zoom or scroll.
    picker_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// See `CanvasFrame::pinned_top`.
    pinned_top: Rc<Cell<f32>>,
    _state_sub: Subscription,
}

impl TimelineCanvas {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            toolbar: cx.new(ZoomToolbar::new),
            boss_lane: cx.new(|cx| BossLane::new(window, cx)),
            scroll: ScrollHandle::new(),
            focus_seen: None,
            outer: Rc::new(Cell::new(Bounds::default())),
            geometry: Rc::new(Cell::new(Geometry::default())),
            scroll_anim: Rc::new(RefCell::new(None)),
            picker_bounds: Rc::new(Cell::new(None)),
            pinned_top: Rc::new(Cell::new(0.0)),
            _state_sub: sub,
        }
    }

    /// Ctrl / Alt + wheel zooms around the cursor; Shift + wheel scrolls sideways.
    /// Returns whether the event was consumed.
    fn on_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let outer = self.outer.get();
        if !outer.contains(&ev.position)
            || self
                .picker_bounds
                .get()
                .is_some_and(|b| b.contains(&ev.position))
            || self.state.read(cx).modal_layer_open()
        {
            return false;
        }
        let geo = self.geometry.get();
        let dy = f32::from(ev.delta.pixel_delta(px(20.0)).y);
        let offset = self.scroll.offset();
        if ev.modifiers.control || ev.modifiers.alt {
            let (old, min) = {
                let zoom = self.state.read(cx).view().zoom;
                (zoom.px_per_sec, zoom.min_px_per_sec)
            };
            let track_left = f64::from(outer.origin.x) + f64::from(geo.label_region)
                - f64::from(-offset.x.min(px(0.0)));
            // `wheel_zoom` takes a negative delta for wheel up; GPUI reports wheel up as a positive delta.
            let result = wheel_zoom(
                old,
                min,
                f64::from(-dy),
                f64::from(ev.position.x),
                track_left,
                f64::from(-offset.x),
            );
            if let Some(z) = result {
                self.state.update(cx, |s, cx| {
                    s.update_view(cx, |v| v.zoom.set_zoom(z.new_px_per_sec))
                });
                let content = geo.label_region + (geo.span_sec * z.new_px_per_sec) as f32;
                let max_x = (content - geo.viewport_w).max(0.0);
                let x = (z.new_scroll_left as f32).clamp(0.0, max_x);
                self.scroll.set_offset(point(px(-x), offset.y));
                cx.notify();
            }
            return true;
        }
        if ev.modifiers.shift {
            let max = self.scroll.max_offset();
            let x = (f32::from(offset.x) + dy).clamp(-f32::from(max.x), 0.0);
            self.scroll.set_offset(point(px(x), offset.y));
            cx.notify();
            return true;
        }
        false
    }
}

impl Render for TimelineCanvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("TimelineCanvas");
        let app = self.state.read(cx);
        let Some(timeline) = app.timeline() else {
            return div().into_any_element();
        };
        let view = app.view().clone();
        let selected_times = app
            .selected_instance()
            .filter(|s| s.kind == SelectedKind::Boss)
            .map(|s| selected_hit_times(&timeline.boss_ability_instances, &s.id))
            .unwrap_or_default();
        let chip_position = view.chip_layout.position;
        let separated = chip_position != ChipPosition::Interleaved;
        let palette = CanvasPalette::of(theme::is_light());
        let focus_range = focused_phase_range(
            &timeline.phases,
            view.phase_focus.as_deref(),
            timeline.metadata.fight_duration_sec,
            timeline.metadata.pre_pull_duration_sec.unwrap_or(0.0),
        );
        let metrics = view.zoom.metrics_in(Some(&timeline), focus_range);
        if self.focus_seen != view.phase_focus {
            self.focus_seen = view.phase_focus.clone();
            self.scroll
                .set_offset(point(px(0.0), self.scroll.offset().y));
        }
        let label_region = CanvasFrame::label_region_for(chip_position);

        // Scroll box geometry from the last paint: classic scrollbars take 15px each when
        // the content overflows (the vertical one decides on the content height the scroll
        // region reported last frame).
        let outer = self.outer.get();
        let (avail_w, avail_h) = (f32::from(outer.size.width), f32::from(outer.size.height));
        let content_w = (label_region + metrics.lane_width_px as f32).max(0.0);
        let last = self.scroll.bounds();
        let content_h = f32::from(self.scroll.max_offset().y) + f32::from(last.size.height);
        let mut need_v = content_h > avail_h + 0.5;
        let mut need_h = content_w > avail_w + 0.5;
        if need_v && !need_h {
            need_h = content_w > avail_w - SCROLLBAR + 0.5;
        }
        if need_h && !need_v {
            need_v = content_h > avail_h - SCROLLBAR + 0.5;
        }
        let viewport_w = (avail_w - if need_v { SCROLLBAR } else { 0.0 }).max(0.0);
        let viewport_h = (avail_h - if need_h { SCROLLBAR } else { 0.0 }).max(0.0);
        let content_width = content_w.max(viewport_w);

        // Floor zoom at "the full fight fits in the visible track region".
        let fight = metrics.lane_duration_sec;
        let pre_pull = -metrics.start_sec;
        if viewport_w > 0.0 {
            if let Some(min) =
                min_px_per_sec_for_viewport(f64::from(viewport_w), chip_position, fight, pre_pull)
            {
                if (min - view.zoom.min_px_per_sec).abs() > 1e-9 {
                    let state = self.state.clone();
                    window.defer(cx, move |_, cx| {
                        state.update(cx, |s, cx| {
                            s.update_view(cx, |v| v.zoom.set_min_px_per_sec(min))
                        });
                    });
                }
            }
        }

        if frame::advance_scroll(&self.scroll_anim, &self.scroll) {
            window.request_animation_frame();
        }
        let offset = self.scroll.offset();
        let frame = CanvasFrame {
            px_per_sec: metrics.px_per_sec,
            start_sec: metrics.start_sec,
            lane_duration_sec: metrics.lane_duration_sec,
            fight_end_sec: timeline.metadata.fight_duration_sec,
            lane_width_px: metrics.lane_width_px,
            content_width,
            separated,
            palette,
            label_region_px: label_region,
            scroll_x: (-f32::from(offset.x)).max(0.0),
            scroll_y: (-f32::from(offset.y)).max(0.0),
            viewport: size(px(viewport_w), px(viewport_h)),
            viewport_origin: outer.origin,
            scroll: self.scroll.clone(),
            boss_guides: view.boss_guides.visible,
            selected_hit_times: Rc::new(selected_times),
            scroll_anim: self.scroll_anim.clone(),
            picker_bounds: self.picker_bounds.clone(),
            pinned_top: self.pinned_top.clone(),
        };
        cx.set_global(frame);
        self.geometry.set(Geometry {
            label_region,
            viewport_w,
            span_sec: metrics.lane_duration_sec - metrics.start_sec,
        });

        let slots = visible_slots(&timeline.roster, &view.lanes.hidden_slot_ids);
        // Interleaved: one parent lane per slot. Top / Bottom: a chip section (one row per slot)
        // and a mit canvas (one group per slot), in the order the chip position says.
        let lanes: Vec<AnyElement> = if separated {
            let chip_section = div()
                .flex()
                .flex_col()
                .flex_none()
                .when(chip_position == ChipPosition::Top, |d| {
                    d.border_b(px(BOSS_ROW_BORDER))
                        .border_color(palette.chip_section_border)
                })
                .when(chip_position == ChipPosition::Bottom, |d| {
                    d.border_t(px(BOSS_ROW_BORDER))
                        .border_color(palette.chip_section_border)
                })
                .children(
                    slots
                        .iter()
                        .map(|(index, slot)| PlayerChipRow::new((*slot).clone(), *index)),
                );
            let mit_canvas = div().flex().flex_col().flex_auto().children(
                slots
                    .iter()
                    .map(|(index, slot)| SlotMitGroup::new((*slot).clone(), *index)),
            );
            if chip_position == ChipPosition::Top {
                vec![
                    chip_section.into_any_element(),
                    mit_canvas.into_any_element(),
                ]
            } else {
                vec![
                    mit_canvas.into_any_element(),
                    chip_section.into_any_element(),
                ]
            }
        } else {
            slots
                .into_iter()
                .map(|(index, slot)| PlayerLane::new(slot.clone(), index).into_any_element())
                .collect()
        };

        // At least viewport height, as wide as the content.
        let content = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(content_width))
            .min_h(px(viewport_h))
            .child(ruler::Ruler::new())
            .child(self.boss_lane.clone())
            .children(lanes);

        let this = cx.entity();
        let outer_cell = self.outer.clone();
        let scroll_area = div()
            .id("lane-scroll")
            .absolute()
            .top_0()
            .left_0()
            .w(px(viewport_w))
            .h(px(viewport_h))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .bg(palette.scroll_bg)
            .child(content);

        // The toolbar over the scroll region.
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(self.toolbar.clone())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        // Measures the scroll box and installs the capture-phase wheel hook
                        // (it must run before the scroll div's own bubble-phase listener).
                        canvas(
                            {
                                let this = this.clone();
                                move |bounds, window, cx| {
                                    if outer_cell.get() != bounds {
                                        outer_cell.set(bounds);
                                        let this = this.clone();
                                        window.defer(cx, move |_, cx| {
                                            this.update(cx, |_, cx| cx.notify())
                                        });
                                    }
                                }
                            },
                            move |_, _, window, _| {
                                window.on_mouse_event(move |ev: &ScrollEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Capture
                                        && this.update(cx, |t, cx| t.on_wheel(ev, cx))
                                    {
                                        cx.stop_propagation();
                                    }
                                });
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(scroll_area)
                    .child(classic_scrollbars(
                        "lane-scrollbar",
                        &self.scroll,
                        need_v,
                        need_h,
                    )),
            )
            .into_any_element()
    }
}
