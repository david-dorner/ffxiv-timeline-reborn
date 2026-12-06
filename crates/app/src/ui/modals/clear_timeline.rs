//! The Clear Timeline confirmation.
//!
//! Entry: `cx.new(|cx| ClearTimelineModal::new(window, cx))`. The modal host
//! (`app/root.rs`) creates the view when the modal opens and drops it when
//! `AppState::close_modal` runs. The counts shown are read from the live document, so
//! the view observes the shared state.

use gpui::{div, prelude::*, px, Context, IntoElement, Render, Subscription, Window};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, Modal},
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

pub struct ClearTimelineModal {
    _state: Subscription,
}

impl ClearTimelineModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (_, sub) = observe_state(cx);
        Self { _state: sub }
    }
}

fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// The `This will delete:` list: instances (with their type count in parentheses), or
/// the bare type count when there are no instances, then mitigations and phases.
fn clear_items(instances: usize, types: usize, mits: usize, phases: usize) -> Vec<String> {
    let mut items = Vec::new();
    if instances > 0 {
        let mut text = plural(instances, "boss ability instance");
        if types > 0 {
            text.push_str(&format!(" ({})", plural(types, "type")));
        }
        items.push(text);
    } else if types > 0 {
        items.push(plural(types, "boss ability type"));
    }
    if mits > 0 {
        items.push(plural(mits, "mitigation"));
    }
    if phases > 0 {
        items.push(plural(phases, "phase"));
    }
    items
}

fn close(cx: &mut gpui::App) {
    AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
}

/// One bullet-list item: the 5px bullet sits in the 1.2rem left gutter.
fn list_item(text: String) -> impl IntoElement {
    div()
        .relative()
        .text_size(theme::rem(0.85))
        .line_height(theme::line_height(0.0, 0.85))
        .text_color(rgb_hex(theme::TEXT_TOGGLE))
        .child(
            div()
                .absolute()
                .left(px(-17.2))
                .top(px(7.0))
                .size(px(5.0))
                .rounded_full()
                .bg(rgb_hex(theme::TEXT_TOGGLE)),
        )
        .child(text)
}

impl Render for ClearTimelineModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let timeline = AppState::get(cx).read(cx).timeline();
        let (instances, types, mits, phases) = timeline.as_deref().map_or((0, 0, 0, 0), |t| {
            (
                t.boss_ability_instances.len(),
                t.boss_ability_types.len(),
                t.mitigation_instances.len(),
                t.phases.len(),
            )
        });
        let text = |size: f32| {
            div()
                .flex_none()
                .text_size(theme::rem(size))
                .line_height(theme::line_height(0.0, size))
        };

        Modal::new("clear-timeline", 420.0)
            .title("Clear Timeline")
            .gap_rem(0.6)
            .on_close(|_, cx| close(cx))
            .child(
                text(0.85)
                    .text_color(rgb_hex(theme::TEXT_TOGGLE))
                    .child("This will delete:"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(theme::rem(0.15))
                    .pl(theme::rem(1.2))
                    .children(
                        clear_items(instances, types, mits, phases)
                            .into_iter()
                            .map(list_item),
                    ),
            )
            .child(
                // Same size and colour as the list text; only the italic sets the note apart.
                text(0.85)
                    .italic()
                    .text_color(rgb_hex(theme::TEXT_TOGGLE))
                    .child("Roster, boss name, and fight length are kept."),
            )
            .child(form_actions([
                AppButton::new(
                    "clear-timeline-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Cancel")
                .on_click(|_, _, cx| close(cx))
                .into_any_element(),
                AppButton::new(
                    "clear-timeline-confirm",
                    ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Regular)),
                )
                .label("Clear")
                .on_click(|_, _, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.edit(cx, |store, _| store.clear_timeline());
                        s.close_modal(cx);
                    });
                })
                .into_any_element(),
            ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_list_counts_with_plurals() {
        assert_eq!(
            clear_items(1, 1, 1, 1),
            [
                "1 boss ability instance (1 type)",
                "1 mitigation",
                "1 phase"
            ]
        );
        assert_eq!(
            clear_items(5, 3, 0, 4),
            ["5 boss ability instances (3 types)", "4 phases"]
        );
        // Types without instances list the bare type count.
        assert_eq!(clear_items(0, 2, 0, 0), ["2 boss ability types"]);
        // Instances without types carry no parenthesis.
        assert_eq!(clear_items(2, 0, 0, 0), ["2 boss ability instances"]);
        assert!(clear_items(0, 0, 0, 0).is_empty());
    }
}
