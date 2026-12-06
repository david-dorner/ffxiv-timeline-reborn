//! The mit picker popover of the Simple grid cells.
//!
//! Lists the slot job's parent mits (gated children are never offered) with their availability
//! at the row's exact effect time (`logic::simple_grid_mit_picker`), picks one, adds it and
//! selects it so the Mit inspector takes over.
//!
//! Entry: `cx.new(|cx| SimpleGridMitPicker::new(slot, effect_time, on_close, window, cx))`. The
//! grid positions it (absolute, below the cell); this view paints only the box.
//!
//! Dismissal: a press outside the box, or Escape (the editor's Delete / Escape / undo shortcuts
//! defer to it while it exists, through `set_popover_picker_open`).

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, prelude::*, px, App, Bounds, Context, DispatchPhase, ElementId, FontWeight,
    IntoElement, MouseButton, MouseDownEvent, Pixels, Render, SharedString, Subscription, Window,
};
use gpui_component::scroll::ScrollableElement;

use ffxiv_timeline_core::{
    domain::{
        hit_series::flat_hits,
        types::{MitigationType, PlayerSlot},
    },
    logic::simple_grid_mit_picker::{
        apply_default_lead, compute_mit_availability, picker_head, picker_parents,
        plan_parent_pick, PICKER_EMPTY_TEXT,
    },
    state::timeline_store::MitInstanceInput,
};

use crate::{
    app::state::AppState,
    ui::{
        focus,
        modal::popover_header,
        shared::{MitIcon, WindowCallback},
        theme::{self, rem, rgb_hex},
    },
};

use super::table::text_width;

/// Minimum width of the picker box.
const MIN_WIDTH: f32 = 220.0;
/// An item's font and its reason's (`0.78rem`, `0.68rem`), icon size and gap (`0.4rem`).
const ITEM_REM: f32 = 0.78;
const REASON_REM: f32 = 0.68;
const ICON: f32 = 18.0;
const ITEM_GAP: f32 = 6.4;
/// Horizontal chrome around an item's content: borders, box padding (0.3rem) and item padding (0.4rem).
const CHROME: f32 = 2.0 + 2.0 * 4.8 + 2.0 * 6.4;

pub struct SimpleGridMitPicker {
    state: gpui::Entity<AppState>,
    slot: PlayerSlot,
    effect_time: f64,
    on_close: WindowCallback,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _subs: Vec<Subscription>,
}

impl SimpleGridMitPicker {
    pub fn new(
        slot: PlayerSlot,
        effect_time: f64,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (state, observe) = crate::ui::shared::observe_state(cx);
        let on_close: WindowCallback = Rc::new(on_close);
        let mut subs = vec![observe];

        // Escape closes the picker, whichever element has focus.
        let this = cx.weak_entity();
        let window_id = window.window_handle().window_id();
        subs.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id || event.keystroke.key != "escape" {
                return;
            }
            if let Ok(close) = this.read_with(cx, |p, _| p.on_close.clone()) {
                close(window, cx);
            }
        }));
        // Registered while open so the editor's global shortcuts leave Escape to the picker.
        let id = cx.entity_id();
        state.update(cx, |s, _| s.set_popover_picker_open(id, true));
        subs.push(cx.on_release(move |_, cx| {
            AppState::get(cx).update(cx, |s, _| s.set_popover_picker_open(id, false));
        }));
        Self {
            state,
            slot,
            effect_time,
            on_close,
            bounds: Rc::new(Cell::new(Bounds::default())),
            _subs: subs,
        }
    }

    /// Adds the mit at the default lead before the clicked hit (a parent mit is then
    /// dropped back so its last auto-spawned child lands on the hit), selects it and
    /// closes.
    fn pick(
        &mut self,
        mt: &'static MitigationType,
        charge_row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let evaluation = self.state.read(cx).evaluation();
        let hit_times: Vec<f64> = flat_hits(&timeline.boss_ability_instances)
            .iter()
            .map(|b| b.effect_time)
            .collect();
        let offset = self.state.read(cx).app_settings().default_lead_offset_sec;
        let cast_time = apply_default_lead(
            self.effect_time,
            offset,
            mt.duration_seconds,
            -timeline.metadata.pre_pull_duration_sec.unwrap_or(0.0),
            &hit_times,
            |t| {
                compute_mit_availability(
                    mt,
                    &self.slot.id,
                    t,
                    &timeline.mitigation_instances,
                    &evaluation.per_instance,
                )
                .available
            },
        );
        let charge_row = if cast_time == self.effect_time {
            charge_row
        } else {
            compute_mit_availability(
                mt,
                &self.slot.id,
                cast_time,
                &timeline.mitigation_instances,
                &evaluation.per_instance,
            )
            .charge_row
        };
        let plan = plan_parent_pick(
            mt,
            &self.slot.id,
            cast_time,
            charge_row,
            &timeline.mitigation_instances,
            &evaluation.per_instance,
            &hit_times,
        );
        let input = MitInstanceInput {
            type_id: mt.id.clone(),
            player_slot_id: self.slot.id.clone(),
            effect_time: plan.effect_time,
            target_slot_ids: Vec::new(),
            charge_row: Some(plan.charge_row as u32),
            parent_instance_id: None,
            held_duration_seconds: None,
        };
        let added = self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.add_mitigation_instance(input))
        });
        if let Ok(id) = added {
            self.state
                .update(cx, |s, cx| s.select_mit_instance(&id, cx));
        }
        (self.on_close)(window, cx);
    }
}

impl Render for SimpleGridMitPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (all_mits, evaluation) = {
            let app = self.state.read(cx);
            (
                app.timeline()
                    .map(|t| t.mitigation_instances.clone())
                    .unwrap_or_default(),
                app.evaluation(),
            )
        };
        let parents = picker_parents(self.slot.job);

        // Shrink-to-fit: the box is `MIN_WIDTH` wide, wider only when an item's minimum content
        // (icon, longest name word, reason) needs it.
        let mut min_content = 0.0_f32;
        let mut list = div().flex().flex_col().w_full();
        if parents.is_empty() {
            list = list.child(
                div()
                    .px(rem(0.4))
                    .py(rem(0.4))
                    .text_size(rem(0.76))
                    .line_height(theme::line_height(0.0, 0.76))
                    .text_color(rgb_hex(theme::GRID_EMPTY_TEXT))
                    .child(PICKER_EMPTY_TEXT),
            );
        }
        for (i, mt) in parents.into_iter().enumerate() {
            let avail = compute_mit_availability(
                mt,
                &self.slot.id,
                self.effect_time,
                &all_mits,
                &evaluation.per_instance,
            );
            let word = mt
                .name
                .split_whitespace()
                .map(|w| text_width(window, w, ITEM_REM, FontWeight::NORMAL))
                .fold(0.0_f32, f32::max);
            let reason = avail.reason.as_ref().map_or(0.0, |r| {
                ITEM_GAP + text_width(window, r, REASON_REM, FontWeight::NORMAL)
            });
            min_content = min_content.max(ICON + ITEM_GAP + word + reason);
            list = list.child(self.item(
                window,
                cx,
                i,
                mt,
                avail.available,
                avail.charge_row,
                avail.reason,
            ));
        }

        let bounds = self.bounds.clone();
        let view = cx.entity();
        let on_close = self.on_close.clone();
        div()
            .id("sg-picker")
            .relative()
            .flex()
            .flex_col()
            .w(px(MIN_WIDTH.max(min_content + CHROME)))
            .max_h(px(320.0))
            .bg(rgb_hex(theme::BG_POPOVER))
            .border_1()
            .border_color(rgb_hex(theme::GRID_PICKER_BORDER))
            .rounded(px(theme::RADIUS_MD))
            .shadow(vec![gpui::BoxShadow {
                color: theme::grid_picker_shadow(),
                offset: gpui::point(px(0.0), px(4.0)),
                blur_radius: px(16.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .text_size(rem(0.78))
            .text_color(rgb_hex(theme::TEXT_TOGGLE))
            // A press inside must not reach the grid behind (cell add button, rows).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                canvas(
                    {
                        let bounds = bounds.clone();
                        move |b, _, _| bounds.set(b)
                    },
                    move |_, _, window, _| {
                        // A press outside the box closes it (capture phase).
                        let bounds = bounds.clone();
                        let on_close = on_close.clone();
                        let _ = &view;
                        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture
                                && !bounds.get().contains(&ev.position)
                            {
                                on_close(window, cx);
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id("sg-picker-scroll")
                    .flex()
                    .flex_col()
                    .p(rem(0.3))
                    .child(
                        div()
                            .px(rem(0.4))
                            .pt(rem(0.25))
                            .pb(rem(0.35))
                            .child(popover_header(
                                window,
                                "sg-picker-close",
                                picker_head(self.effect_time),
                                {
                                    let on_close = self.on_close.clone();
                                    move |window, cx| on_close(window, cx)
                                },
                            )),
                    )
                    .child(list)
                    .overflow_y_scrollbar(),
            )
    }
}

impl SimpleGridMitPicker {
    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        index: usize,
        mt: &'static MitigationType,
        available: bool,
        charge_row: usize,
        reason: Option<String>,
    ) -> impl IntoElement {
        let id: SharedString = format!("sg-picker-item-{index}").into();
        let handle = window
            .use_keyed_state(ElementId::from(id.clone()), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let ring = available && handle.is_focused(window) && window.last_input_was_keyboard();
        let title: SharedString = reason.clone().unwrap_or_else(|| mt.name.clone()).into();
        let mut row = div()
            .id(ElementId::from(id))
            .relative()
            .flex()
            .items_center()
            .gap(rem(0.4))
            .w_full()
            .px(rem(0.4))
            .py(rem(0.3))
            .rounded(px(theme::RADIUS_SM))
            .text_size(rem(ITEM_REM))
            // Line box height for 12.48px Segoe UI: 13 + 3, rounded separately.
            .line_height(px(16.0))
            .child(
                MitIcon::new(("sg-picker-icon", index), mt.name.clone())
                    .size(px(18.0))
                    .title(mt.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(mt.name.clone())),
            )
            .children(reason.map(|r| {
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(rem(0.68))
                    .line_height(theme::line_height(0.0, 0.68))
                    .text_color(rgb_hex(theme::GRID_PICKER_REASON))
                    .child(SharedString::from(r))
            }));
        if !available {
            // Unavailable: dimmed, not-allowed cursor; no hover, focus or click.
            return row
                .opacity(0.45)
                .cursor_not_allowed()
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                })
                .into_any_element();
        }
        let key_pick = cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                this.pick(mt, charge_row, window, cx);
                cx.stop_propagation();
            }
        });
        row = row
            .track_focus(&handle.clone().tab_stop(true))
            .cursor_pointer()
            .hover(|s| s.bg(rgb_hex(theme::GRID_PICKER_ITEM_HOVER)))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick(mt, charge_row, window, cx);
            }))
            .on_key_down(key_pick)
            .when(ring, |d| {
                d.bg(rgb_hex(theme::GRID_PICKER_ITEM_HOVER))
                    .child(focus::focus_ring(theme::RADIUS_SM))
            });
        row.into_any_element()
    }
}
