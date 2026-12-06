//! Text controls of the Boss ability panel forms: a single-line input and a 2-row textarea
//! whose text the parent reads when it needs it (the forms act on Enter / blur / click, not
//! through the draft-commit fields of `ui::fields`).

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, Context, DispatchPhase, Entity,
    EventEmitter, FocusHandle, Focusable as _, Hsla, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, SharedString, Subscription, Window,
};
use gpui_component::{
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    Sizable as _, Size,
};

use ffxiv_timeline_core::util::{truncate_utf16, utf16_len};

use crate::ui::{
    focus::focus_ring,
    theme::{self, rgb_hex},
};

/// The visual variants of a plain control, by where it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainLook {
    /// Timecode field of the add-placement row (fills the row).
    PlacementTimecode,
    /// Text input of the new-type form.
    FormInput,
    /// Description textarea of an expanded type.
    TypeTextarea,
    /// Description textarea of the new-type form.
    FormTextarea,
}

struct Values {
    bg: theme::Token,
    border: theme::Token,
    font_rem: f32,
    pad_x: f32,
    pad_y: f32,
}

impl PlainLook {
    fn values(self) -> Values {
        match self {
            PlainLook::PlacementTimecode => Values {
                bg: theme::BG_FIELD_DENSE,
                border: theme::BORDER_SUBTLE,
                font_rem: 0.8,
                pad_x: 0.3,
                pad_y: 0.2,
            },
            PlainLook::FormInput => Values {
                bg: theme::BG_FIELD,
                border: theme::BORDER_FIELD,
                font_rem: 0.78,
                pad_x: 0.4,
                pad_y: 0.0,
            },
            PlainLook::TypeTextarea | PlainLook::FormTextarea => Values {
                bg: theme::BG_FIELD,
                border: theme::BORDER_FIELD,
                font_rem: 0.78,
                pad_x: 0.4,
                pad_y: 0.25,
            },
        }
    }

    /// Outer height of a 1-row textarea.
    fn single_row_height(self) -> f32 {
        let v = self.values();
        f32::from(theme::line_normal(v.font_rem * theme::REM)) + 2.0 * v.pad_y * theme::REM + 2.0
    }

    /// Outer height of a 2-row textarea (two normal-height lines + padding + border).
    fn textarea_height(self) -> f32 {
        let v = self.values();
        2.0 * f32::from(theme::line_normal(v.font_rem * theme::REM))
            + 2.0 * v.pad_y * theme::REM
            + 2.0
    }
}

/// What a [`PlainInput`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainEvent {
    /// The text changed.
    Changed,
    /// Enter was pressed.
    Enter,
    /// Escape was pressed while the field had the focus.
    Escape,
}

pub struct PlainInput {
    input: Entity<InputState>,
    look: PlainLook,
    /// Maximum length in UTF-16 code units.
    max_len: Option<usize>,
    _sub: Subscription,
}

/// Cuts text typed or pasted past the length limit.
fn clamp_len(max_len: Option<usize>, text: &str, set: impl FnOnce(String)) {
    if let Some(max) = max_len {
        if utf16_len(text) > max {
            set(truncate_utf16(text, max).to_string());
        }
    }
}

impl EventEmitter<PlainEvent> for PlainInput {}

impl PlainInput {
    pub fn new(
        look: PlainLook,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.into();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    clamp_len(this.max_len, &text, |clipped| {
                        input.update(cx, |s, cx| s.set_value(clipped, window, cx));
                    });
                    cx.emit(PlainEvent::Changed);
                }
                InputEvent::PressEnter { .. } => cx.emit(PlainEvent::Enter),
                _ => {}
            },
        );
        Self {
            input,
            look,
            max_len: None,
            _sub: sub,
        }
    }

    pub fn max_len(mut self, max_len: usize) -> Self {
        self.max_len = Some(max_len);
        self
    }

    pub fn text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for PlainInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let v = self.look.values();
        let focused = self.input.focus_handle(cx).is_focused(window);
        let color: Hsla = rgb_hex(theme::TEXT);
        div()
            .id("plain-input")
            .relative()
            .flex()
            .items_center()
            .w_full()
            .when(self.look == PlainLook::FormInput, |d| {
                d.h(px(theme::CONTROL_HEIGHT_COMPACT))
            })
            .px(theme::rem(v.pad_x))
            .py(theme::rem(v.pad_y))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(v.border))
            .bg(rgb_hex(v.bg))
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.emit(PlainEvent::Escape);
                    cx.stop_propagation();
                }
            }))
            .child(
                Input::new(&self.input)
                    .appearance(false)
                    .text_color(color)
                    .text_size(theme::rem(v.font_rem))
                    .line_height(theme::line_height(0.0, v.font_rem))
                    .p_0()
                    .h_auto(),
            )
            .when(focused, |d| d.child(focus_ring(theme::RADIUS_SM)))
    }
}

/// What a [`PlainTextarea`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextareaEvent {
    /// The control lost the focus.
    Blur,
}

pub struct PlainTextarea {
    state: Entity<TextareaState>,
    look: PlainLook,
    max_len: Option<usize>,
    /// Height the user dragged the resize grip to, beyond the 2-row default (vertical resize only).
    extra_height: f32,
    /// Pointer y and `extra_height` when the grip was pressed.
    resize_from: Option<(f32, f32)>,
    _sub: Subscription,
}

/// Pixels of the textarea resize grip: two diagonal strokes, a light pixel (`#a3a3a3`) after
/// a dark one (`#0a0a0a`), as `(right, bottom)` distances in px from the border box corner.
const GRIP_DARK: [(f32, f32); 10] = [
    (4.0, 10.0),
    (5.0, 9.0),
    (6.0, 8.0),
    (7.0, 7.0),
    (8.0, 6.0),
    (9.0, 5.0),
    (10.0, 4.0),
    (4.0, 6.0),
    (5.0, 5.0),
    (6.0, 4.0),
];
const GRIP_LIGHT: [(f32, f32); 8] = [
    (4.0, 9.0),
    (5.0, 8.0),
    (6.0, 7.0),
    (7.0, 6.0),
    (8.0, 5.0),
    (9.0, 4.0),
    (4.0, 5.0),
    (5.0, 4.0),
];
/// Side of the square grip hit area.
const GRIP_HIT: f32 = 15.0;

impl EventEmitter<TextareaEvent> for PlainTextarea {}

impl PlainTextarea {
    pub fn new(look: PlainLook, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = text.to_string();
        let state = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).rows(2);
            state.set_value(text, window, cx);
            state
        });
        let sub = cx.subscribe_in(
            &state,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    clamp_len(this.max_len, &text, |clipped| {
                        state.update(cx, |s, cx| s.set_value(clipped, window, cx));
                    });
                }
                InputEvent::Blur => cx.emit(TextareaEvent::Blur),
                _ => {}
            },
        );
        Self {
            state,
            look,
            max_len: None,
            extra_height: 0.0,
            resize_from: None,
            _sub: sub,
        }
    }

    pub fn max_len(mut self, max_len: usize) -> Self {
        self.max_len = Some(max_len);
        self
    }

    /// Drag the grip to pointer height `y`.
    fn resize_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((from_y, from_extra)) = self.resize_from else {
            return;
        };
        // One row is as small as the box gets.
        let min_extra = -(self.look.textarea_height() - self.look.single_row_height());
        self.extra_height = (from_extra + y - from_y).max(min_extra);
        cx.notify();
    }

    pub fn text(&self, cx: &gpui::App) -> String {
        self.state.read(cx).value().to_string()
    }

    pub fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.state.focus_handle(cx)
    }

    /// Replaces the text, so the value follows the document.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.state.update(cx, |s, cx| s.set_value(text, window, cx));
    }
}

impl Render for PlainTextarea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let v = self.look.values();
        let focused = self.state.focus_handle(cx).is_focused(window);
        let resizing = self.resize_from.is_some();
        let view = cx.entity();
        let grip = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for (list, color) in [
                    (&GRIP_DARK[..], theme::GRIP_SHADE),
                    (&GRIP_LIGHT[..], theme::GRIP_LINE),
                ] {
                    for (right, bottom) in list {
                        // The distances are from the border box; this canvas sits inside the border.
                        let origin = point(
                            bounds.right() + px(1.) - px(*right),
                            bounds.bottom() + px(1.) - px(*bottom),
                        );
                        window.paint_quad(fill(
                            Bounds::new(origin, size(px(1.), px(1.))),
                            rgb_hex(color),
                        ));
                    }
                }
                if resizing {
                    window.on_mouse_event({
                        let view = view.clone();
                        move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                view.update(cx, |this, cx| {
                                    this.resize_to(f32::from(ev.position.y), cx)
                                });
                            }
                        }
                    });
                    window.on_mouse_event({
                        let view = view.clone();
                        move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                view.update(cx, |this, cx| {
                                    this.resize_from = None;
                                    cx.notify();
                                });
                            }
                        }
                    });
                }
            },
        )
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(GRIP_HIT));
        div()
            .id("plain-textarea")
            .relative()
            .w_full()
            .h(px(self.look.textarea_height() + self.extra_height))
            // The kit pads a multi-line editor by 4px at `Size::XSmall` (vertically 0): take that
            // off the horizontal padding.
            .pl(px((v.pad_x * theme::REM - 4.0).max(0.0)))
            .pr(px((v.pad_x * theme::REM - 4.0).max(0.0)))
            .py(theme::rem(v.pad_y))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(v.border))
            .bg(rgb_hex(v.bg))
            .child(
                Textarea::new(&self.state)
                    .with_size(Size::XSmall)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .p_0()
                    .text_color(rgb_hex(theme::TEXT))
                    .text_size(theme::rem(v.font_rem))
                    .line_height(theme::line_height(0.0, v.font_rem)),
            )
            .when(focused, |d| d.child(focus_ring(theme::RADIUS_SM)))
            .child(
                div()
                    .id("plain-textarea-grip")
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(GRIP_HIT))
                    .cursor_ns_resize()
                    .child(grip)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.resize_from = Some((f32::from(ev.position.y), this.extra_height));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }
}
