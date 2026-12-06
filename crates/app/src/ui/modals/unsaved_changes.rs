//! The question shown before an external file with unsaved changes is left.
//!
//! Entry: `cx.new(|cx| UnsavedChangesModal::new(window, cx))`. The modal host
//! (`app/root.rs`) creates the view when the modal opens and drops it when
//! `AppState::close_modal` runs. What happens next is in `app/file_ops.rs`
//! (`save_and_leave`, `discard_and_leave`, `cancel_leave`).

use gpui::{div, prelude::*, Context, IntoElement, Render, SharedString, Subscription, Window};

use crate::{
    app::file_ops,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, Modal},
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

pub struct UnsavedChangesModal {
    _state: Subscription,
}

impl UnsavedChangesModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (_, sub) = observe_state(cx);
        Self { _state: sub }
    }
}

impl Render for UnsavedChangesModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let file = crate::app::state::AppState::get(cx)
            .read(cx)
            .external_file_name()
            .unwrap_or_else(|| "This timeline".to_string());
        let text = || {
            div()
                .flex_none()
                .text_size(theme::rem(0.85))
                .line_height(theme::line_height(0.0, 0.85))
                .text_color(rgb_hex(theme::TEXT_TOGGLE))
        };

        Modal::new("unsaved-changes", 440.0)
            .title("Unsaved Changes")
            .gap_rem(0.6)
            .on_close(|_, cx| file_ops::cancel_leave(cx))
            .child(text().child(SharedString::from(format!(
                "\"{file}\" has changes that are not saved to the file."
            ))))
            .child(
                text()
                    .italic()
                    .child("Save them to the file, or discard them."),
            )
            .child(form_actions([
                AppButton::new(
                    "unsaved-changes-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(|_, _, cx| file_ops::cancel_leave(cx))
                .into_any_element(),
                AppButton::new(
                    "unsaved-changes-discard",
                    ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Regular)),
                )
                .label("Discard changes")
                .on_click(|_, window, cx| file_ops::discard_and_leave(window, cx))
                .into_any_element(),
                AppButton::new(
                    "unsaved-changes-save",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                )
                .label("Save")
                .on_click(|_, window, cx| file_ops::save_and_leave(window, cx))
                .into_any_element(),
            ]))
    }
}
