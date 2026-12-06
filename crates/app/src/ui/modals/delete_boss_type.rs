//! The confirmation shown before an ability type that has placements is deleted.
//!
//! Entry: [`request_delete`] opens it; the modal host (`app/root.rs`) builds
//! `DeleteBossTypeModal::new(window, cx)` when the modal opens. The type to delete is handed
//! over in a global, because [`crate::app::state::ModalKind`] carries no data.

use gpui::{div, prelude::*, App, Context, Global, IntoElement, Render, Subscription, Window};

use crate::{
    app::state::{AppState, ModalKind},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, Modal},
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

/// The id of the type the open confirmation is about.
struct PendingTypeDelete(String);

impl Global for PendingTypeDelete {}

/// Deletes the type at once when it has no placements; otherwise asks first.
pub fn request_delete(type_id: &str, cx: &mut App) {
    let state = AppState::get(cx);
    let placements = state.read(cx).timeline().map_or(0, |t| {
        t.boss_ability_instances
            .iter()
            .filter(|i| i.type_id == type_id)
            .count()
    });
    if placements == 0 {
        delete_type(type_id, cx);
    } else {
        cx.set_global(PendingTypeDelete(type_id.to_string()));
        state.update(cx, |s, cx| s.open_modal(ModalKind::DeleteBossType, cx));
    }
}

fn delete_type(type_id: &str, cx: &mut App) {
    AppState::get(cx).update(cx, |s, cx| {
        s.edit(cx, |store, _| store.remove_boss_ability_type(type_id));
    });
}

fn close(cx: &mut App) {
    AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
}

fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

pub struct DeleteBossTypeModal {
    type_id: String,
    _state: Subscription,
}

impl DeleteBossTypeModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (_, sub) = observe_state(cx);
        let type_id = cx
            .try_global::<PendingTypeDelete>()
            .map(|p| p.0.clone())
            .unwrap_or_default();
        Self {
            type_id,
            _state: sub,
        }
    }
}

impl Render for DeleteBossTypeModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let timeline = AppState::get(cx).read(cx).timeline();
        let name = timeline
            .as_deref()
            .and_then(|t| t.boss_ability_types.iter().find(|ty| ty.id == self.type_id))
            .map(|ty| ty.name.clone())
            .unwrap_or_default();
        let placements = timeline.as_deref().map_or(0, |t| {
            t.boss_ability_instances
                .iter()
                .filter(|i| i.type_id == self.type_id)
                .count()
        });
        let text = || {
            div()
                .flex_none()
                .text_size(theme::rem(0.85))
                .line_height(theme::line_height(0.0, 0.85))
                .text_color(rgb_hex(theme::TEXT_TOGGLE))
        };
        let type_id = self.type_id.clone();

        Modal::new("delete-boss-type", 420.0)
            .title("Delete Ability")
            .gap_rem(0.6)
            .on_close(|_, cx| close(cx))
            .child(text().child(format!(
                "\u{201c}{name}\u{201d} and its {} will be deleted.",
                plural(placements, "placement")
            )))
            .child(text().italic().child("You can undo this afterwards."))
            .child(form_actions([
                AppButton::new(
                    "delete-boss-type-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(|_, _, cx| close(cx))
                .into_any_element(),
                AppButton::new(
                    "delete-boss-type-confirm",
                    ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Regular)),
                )
                .label("Delete")
                .on_click(move |_, _, cx| {
                    delete_type(&type_id, cx);
                    close(cx);
                })
                .into_any_element(),
            ]))
    }
}

#[cfg(test)]
mod tests {
    use super::plural;

    #[test]
    fn placements_are_counted_with_a_plural() {
        assert_eq!(plural(1, "placement"), "1 placement");
        assert_eq!(plural(3, "placement"), "3 placements");
    }
}
