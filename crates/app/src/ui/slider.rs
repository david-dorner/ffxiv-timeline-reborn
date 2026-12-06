//! The app's range slider: 96x24 with a rounded outline track, a filled part up to a 14px
//! round thumb, drag or click to set, arrows step by 1, PageUp / PageDown by 10, Home / End
//! jump to the ends.
//!
//! The slider keeps its own value. The owner reads user changes from [`SliderChanged`] and
//! writes outside changes with [`Slider::set_value`].

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, DispatchPhase, EventEmitter, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    SharedString, Window,
};
use gpui_component::tooltip::Tooltip;

use super::{
    focus,
    theme::{self, rgb_hex},
};

const WIDTH: f32 = 96.0;
const HEIGHT: f32 = 24.0;
const THUMB: f32 = 14.0;
const TRACK: f32 = 8.0;

/// Emitted with the new value when the user moves the slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderChanged(pub f64);

pub struct Slider {
    id: SharedString,
    /// Tooltip prefix: "Column width" gives "Column width: 90px (48–240)".
    title: SharedString,
    min: f64,
    max: f64,
    value: f64,
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
}

impl EventEmitter<SliderChanged> for Slider {}

impl Slider {
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        range: (f64, f64),
        value: f64,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            min: range.0,
            max: range.1,
            value: value.clamp(range.0, range.1),
            focus: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
            dragging: false,
        }
    }

    /// Sets the value without emitting [`SliderChanged`].
    pub fn set_value(&mut self, value: f64, cx: &mut Context<Self>) {
        let value = value.clamp(self.min, self.max);
        if value != self.value {
            self.value = value;
            cx.notify();
        }
    }

    fn change(&mut self, value: f64, cx: &mut Context<Self>) {
        let value = value.clamp(self.min, self.max);
        if value != self.value {
            self.value = value;
            cx.emit(SliderChanged(value));
            cx.notify();
        }
    }

    fn change_from_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let travel = (f32::from(b.size.width) - THUMB).max(1.0);
        let frac = ((f32::from(x - b.origin.x) - THUMB / 2.0) / travel).clamp(0.0, 1.0);
        self.change(self.min + f64::from(frac) * (self.max - self.min), cx);
    }
}

impl Render for Slider {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (min, max) = (self.min, self.max);
        let frac = ((self.value - min) / (max - min)).clamp(0.0, 1.0) as f32;
        let thumb_left = frac * (WIDTH - THUMB);
        let focused = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let dragging = self.dragging;
        let bounds = self.bounds.clone();
        let view = cx.entity();
        let tooltip: SharedString = format!(
            "{}: {}px ({}\u{2013}{})",
            self.title, self.value as i64, min as i64, max as i64
        )
        .into();
        let track_top = px((HEIGHT - TRACK) / 2.0);
        div()
            .id(self.id.clone())
            .track_focus(&self.focus.clone().tab_stop(true))
            .relative()
            .flex_none()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .cursor_pointer()
            .child(
                canvas(
                    {
                        let bounds = bounds.clone();
                        move |b, _, _| bounds.set(b)
                    },
                    move |_, _, window, _| {
                        if !dragging {
                            return;
                        }
                        window.on_mouse_event({
                            let view = view.clone();
                            move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    view.update(cx, |this, cx| {
                                        this.change_from_x(ev.position.x, cx)
                                    });
                                }
                            }
                        });
                        window.on_mouse_event({
                            let view = view.clone();
                            move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    view.update(cx, |this, cx| {
                                        this.dragging = false;
                                        cx.notify();
                                    });
                                }
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            // Track: a 1px outline pill, unfilled part dark.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(track_top)
                    .w_full()
                    .h(px(TRACK))
                    .rounded(px(TRACK / 2.0))
                    .border_1()
                    .border_color(rgb_hex(theme::SLIDER_TRACK_BORDER))
                    .bg(rgb_hex(theme::SLIDER_TRACK)),
            )
            // Filled part up to the thumb centre.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(track_top)
                    .w(px(thumb_left + THUMB / 2.0))
                    .h(px(TRACK))
                    .rounded_l(px(TRACK / 2.0))
                    .bg(rgb_hex(theme::SLIDER_ACCENT)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(thumb_left))
                    .top(px((HEIGHT - THUMB) / 2.0))
                    .size(px(THUMB))
                    .rounded_full()
                    .bg(rgb_hex(theme::SLIDER_ACCENT)),
            )
            .when(focused, |d| d.child(focus::focus_ring(4.0)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus.clone(), cx);
                    this.dragging = true;
                    this.change_from_x(ev.position.x, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let v = this.value;
                let next = match ev.keystroke.key.as_str() {
                    "left" | "down" => Some(v - 1.0),
                    "right" | "up" => Some(v + 1.0),
                    "pagedown" => Some(v - 10.0),
                    "pageup" => Some(v + 10.0),
                    "home" => Some(min),
                    "end" => Some(max),
                    _ => None,
                };
                if let Some(n) = next {
                    this.change(n, cx);
                    cx.stop_propagation();
                }
            }))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
    }
}
