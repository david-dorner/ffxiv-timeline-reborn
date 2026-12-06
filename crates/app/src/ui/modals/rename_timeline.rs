//! The Rename dialog of a library timeline on the home screen.
//!
//! Opened and owned by the home screen, which drops it when the view emits
//! [`RenameEvent::Close`]. Escape closes only while the input has focus, so the shell's
//! own Escape handling is switched off.

use ffxiv_timeline_core::{domain::types::MAX_NAME_LEN, persistence::library::clean_timeline_name};
use gpui::{
    div, prelude::*, Context, Entity, EventEmitter, Focusable as _, IntoElement, KeyDownEvent,
    Render, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use super::form_input::{input_state, plain_input, ADD_PHASE_INPUT};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        fields::limit_length,
        modal::{form_actions, modal_field, Modal},
        theme::{self, rgb_hex},
    },
};

/// The dialog is finished (renamed or cancelled).
pub enum RenameEvent {
    Close,
}

pub struct RenameTimelineModal {
    id: String,
    original: String,
    input: Entity<InputState>,
    error: Option<String>,
    focused: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<RenameEvent> for RenameTimelineModal {}

impl RenameTimelineModal {
    pub fn new(id: String, name: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input_state(name.clone(), "", window, cx);
        limit_length(&input, MAX_NAME_LEN, cx);
        let sub = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::Change => {
                if this.error.take().is_some() {
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        Self {
            id,
            original: name,
            input,
            error: None,
            focused: false,
            _subs: vec![sub],
        }
    }

    fn cleaned(&self, cx: &gpui::App) -> Option<String> {
        clean_timeline_name(&self.input.read(cx).value())
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.cleaned(cx) else {
            return;
        };
        if name == self.original {
            cx.emit(RenameEvent::Close);
            return;
        }
        let id = self.id.clone();
        let result =
            AppState::get(cx).update(cx, |s, cx| s.rename_library_timeline(&id, &name, cx));
        match result {
            Ok(()) => cx.emit(RenameEvent::Close),
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }
}

impl Render for RenameTimelineModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            let handle = self.input.focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
        let entity = cx.entity();
        let valid = self.cleaned(cx).is_some();
        let blank = self.input.read(cx).value().is_empty();

        let input = plain_input(
            "rename-timeline-name",
            &self.input,
            ADD_PHASE_INPUT,
            !blank && !valid,
            window,
            cx,
        )
        .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
            if ev.keystroke.key == "escape" {
                cx.emit(RenameEvent::Close);
                cx.stop_propagation();
            }
        }));

        Modal::new("rename-timeline", 400.0)
            .title("Rename Timeline")
            .on_close(move |_, cx| entity.update(cx, |_, cx| cx.emit(RenameEvent::Close)))
            .child(modal_field("Name", input))
            .children(self.error.clone().map(|message| {
                div()
                    .flex_none()
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(0.0, 0.75))
                    .text_color(rgb_hex(theme::DANGER_TEXT))
                    .child(message)
            }))
            .child(form_actions([
                AppButton::new(
                    "rename-timeline-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(RenameEvent::Close)))
                .into_any_element(),
                AppButton::new(
                    "rename-timeline-confirm",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                )
                .label("Rename")
                .disabled(!valid)
                .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                .into_any_element(),
            ]))
    }
}
