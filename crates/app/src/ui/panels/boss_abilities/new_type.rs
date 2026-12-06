//! The inline form that creates a boss ability type, or a tank buster (a type that lands on
//! tanks only). Either may place several hits.

use gpui::{
    div, prelude::*, px, App, Context, ElementId, Entity, FocusHandle, Focusable as _, IntoElement,
    Render, SharedString, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::types::{MultiHit, TankBuster, DEFAULT_HIT_SPACING_SEC, MAX_DESC_LEN, MAX_NAME_LEN},
    logic::boss_panel::{
        base_damage_for_form, base_damage_valid, check_new_name, new_type_description,
        tank_hits_valid, tank_spacing_valid, DAMAGE_TYPES, TANK_BUSTER_PATTERNS, TANK_BUSTER_TANKS,
        TARGET_PATTERNS,
    },
    state::timeline_store::BossTypeInput,
};

use super::{
    form_error,
    plain::{PlainEvent, PlainInput, PlainLook, PlainTextarea},
    select::{SelectChanged, SelectField, SelectLook},
    type_editor::{placement_hint, ToggleCallback},
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        checkbox::Checkbox,
        controls::{AppButton, ButtonLook},
        fields::{field_label, DraftEvent, FieldLook, NumberField},
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

pub struct NewTypeForm {
    state: Entity<AppState>,
    /// The Hits on select; a tank buster only.
    tanks: Option<Entity<SelectField>>,
    name: Entity<PlainInput>,
    alias: Entity<PlainInput>,
    hits: Entity<NumberField>,
    /// The committed hit count.
    hits_value: f64,
    spacing: Entity<NumberField>,
    /// The committed spacing.
    spacing_value: f64,
    base_damage: Entity<NumberField>,
    /// The committed base damage.
    base_value: f64,
    damage_type: Entity<SelectField>,
    pattern: Entity<SelectField>,
    targetable: bool,
    description: Entity<PlainTextarea>,
    error: Option<String>,
    on_close: ToggleCallback,
    focused_name: bool,
    _subs: Vec<Subscription>,
}

impl NewTypeForm {
    pub fn new(
        tank_buster: bool,
        on_close: ToggleCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (state, state_sub) = observe_state(cx);
        let mut subs = vec![state_sub];

        let name = cx
            .new(|cx| PlainInput::new(PlainLook::FormInput, "", window, cx).max_len(MAX_NAME_LEN));
        subs.push(cx.subscribe_in(
            &name,
            window,
            |this, _, ev: &PlainEvent, window, cx| match ev {
                // Typing clears the error.
                PlainEvent::Changed => {
                    if this.error.take().is_some() {
                        cx.notify();
                    }
                }
                // Implicit form submission.
                PlainEvent::Enter => this.submit(window, cx),
                PlainEvent::Escape => {}
            },
        ));

        let alias = cx
            .new(|cx| PlainInput::new(PlainLook::FormInput, "", window, cx).max_len(MAX_NAME_LEN));
        subs.push(
            cx.subscribe_in(&alias, window, |this, _, ev: &PlainEvent, window, cx| {
                if *ev == PlainEvent::Enter {
                    this.submit(window, cx);
                }
            }),
        );

        let base_damage = cx.new(|cx| {
            NumberField::new_number(0.0, None, FieldLook::Compact, window, cx)
                .validate(|n| base_damage_valid(*n))
        });
        subs.push(cx.subscribe_in(
            &base_damage,
            window,
            |this, field, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    let value = base_damage_for_form(*n);
                    this.base_value = value;
                    field.update(cx, |f, cx| f.set_value(value, window, cx));
                }
            },
        ));

        let damage_labels: Vec<&str> = DAMAGE_TYPES.iter().map(|d| d.as_str()).collect();
        let damage_type = cx.new(|cx| SelectField::new(&damage_labels, 0, SelectLook::Compact, cx));
        subs.push(cx.subscribe(&damage_type, Self::on_select));
        let patterns: &[_] = if tank_buster {
            &TANK_BUSTER_PATTERNS
        } else {
            &TARGET_PATTERNS
        };
        let pattern_labels: Vec<&str> = patterns.iter().map(|p| p.as_str()).collect();
        let pattern = cx.new(|cx| SelectField::new(&pattern_labels, 0, SelectLook::Compact, cx));
        subs.push(cx.subscribe(&pattern, Self::on_select));
        // A new tank buster picks its tanks per placement unless told otherwise.
        let tanks = tank_buster.then(|| {
            let tanks =
                cx.new(|cx| SelectField::new(&TANK_BUSTER_TANKS, 1, SelectLook::Compact, cx));
            subs.push(cx.subscribe(&tanks, Self::on_select));
            tanks
        });
        let hits = cx.new(|cx| {
            NumberField::new_number(1.0, None, FieldLook::Compact, window, cx)
                .validate(|n| tank_hits_valid(*n))
        });
        subs.push(cx.subscribe_in(
            &hits,
            window,
            |this, field, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    this.hits_value = *n;
                    field.update(cx, |f, cx| f.set_value(*n, window, cx));
                }
            },
        ));
        let spacing = cx.new(|cx| {
            NumberField::new_number(
                DEFAULT_HIT_SPACING_SEC,
                None,
                FieldLook::Compact,
                window,
                cx,
            )
            .validate(|n| tank_spacing_valid(*n))
        });
        subs.push(cx.subscribe_in(
            &spacing,
            window,
            |this, field, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    this.spacing_value = *n;
                    field.update(cx, |f, cx| f.set_value(*n, window, cx));
                }
            },
        ));

        let description = cx.new(|cx| {
            PlainTextarea::new(PlainLook::FormTextarea, "", window, cx).max_len(MAX_DESC_LEN)
        });

        Self {
            state,
            tanks,
            name,
            alias,
            hits,
            hits_value: 1.0,
            spacing,
            spacing_value: DEFAULT_HIT_SPACING_SEC,
            base_damage,
            base_value: 0.0,
            damage_type,
            pattern,
            targetable: true,
            description,
            error: None,
            on_close,
            focused_name: false,
            _subs: subs,
        }
    }

    /// The form owns the choice: apply the picked option to the select.
    fn on_select(
        &mut self,
        select: Entity<SelectField>,
        ev: &SelectChanged,
        cx: &mut Context<Self>,
    ) {
        select.update(cx, |s, cx| s.set_selected(ev.0, cx));
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.name.read(cx).text(cx);
        // The name is required: an empty one only moves the focus there.
        if raw.is_empty() {
            let handle = self.name.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        let name = match check_new_name(&raw) {
            Ok(name) => name,
            Err(message) => {
                self.error = Some(message.to_string());
                cx.notify();
                return;
            }
        };
        let index = |select: &Entity<SelectField>, cx: &App| select.read(cx).selected();
        let patterns: &[_] = if self.tanks.is_some() {
            &TANK_BUSTER_PATTERNS
        } else {
            &TARGET_PATTERNS
        };
        let (Some(damage_type), Some(target_pattern)) = (
            DAMAGE_TYPES.get(index(&self.damage_type, cx)).copied(),
            patterns.get(index(&self.pattern, cx)).copied(),
        ) else {
            return;
        };
        // Out-of-range hits or spacing keep the form open; the field already shows the error.
        if !tank_hits_valid(self.hits_value) || !tank_spacing_valid(self.spacing_value) {
            return;
        }
        let (hits, hit_spacing_sec) = (self.hits_value as u8, self.spacing_value);
        let tank_buster = self.tanks.as_ref().map(|tanks| TankBuster {
            all_tanks: index(tanks, cx) == 0,
            hits,
            hit_spacing_sec,
        });
        let multi_hit = (self.tanks.is_none() && hits > 1).then_some(MultiHit {
            hits,
            hit_spacing_sec,
        });
        let input = BossTypeInput {
            name,
            base_damage: self.base_value,
            damage_type,
            target_pattern,
            boss_targetable: self.targetable,
            description: new_type_description(&self.description.read(cx).text(cx)),
            tank_buster,
            alias: Some(self.alias.read(cx).text(cx)),
            multi_hit,
        };
        let result = self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.add_boss_ability_type(input))
        });
        match result {
            Ok(_) => (self.on_close)(window, cx),
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }
}

/// A form field: the caption over the control; a click on the caption focuses the control.
fn field(
    id: impl Into<ElementId>,
    caption: &'static str,
    focus: FocusHandle,
    control: impl IntoElement,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(theme::rem(0.2))
        .child(
            field_label(SharedString::from(caption))
                .id(id)
                .on_click(move |_, window, cx| window.focus(&focus, cx)),
        )
        .child(control)
}

impl Render for NewTypeForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_name {
            self.focused_name = true;
            let handle = self.name.read(cx).focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
        let name_focus = self.name.read(cx).focus_handle(cx);
        let damage_focus = self.base_damage.read(cx).input().focus_handle(cx);
        let damage_type_focus = self.damage_type.read(cx).focus_handle().clone();
        let pattern_focus = self.pattern.read(cx).focus_handle().clone();
        let description_focus = self.description.read(cx).focus_handle(cx);

        let alias_focus = self.alias.read(cx).focus_handle(cx);
        let hits_focus = self.hits.read(cx).input().focus_handle(cx);
        let spacing_focus = self.spacing.read(cx).input().focus_handle(cx);
        let tanks_field = self.tanks.as_ref().map(|tanks| {
            field(
                "new-type-tanks-label",
                "Hits on",
                tanks.read(cx).focus_handle().clone(),
                tanks.clone(),
            )
        });
        let heading = self.tanks.is_some().then(|| {
            div()
                .text_size(theme::rem(0.8))
                .line_height(theme::line_height(0.0, 0.8))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb_hex(theme::TEXT_TOGGLE))
                .child("New tank buster")
        });

        let close = self.on_close.clone();
        let actions = div()
            .flex()
            .justify_end()
            .items_center()
            .gap(theme::rem(0.5))
            .child(
                AppButton::new(
                    "new-type-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                )
                .label("Cancel")
                .on_click(move |_, window, cx| close(window, cx)),
            )
            .child(
                AppButton::new(
                    "new-type-add",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Compact)),
                )
                .label("Add")
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );

        div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.5))
            .p(theme::rem(0.6))
            .mb(theme::rem(0.75))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_PANEL))
            .children(heading)
            .child(field(
                "new-type-name-label",
                "Name *",
                name_focus,
                self.name.clone(),
            ))
            .child(field(
                "new-type-alias-label",
                "Alias",
                alias_focus,
                self.alias.clone(),
            ))
            .child(field(
                "new-type-damage-label",
                "Base damage",
                damage_focus,
                self.base_damage.clone(),
            ))
            .child(field(
                "new-type-damage-type-label",
                "Damage type",
                damage_type_focus,
                self.damage_type.clone(),
            ))
            .child(field(
                "new-type-pattern-label",
                "Target pattern",
                pattern_focus,
                self.pattern.clone(),
            ))
            .children(tanks_field)
            .child(field(
                "new-type-hits-label",
                "Hits per placement",
                hits_focus,
                self.hits.clone(),
            ))
            .child(field(
                "new-type-spacing-label",
                "Seconds between hits",
                spacing_focus,
                self.spacing.clone(),
            ))
            .child(placement_hint())
            .child(
                Checkbox::new("new-type-targetable")
                    .checked(self.targetable)
                    .label("Boss targetable", rgb_hex(theme::TEXT_LABEL), 0.78, 0.35)
                    .on_change({
                        let this = cx.weak_entity();
                        move |v, _, cx| {
                            this.update(cx, |f, cx| {
                                f.targetable = v;
                                cx.notify();
                            })
                            .ok();
                        }
                    }),
            )
            .child(field(
                "new-type-description-label",
                "Description",
                description_focus,
                self.description.clone(),
            ))
            .children(self.error.clone().map(form_error))
            .child(actions)
    }
}
