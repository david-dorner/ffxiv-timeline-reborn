//! The plain controlled text input of the settings modals.
//!
//! `AddPhaseModal`, `JobDefaultsModal` and `AbilityColorsModal` keep the typed text in their
//! own state and mark invalid input live: the text stays as typed, nothing is committed or
//! reverted on blur. That is the opposite of [`crate::ui::fields::DraftField`], so this
//! module only draws the frame (fill, border, focus ring) around the kit [`InputState`] and
//! leaves the state to the modal.

use gpui::{
    div, prelude::*, px, App, ElementId, Entity, Focusable as _, Hsla, SharedString, Stateful,
    Window,
};
use gpui_component::input::{Input, InputState};

use crate::ui::{
    focus,
    theme::{self, rgb_hex},
};

/// Padding and font of one input class, in rem.
#[derive(Clone, Copy, Debug)]
pub struct InputLook {
    pub pad_x: f32,
    pub pad_y: f32,
    pub font: f32,
}

/// The regular form input: 28px high, `0 0.5rem` padding, 0.85rem text (the same box as
/// `FieldLook::Form`).
pub const FORM_INPUT: InputLook = InputLook {
    pad_x: 0.5,
    pad_y: 0.0,
    font: 0.85,
};

/// The Add Phase modal's inputs.
pub const ADD_PHASE_INPUT: InputLook = FORM_INPUT;

/// The Job Defaults modal's inputs.
pub const JOB_DEFAULTS_INPUT: InputLook = FORM_INPUT;

/// The framed input. The returned element is a block that stretches in its flex parent;
/// callers add width rules and key handlers (Escape is not handled here).
pub fn plain_input(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    look: InputLook,
    invalid: bool,
    window: &Window,
    cx: &App,
) -> Stateful<gpui::Div> {
    let focused = state.focus_handle(cx).is_focused(window);
    let (border, text): (Hsla, Hsla) = if invalid {
        (rgb_hex(theme::DANGER_BORDER), rgb_hex(theme::DANGER_TEXT))
    } else {
        (rgb_hex(theme::BORDER_FIELD), rgb_hex(theme::TEXT))
    };
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(if focused {
            rgb_hex(focus::FOCUS_RING_INNER)
        } else {
            border
        })
        .bg(rgb_hex(theme::BG_FIELD))
        .px(theme::rem(look.pad_x))
        .py(theme::rem(look.pad_y))
        .h(px(theme::CONTROL_HEIGHT_REGULAR))
        .child(
            Input::new(state)
                .appearance(false)
                .text_color(text)
                .text_size(theme::rem(look.font))
                .line_height(theme::line_height(0.0, look.font))
                .p_0()
                .h_auto(),
        )
        .when(focused, |d| {
            d.child(focus::input_focus_ring(theme::RADIUS_SM))
        })
}

/// Builds the kit state with its placeholder and initial text.
pub fn input_state(
    value: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value = value.into();
    let placeholder = placeholder.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(value)
            .placeholder(placeholder)
    })
}
