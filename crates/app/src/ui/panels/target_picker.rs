//! The anchored 8-slot target picker used by the boss marker, the mit bar, the conflicts
//! panel rows (popover mode) and the mit inspector (embedded mode).
//!
//! Entry:
//!
//! ```ignore
//! let picker = cx.new(|cx| TargetPicker::new(props, window, cx));
//! ```
//!
//! The picker is a view with its own state, so a parent that re-renders with a new
//! selection must push it in; do it in the parent's `render`
//! (it only notifies when something changed):
//!
//! ```ignore
//! picker.update(cx, |p, cx| p.set_props(props, cx));
//! ```
//!
//! # Modes
//!
//! * Popover (`dismiss_on_outside_click == true`): a press
//!   outside the picker closes it, the root paints in a `deferred` layer (priority
//!   [`POPOVER_PRIORITY`]) so it lies over everything, and it registers
//!   itself with `AppState::set_popover_picker_open` while it exists so the global Delete /
//!   Escape / undo shortcuts defer to it.
//! * Embedded (`false`): paints in place, no outside-press
//!   dismissal, no registration. Escape still calls `on_close` (the inspector deselects).
//!
//! # Embedding in a panel
//!
//! Inside a panel the picker drops the popover chrome (minimum width, padding, fill, border,
//! shadow) and the conflicts panel collapses the grid to one column. A parent cannot style a
//! child, so chain [`TargetPicker::bare`] and [`TargetPicker::single_column`] on the
//! constructor:
//!
//! ```ignore
//! cx.new(|cx| TargetPicker::new(props, window, cx).bare().single_column())
//! ```
//!
//! [`TargetPicker::exclude_press`] names a trigger button whose press must not count as
//! "outside" (for example the Re-target button).
//!
//! [`TargetPicker::limit_mode`] turns it into the inspector's "Applies to" picker: the header
//! reads "Applies to (X of N)" and the last selected slot cannot be unselected.

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, deferred, div, point, prelude::*, px, Bounds, Context, DispatchPhase, FocusHandle,
    Hsla, IntoElement, MouseButton, MouseDownEvent, Pixels, Render, Subscription, Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    domain::types::{JobOrUnset, PlayerSlot},
    logic::target_picker::{
        header_text, limit_header_text, slot_label, slot_title, toggle_selection_keeping,
    },
};

use crate::{
    app::state::AppState,
    ui::{
        focus::{focus_ring_shadows, focus_ring_style},
        modal::popover_header,
        shared::{job_color, JobIcon, ValueCallback, WindowCallback},
        theme::{self, rgb_hex},
    },
};

/// `deferred` priority of the popover (menu bar 200, modal 100).
pub const POPOVER_PRIORITY: usize = 50;

/// Props of the [`TargetPicker`].
#[derive(Clone)]
pub struct TargetPickerProps {
    /// The 8 roster slots.
    pub roster: Vec<PlayerSlot>,
    pub selected_ids: Vec<String>,
    /// 1 for `affects: target` mits; up to 8 for the `targeted` boss pattern.
    pub max_selections: usize,
    /// Defaults to `max_selections` when `None` (header "(X/N)" vs "(X selected)").
    pub min_selections: Option<usize>,
    /// Slot ids that cannot be picked (rendered disabled).
    pub excluded_slot_ids: Vec<String>,
    pub on_change: ValueCallback<Vec<String>>,
    pub on_close: WindowCallback,
    /// `true` = popover (click-outside dismisses, registers the popover flag),
    /// `false` = embedded in a persistent panel.
    pub dismiss_on_outside_click: bool,
}

/// Bounds a trigger shares with the picker (see [`TargetPicker::exclude_press`]).
pub type PressBounds = Rc<Cell<Bounds<Pixels>>>;

/// An element that records its own bounds into `cell` every frame; add it as an absolute
/// `size_full` child of the trigger.
pub fn track_bounds(cell: PressBounds) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
        .absolute()
        .size_full()
}

pub struct TargetPicker {
    props: TargetPickerProps,
    bare: bool,
    single_column: bool,
    limit_mode: bool,
    bounds: PressBounds,
    exclude: Option<PressBounds>,
    focus: Vec<FocusHandle>,
    _subs: Vec<Subscription>,
}

impl TargetPicker {
    pub fn new(props: TargetPickerProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        // Escape closes the picker wherever the focus is.
        let this = cx.weak_entity();
        let window_id = window.window_handle().window_id();
        subs.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id || event.keystroke.key != "escape" {
                return;
            }
            if let Ok(close) = this.read_with(cx, |p, _| p.props.on_close.clone()) {
                close(window, cx);
            }
        }));
        if props.dismiss_on_outside_click {
            let id = cx.entity_id();
            AppState::get(cx).update(cx, |s, _| s.set_popover_picker_open(id, true));
            subs.push(cx.on_release(move |_, cx| {
                AppState::get(cx).update(cx, |s, _| s.set_popover_picker_open(id, false));
            }));
        }
        let focus = (0..props.roster.len()).map(|_| cx.focus_handle()).collect();
        Self {
            props,
            bare: false,
            single_column: false,
            limit_mode: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            exclude: None,
            focus,
            _subs: subs,
        }
    }

    /// No popover chrome (no padding, fill, border or shadow, no minimum width).
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Lays the slots out in one column instead of two.
    pub fn single_column(mut self) -> Self {
        self.single_column = true;
        self
    }

    /// The slot-limit form: the header counts against all slots and one slot always
    /// stays selected.
    pub fn limit_mode(mut self) -> Self {
        self.limit_mode = true;
        self
    }

    /// A press inside `bounds` (the trigger that toggles this picker) is not an outside press.
    pub fn exclude_press(mut self, bounds: PressBounds) -> Self {
        self.exclude = Some(bounds);
        self
    }

    /// The parent re-rendered with new props (selection, counts, roster, callbacks).
    /// Notifies only when something visible changed.
    pub fn set_props(&mut self, props: TargetPickerProps, cx: &mut Context<Self>) {
        let changed = props.roster != self.props.roster
            || props.selected_ids != self.props.selected_ids
            || props.max_selections != self.props.max_selections
            || props.min_selections != self.props.min_selections
            || props.excluded_slot_ids != self.props.excluded_slot_ids;
        self.props = props;
        if changed {
            cx.notify();
        }
    }
}

/// Moves the colour towards its luma by `amount` (0 = unchanged, 1 = fully gray).
fn grayscale(color: Hsla, amount: f32) -> Hsla {
    let mut c = color.to_rgb();
    let luma = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    c.r += (luma - c.r) * amount;
    c.g += (luma - c.g) * amount;
    c.b += (luma - c.b) * amount;
    c.into()
}

fn selection_ring() -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: rgb_hex(theme::TEXT_STRONG),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }
}

impl Render for TargetPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let props = &self.props;
        let min = props.min_selections.unwrap_or(props.max_selections);
        let popover = props.dismiss_on_outside_click;
        let header = if self.limit_mode {
            limit_header_text(props.selected_ids.len(), props.max_selections)
        } else {
            header_text(props.max_selections, min, props.selected_ids.len())
        };
        let keep_at_least = usize::from(self.limit_mode);

        let this = cx.weak_entity();
        let header_row = popover_header(window, "target-picker-close", header, {
            let on_close = props.on_close.clone();
            move |window, cx| on_close(window, cx)
        });

        let columns: u16 = if self.single_column { 1 } else { 2 };
        // In the conflicts panel the single-column grid uses the wider .35rem row gap.
        let gap = if self.single_column { 0.35 } else { 0.25 };
        let mut grid = div()
            .grid()
            .grid_cols(columns)
            .gap(theme::rem(gap))
            .w_full();
        for (i, slot) in props.roster.iter().enumerate() {
            let selected = props.selected_ids.contains(&slot.id);
            let excluded = props.excluded_slot_ids.contains(&slot.id);
            let is_unset = slot.job == JobOrUnset::Unset;
            let label = slot_label(slot);
            let title = slot_title(i, &label, excluded);
            let mut bg = if is_unset {
                rgb_hex(theme::BG_PANEL)
            } else {
                job_color(slot.job)
            };
            if excluded {
                bg = grayscale(bg, 0.6);
            }
            let mut shadows = Vec::new();
            if selected {
                shadows.push(selection_ring());
            }
            let mut focus_shadows = shadows.clone();
            focus_shadows.extend(focus_ring_shadows());
            let focus = self.focus[i].clone();
            let slot_id = slot.id.clone();
            let on_change = props.on_change.clone();
            let this = this.clone();
            let mut button = div()
                .id(("target-picker-slot", i))
                .track_focus(&focus.tab_stop(!excluded))
                .flex()
                .flex_row()
                .items_center()
                .gap(theme::rem(0.35))
                .w_full()
                .min_w_0()
                // The 20px job icon plus padding and border (31.6px).
                .h(px(20.0 + 2.0 * 0.3 * theme::REM + 2.0))
                .px(theme::rem(0.4))
                .py(theme::rem(0.3))
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(theme::overlay_a(0.18))
                .bg(bg)
                .shadow(shadows)
                .text_size(theme::rem(0.72))
                .line_height(theme::line_height(0.0, 0.72))
                .text_color(rgb_hex(if selected {
                    theme::TEXT_STRONG
                } else {
                    theme::TEXT_ON_ROLE_BRIGHT
                }))
                .when(is_unset, |d| d.opacity(0.55))
                .when(excluded, |d| d.opacity(0.35).cursor_not_allowed())
                .when(!excluded, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.border_color(theme::overlay_a(0.55)))
                        .focus_visible(move |s| focus_ring_style(s, focus_shadows))
                        .on_click(move |_, window, cx| {
                            let Ok(selected_now) =
                                this.read_with(cx, |p, _| p.props.selected_ids.clone())
                            else {
                                return;
                            };
                            let Ok((max, excluded_now)) = this.read_with(cx, |p, _| {
                                (p.props.max_selections, p.props.excluded_slot_ids.clone())
                            }) else {
                                return;
                            };
                            if let Some(next) = toggle_selection_keeping(
                                &selected_now,
                                &slot_id,
                                max,
                                &excluded_now,
                                keep_at_least,
                            ) {
                                on_change(next, window, cx);
                            }
                        })
                })
                .tooltip({
                    let title = title.clone();
                    move |window, cx| Tooltip::new(title.clone()).build(window, cx)
                });
            button = button
                .child(
                    div()
                        .flex_none()
                        .min_w(px(10.))
                        .text_right()
                        .text_size(theme::rem(0.65))
                        .line_height(theme::line_height(0.0, 0.65))
                        .text_color(theme::overlay_a(0.65))
                        .child((i + 1).to_string()),
                )
                .child(
                    JobIcon::new(("target-picker-icon", i), slot.job)
                        .size(px(20.))
                        .title(label.clone()),
                )
                .child(div().min_w_0().truncate().child(label));
            grid = grid.child(button);
        }

        let bounds = self.bounds.clone();
        let exclude = self.exclude.clone();
        let on_close = props.on_close.clone();
        let outside = canvas(
            {
                let bounds = bounds.clone();
                move |b, _, _| bounds.set(b)
            },
            move |_, _, window, _| {
                if !popover {
                    return;
                }
                let (bounds, exclude, on_close) =
                    (bounds.clone(), exclude.clone(), on_close.clone());
                // A mouse press outside the picker closes it.
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && !bounds.get().contains(&ev.position)
                        && !exclude
                            .as_ref()
                            .is_some_and(|e| e.get().contains(&ev.position))
                    {
                        on_close(window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let mut root = div()
            .id("target-picker")
            .relative()
            .flex()
            .flex_col()
            .gap(theme::rem(0.4))
            .child(outside)
            .child(header_row)
            .child(grid);
        if self.bare {
            root = root.min_w_0();
        } else {
            root = root
                .min_w(px(240.))
                .p(theme::rem(0.5))
                .bg(rgb_hex(theme::BG_OVERLAY))
                .border_1()
                .border_color(rgb_hex(theme::BORDER_STRONG))
                .rounded(px(theme::RADIUS_LG))
                .shadow(vec![gpui::BoxShadow {
                    color: theme::shadow_a(0.5),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(16.),
                    spread_radius: px(0.),
                    inset: false,
                }]);
        }
        if popover {
            // A press inside the picker must not reach what lies under it.
            deferred(
                root.block_mouse_except_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, _| {}),
            )
            .with_priority(POPOVER_PRIORITY)
            .into_any_element()
        } else {
            root.into_any_element()
        }
    }
}
