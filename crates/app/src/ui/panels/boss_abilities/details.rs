//! The editor under a placement row or a hit row: the short label and the per-placement
//! values ([`OverrideFields`]).

use gpui::{
    div, prelude::*, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, Subscription,
    Window,
};

use ffxiv_timeline_core::{
    domain::types::{BossAbilityType, BossInstanceOverrides, MAX_NAME_LEN},
    util::trim_whitespace,
};

use super::add_placement::{OverrideFields, OverridesChanged};
use crate::ui::{
    fields::{DraftEvent, FieldLook, TextField},
    theme::{self, rgb_hex},
};

/// What the owner should store.
pub(super) enum DetailsChange {
    /// The trimmed label; blank clears it.
    Label(String),
    /// The complete new set of overrides.
    Overrides(BossInstanceOverrides),
}

impl EventEmitter<DetailsChange> for DetailsEditor {}

pub(super) struct DetailsEditor {
    label: Entity<TextField>,
    fields: Entity<OverrideFields>,
    /// The heading over the values and the line under them.
    heading: &'static str,
    note: &'static str,
    _subs: Vec<Subscription>,
}

impl DetailsEditor {
    /// `ty` is the ability as the overrides are measured against: the placement's own
    /// effective ability for a hit.
    pub(super) fn new(
        ty: &BossAbilityType,
        overrides: &BossInstanceOverrides,
        label: Option<&str>,
        (heading, note): (&'static str, &'static str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let label_field = cx.new(|cx| {
            TextField::new_text(label.unwrap_or_default(), FieldLook::TypeField, window, cx)
                .max_length(MAX_NAME_LEN, cx)
        });
        let label_sub = cx.subscribe_in(
            &label_field,
            window,
            |_, _, ev: &DraftEvent<String>, _, cx| {
                if let DraftEvent::Commit(draft) = ev {
                    cx.emit(DetailsChange::Label(trim_whitespace(draft).to_string()));
                }
            },
        );
        let fields = cx.new(|cx| OverrideFields::new(ty, overrides, window, cx));
        let fields_sub = cx.subscribe(&fields, |_, _, ev: &OverridesChanged, cx| {
            cx.emit(DetailsChange::Overrides(ev.0.clone()));
        });
        Self {
            label: label_field,
            fields,
            heading,
            note,
            _subs: vec![label_sub, fields_sub],
        }
    }

    /// Follows the document.
    pub(super) fn set_context(
        &mut self,
        ty: &BossAbilityType,
        overrides: &BossInstanceOverrides,
        label: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = label.unwrap_or_default();
        if self.label.read(cx).value() != label {
            let value = label.to_string();
            self.label
                .update(cx, |f, cx| f.set_value(value, window, cx));
        }
        self.fields
            .update(cx, |f, cx| f.set_context(ty, overrides, cx));
    }
}

impl Render for DetailsEditor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.3))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(theme::rem(1.1))
                            .text_size(theme::rem(0.66))
                            .line_height(theme::line_height(0.0, 0.66))
                            .text_color(rgb_hex(theme::TEXT_SUBTLE))
                            .child("Label"),
                    )
                    .child(self.label.clone()),
            )
            .child(
                div()
                    .text_size(theme::rem(0.7))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(self.heading),
            )
            .child(self.fields.clone())
            .child(
                div()
                    .text_size(theme::rem(0.66))
                    .line_height(theme::line_height(0.0, 0.66))
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child(self.note),
            )
    }
}
