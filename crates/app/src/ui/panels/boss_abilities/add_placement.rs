//! The "+ Add placement" toggle and its inline mini-form, and the per-placement override
//! fields that the placement rows share. The form is laid out like a placement row: timecode,
//! the target chips and the gear share a line while they fit and wrap otherwise; Save /
//! cancel sit below.

use std::{borrow::Cow, cell::Cell, rc::Rc};

use gpui::{
    div, prelude::*, px, Context, Entity, EventEmitter, FontWeight, IntoElement, Render,
    SharedString, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::{
        tank_buster::{hit_series, picker_excluded_slot_ids, targeting_counts_for_type},
        types::{
            effective_type, BossAbilityInstance, BossAbilityType, BossInstanceOverrides,
            DamageType, MultiHit, PlayerSlot, TargetPattern, DEFAULT_HIT_SPACING_SEC,
            MAX_TANK_BUSTER_HITS,
        },
    },
    logic::boss_panel::{
        base_damage_for_update, base_damage_valid, check_placement_time, tank_hits_valid,
        tank_spacing_valid, DAMAGE_TYPES, TANK_BUSTER_PATTERNS, TANK_BUSTER_TANKS, TARGET_PATTERNS,
    },
    state::timeline_store::BossInstanceInput,
};

use super::{
    form_error,
    instance_row::target_chips,
    plain::{PlainEvent, PlainInput, PlainLook},
    select::{SelectChanged, SelectField, SelectLook},
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        checkbox::Checkbox,
        controls::{delete_glyph, AppButton, ButtonLook},
        fields::{field_label, DraftEvent, FieldLook, NumberField},
        icons::IconName,
        panels::target_picker::{
            track_bounds, PressBounds, TargetPicker, TargetPickerProps, POPOVER_PRIORITY,
        },
        popover_fit::fit_popover,
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

/// A value one placement can take instead of its ability's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverrideField {
    Damage,
    DamageType,
    Pattern,
    Targetable,
    AllTanks,
}

/// A new value for one of those fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OverrideChange {
    Damage(f64),
    DamageType(DamageType),
    Pattern(TargetPattern),
    Targetable(bool),
    AllTanks(bool),
}

/// The overrides after `change`: a value equal to the ability's own stops being an
/// override, a raidwide pattern is refused on a tank buster, and the hits-on choice only
/// exists on a tank buster.
pub(super) fn apply_override(
    ty: &BossAbilityType,
    current: &BossInstanceOverrides,
    change: OverrideChange,
) -> BossInstanceOverrides {
    let mut o = current.clone();
    match change {
        OverrideChange::Damage(v) => o.base_damage = (v != ty.base_damage).then_some(v),
        OverrideChange::DamageType(v) => o.damage_type = (v != ty.damage_type).then_some(v),
        OverrideChange::Pattern(v) => {
            if !(ty.tank_buster.is_some() && v == TargetPattern::Raidwide) {
                o.target_pattern = (v != ty.target_pattern).then_some(v);
            }
        }
        OverrideChange::Targetable(v) => {
            o.boss_targetable = (v != ty.boss_targetable).then_some(v);
        }
        OverrideChange::AllTanks(v) => {
            o.all_tanks = ty
                .tank_buster
                .and_then(|tb| (v != tb.all_tanks).then_some(v));
        }
    }
    o
}

/// The overrides with `field` following its ability again.
pub(super) fn clear_override(
    current: &BossInstanceOverrides,
    field: OverrideField,
) -> BossInstanceOverrides {
    let mut o = current.clone();
    match field {
        OverrideField::Damage => o.base_damage = None,
        OverrideField::DamageType => o.damage_type = None,
        OverrideField::Pattern => o.target_pattern = None,
        OverrideField::Targetable => o.boss_targetable = None,
        OverrideField::AllTanks => o.all_tanks = None,
    }
    o
}

/// Whether `field` is overridden.
pub(super) fn is_overridden(o: &BossInstanceOverrides, field: OverrideField) -> bool {
    match field {
        OverrideField::Damage => o.base_damage.is_some(),
        OverrideField::DamageType => o.damage_type.is_some(),
        OverrideField::Pattern => o.target_pattern.is_some(),
        OverrideField::Targetable => o.boss_targetable.is_some(),
        OverrideField::AllTanks => o.all_tanks.is_some(),
    }
}

/// The ability with `overrides` applied, as a placement carrying them would see it.
pub(super) fn effective_with<'a>(
    ty: &'a BossAbilityType,
    overrides: &BossInstanceOverrides,
) -> Cow<'a, BossAbilityType> {
    let placement = BossAbilityInstance {
        overrides: overrides.clone(),
        ..Default::default()
    };
    effective_type(&placement, ty)
}

/// The Pattern select's options: a tank buster is never raidwide.
fn patterns(tank_buster: bool) -> &'static [TargetPattern] {
    if tank_buster {
        &TANK_BUSTER_PATTERNS
    } else {
        &TARGET_PATTERNS
    }
}

fn position<T: PartialEq>(options: &[T], value: T) -> usize {
    options.iter().position(|x| *x == value).unwrap_or(0)
}

/// The hits and spacing to send with a new placement: only what differs from the
/// ability's own series (`base`), so an untouched form keeps the type's behaviour.
fn series_input(base: (u8, f64), hits: f64, spacing: f64) -> (Option<u8>, Option<f64>) {
    let hits = hits as u8;
    (
        (hits != base.0).then_some(hits),
        (spacing != base.1).then_some(spacing),
    )
}

/// The ability's own hit count and spacing, as the Hits fields start out.
fn base_series(ty: &BossAbilityType) -> (u8, f64) {
    hit_series(ty).unwrap_or((1, DEFAULT_HIT_SPACING_SEC))
}

/// Emitted by [`OverrideFields`] with the complete new set of overrides.
pub(super) struct OverridesChanged(pub BossInstanceOverrides);

/// The editable per-placement values. The owner pushes the ability and the current
/// overrides in with [`OverrideFields::set_context`] and applies each
/// [`OverridesChanged`] it receives.
pub(super) struct OverrideFields {
    ty: BossAbilityType,
    overrides: BossInstanceOverrides,
    damage: Entity<NumberField>,
    damage_type: Entity<SelectField>,
    pattern: Entity<SelectField>,
    /// Only a tank buster has a Hits on choice.
    all_tanks: Option<Entity<SelectField>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<OverridesChanged> for OverrideFields {}

impl OverrideFields {
    pub(super) fn new(
        ty: &BossAbilityType,
        overrides: &BossInstanceOverrides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let eff = effective_with(ty, overrides).into_owned();
        let is_buster = ty.tank_buster.is_some();
        let mut subs = Vec::new();

        let damage = cx.new(|cx| {
            NumberField::new_number(eff.base_damage, None, FieldLook::TypeField, window, cx)
                .validate(|n| base_damage_valid(*n))
        });
        subs.push(
            cx.subscribe_in(&damage, window, |this, _, ev: &DraftEvent<f64>, _, cx| {
                if let DraftEvent::Commit(n) = ev {
                    this.change(OverrideChange::Damage(base_damage_for_update(*n)), cx);
                }
            }),
        );

        let damage_labels: Vec<&str> = DAMAGE_TYPES.iter().map(|d| d.as_str()).collect();
        let damage_type = cx.new(|cx| {
            SelectField::new(
                &damage_labels,
                position(&DAMAGE_TYPES, eff.damage_type),
                SelectLook::Compact,
                cx,
            )
        });
        subs.push(
            cx.subscribe(&damage_type, |this, _, ev: &SelectChanged, cx| {
                if let Some(d) = DAMAGE_TYPES.get(ev.0) {
                    this.change(OverrideChange::DamageType(*d), cx);
                }
            }),
        );

        let pattern_labels: Vec<&str> = patterns(is_buster).iter().map(|p| p.as_str()).collect();
        let pattern = cx.new(|cx| {
            SelectField::new(
                &pattern_labels,
                position(patterns(is_buster), eff.target_pattern),
                SelectLook::Compact,
                cx,
            )
        });
        subs.push(
            cx.subscribe(&pattern, move |this, _, ev: &SelectChanged, cx| {
                if let Some(p) = patterns(is_buster).get(ev.0) {
                    this.change(OverrideChange::Pattern(*p), cx);
                }
            }),
        );

        let all_tanks = eff.tank_buster.map(|tb| {
            let select = cx.new(|cx| {
                SelectField::new(
                    &TANK_BUSTER_TANKS,
                    usize::from(!tb.all_tanks),
                    SelectLook::Compact,
                    cx,
                )
            });
            subs.push(cx.subscribe(&select, |this, _, ev: &SelectChanged, cx| {
                this.change(OverrideChange::AllTanks(ev.0 == 0), cx);
            }));
            select
        });

        Self {
            ty: ty.clone(),
            overrides: overrides.clone(),
            damage,
            damage_type,
            pattern,
            all_tanks,
            _subs: subs,
        }
    }

    /// Follows the document: the ability and the overrides the fields show.
    pub(super) fn set_context(
        &mut self,
        ty: &BossAbilityType,
        overrides: &BossInstanceOverrides,
        cx: &mut Context<Self>,
    ) {
        if self.ty != *ty || self.overrides != *overrides {
            self.ty = ty.clone();
            self.overrides = overrides.clone();
            cx.notify();
        }
    }

    fn change(&mut self, change: OverrideChange, cx: &mut Context<Self>) {
        let next = apply_override(&self.ty, &self.overrides, change);
        self.emit_overrides(next, cx);
    }

    fn reset(&mut self, field: OverrideField, cx: &mut Context<Self>) {
        let next = clear_override(&self.overrides, field);
        self.emit_overrides(next, cx);
    }

    fn emit_overrides(&mut self, next: BossInstanceOverrides, cx: &mut Context<Self>) {
        if next != self.overrides {
            self.overrides = next.clone();
            cx.emit(OverridesChanged(next));
            cx.notify();
        }
    }

    /// A field's caption; an overridden one is tinted and carries the reset button.
    fn caption(
        &self,
        text: &'static str,
        field: OverrideField,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let overridden = is_overridden(&self.overrides, field);
        let this = cx.weak_entity();
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(theme::rem(1.2))
            .child(field_label(text).when(overridden, |d| {
                d.text_color(rgb_hex(theme::SELECTION))
                    .font_weight(FontWeight::SEMIBOLD)
            }))
            .when(overridden, |d| {
                d.child(
                    delete_glyph(SharedString::from(format!("override-reset-{text}")))
                        .tooltip("Back to the ability's value")
                        .on_click(move |_, _, cx| {
                            this.update(cx, |f, cx| f.reset(field, cx)).ok();
                        }),
                )
            })
    }

    fn column(
        &self,
        text: &'static str,
        field: OverrideField,
        control: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(self.caption(text, field, cx))
            .child(control)
    }
}

impl Render for OverrideFields {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let eff = effective_with(&self.ty, &self.overrides).into_owned();
        let is_buster = eff.tank_buster.is_some();
        if *self.damage.read(cx).value() != eff.base_damage {
            self.damage
                .update(cx, |f, cx| f.set_value(eff.base_damage, window, cx));
        }
        self.damage_type.update(cx, |s, cx| {
            s.set_selected(position(&DAMAGE_TYPES, eff.damage_type), cx)
        });
        self.pattern.update(cx, |s, cx| {
            s.set_selected(position(patterns(is_buster), eff.target_pattern), cx)
        });
        if let (Some(select), Some(tb)) = (&self.all_tanks, eff.tank_buster) {
            select.update(cx, |s, cx| s.set_selected(usize::from(!tb.all_tanks), cx));
        }

        let damage = self.column("Damage", OverrideField::Damage, self.damage.clone(), cx);
        let damage_type = self.column(
            "Damage type",
            OverrideField::DamageType,
            self.damage_type.clone(),
            cx,
        );
        let pattern = self.column(
            "Target pattern",
            OverrideField::Pattern,
            self.pattern.clone(),
            cx,
        );
        let hits_on = self
            .all_tanks
            .clone()
            .map(|select| self.column("Hits on", OverrideField::AllTanks, select, cx));

        let this = cx.weak_entity();
        let targetable_overridden = is_overridden(&self.overrides, OverrideField::Targetable);
        let targetable = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                Checkbox::new("override-targetable")
                    .checked(eff.boss_targetable)
                    .label(
                        "Boss targetable",
                        rgb_hex(if targetable_overridden {
                            theme::SELECTION
                        } else {
                            theme::TEXT_LABEL
                        }),
                        0.78,
                        0.35,
                    )
                    .on_change({
                        let this = this.clone();
                        move |v, _, cx| {
                            this.update(cx, |f, cx| f.change(OverrideChange::Targetable(v), cx))
                                .ok();
                        }
                    }),
            )
            .when(targetable_overridden, |d| {
                d.child(
                    delete_glyph("override-reset-targetable")
                        .tooltip("Back to the ability's value")
                        .on_click(move |_, _, cx| {
                            this.update(cx, |f, cx| f.reset(OverrideField::Targetable, cx))
                                .ok();
                        }),
                )
            });

        div()
            .flex()
            .flex_col()
            .gap(theme::rem(0.25))
            .child(
                div()
                    .flex()
                    .gap(theme::rem(0.4))
                    .child(damage)
                    .child(damage_type),
            )
            .child(
                div()
                    .flex()
                    .gap(theme::rem(0.4))
                    .child(pattern)
                    .children(hits_on),
            )
            .child(targetable)
    }
}

pub struct AddPlacementForm {
    state: Entity<AppState>,
    type_id: String,
    /// The form fields exist only while it is open, so closing resets them.
    form: Option<Form>,
    _state_sub: Subscription,
}

struct Form {
    timecode: Entity<PlainInput>,
    target_ids: Vec<String>,
    picker: Option<Entity<TargetPicker>>,
    /// The target chips, which the open popover treats as inside.
    retarget_bounds: PressBounds,
    error: Option<String>,
    /// Whether the optional Overrides section is showing.
    overrides_open: bool,
    overrides: BossInstanceOverrides,
    fields: Entity<OverrideFields>,
    hits: Entity<NumberField>,
    spacing: Entity<NumberField>,
    /// Whether the user typed into the form's own Hits / Spacing field. Until then the
    /// field follows the ability's current series, so Save uses the ability's state at
    /// that moment.
    hits_touched: bool,
    spacing_touched: bool,
    _subs: Vec<Subscription>,
}

impl AddPlacementForm {
    pub fn new(type_id: String, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            type_id,
            form: None,
            _state_sub: sub,
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ty) = self.state.read(cx).timeline().and_then(|t| {
            t.boss_ability_types
                .iter()
                .find(|t| t.id == self.type_id)
                .cloned()
        }) else {
            return;
        };
        let timecode =
            cx.new(|cx| PlainInput::new(PlainLook::PlacementTimecode, "0:00", window, cx));
        let sub = cx.subscribe(&timecode, |this, _, ev: &PlainEvent, cx| {
            match ev {
                // Typing clears the error.
                PlainEvent::Changed => {
                    if let Some(form) = this.form.as_mut() {
                        if form.error.take().is_some() {
                            cx.notify();
                        }
                    }
                }
                PlainEvent::Enter => this.save(cx),
                PlainEvent::Escape => this.close(cx),
            }
        });
        let overrides = BossInstanceOverrides::default();
        let fields = cx.new(|cx| OverrideFields::new(&ty, &overrides, window, cx));
        let fields_sub = cx.subscribe(&fields, |this, _, ev: &OverridesChanged, cx| {
            if let Some(form) = this.form.as_mut() {
                form.overrides = ev.0.clone();
                form.error = None;
                cx.notify();
            }
        });
        let (base_hits, base_spacing) = base_series(&ty);
        let hits = cx.new(|cx| {
            NumberField::new_number(f64::from(base_hits), None, FieldLook::TypeField, window, cx)
                .validate(|n| tank_hits_valid(*n))
        });
        let spacing = cx.new(|cx| {
            NumberField::new_number(base_spacing, None, FieldLook::TypeField, window, cx)
                .validate(|n| tank_spacing_valid(*n))
        });
        // The fields hold a typed value only when the form accepts the commit.
        let hits_sub = cx.subscribe_in(
            &hits,
            window,
            |this, field, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    if let Some(form) = this.form.as_mut() {
                        form.hits_touched = true;
                    }
                    let n = f64::from((*n as u8).clamp(1, MAX_TANK_BUSTER_HITS));
                    field.update(cx, |f, cx| f.set_value(n, window, cx));
                }
            },
        );
        let spacing_sub = cx.subscribe_in(
            &spacing,
            window,
            |this, field, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    if let Some(form) = this.form.as_mut() {
                        form.spacing_touched = true;
                    }
                    let n = MultiHit {
                        hits: 1,
                        hit_spacing_sec: *n,
                    }
                    .clamped()
                    .hit_spacing_sec;
                    field.update(cx, |f, cx| f.set_value(n, window, cx));
                }
            },
        );
        // Focus the timecode field once the form is on screen.
        let handle = timecode.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&handle, cx));
        self.form = Some(Form {
            timecode,
            target_ids: Vec::new(),
            picker: None,
            retarget_bounds: Rc::new(Cell::new(Default::default())),
            error: None,
            overrides_open: false,
            overrides,
            fields,
            hits,
            spacing,
            hits_touched: false,
            spacing_touched: false,
            _subs: vec![sub, fields_sub, hits_sub, spacing_sub],
        });
        cx.notify();
    }

    /// Discards the form fields and closes the form.
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.form.take().is_some() {
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let text = form.timecode.read(cx).text(cx);
        let fight = timeline.metadata.fight_duration_sec;
        let time = match check_placement_time(&text, fight) {
            Ok(time) => time,
            Err(message) => {
                form.error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == self.type_id)
        else {
            return;
        };
        let base = base_series(ty);
        let (hits, hit_spacing_sec) = series_input(
            base,
            if form.hits_touched {
                *form.hits.read(cx).value()
            } else {
                f64::from(base.0)
            },
            if form.spacing_touched {
                *form.spacing.read(cx).value()
            } else {
                base.1
            },
        );
        let input = BossInstanceInput {
            type_id: self.type_id.clone(),
            effect_time: time,
            target_slot_ids: form.target_ids.clone(),
            overrides: form.overrides.clone(),
            hits,
            hit_spacing_sec,
        };
        let result = self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.add_boss_ability_instance(input))
        });
        match result {
            Ok(_) => self.close(cx),
            Err(err) => {
                if let Some(form) = self.form.as_mut() {
                    form.error = Some(err.to_string());
                }
                cx.notify();
            }
        }
    }

    fn picker_props(
        &self,
        roster: Vec<PlayerSlot>,
        cx: &mut Context<Self>,
    ) -> Option<TargetPickerProps> {
        let form = self.form.as_ref()?;
        let timeline = self.state.read(cx).timeline()?;
        let ty = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == self.type_id)?;
        let effective = effective_with(ty, &form.overrides);
        let counts = targeting_counts_for_type(&effective);
        let excluded = picker_excluded_slot_ids(&effective, &roster);
        let this = cx.weak_entity();
        Some(TargetPickerProps {
            roster,
            selected_ids: form.target_ids.clone(),
            max_selections: counts.max_count,
            min_selections: Some(counts.min_count),
            excluded_slot_ids: excluded,
            on_change: {
                let this = this.clone();
                Rc::new(move |ids, _, cx| {
                    this.update(cx, |f, cx| {
                        if let Some(form) = f.form.as_mut() {
                            form.target_ids = ids;
                            cx.notify();
                        }
                    })
                    .ok();
                })
            },
            on_close: Rc::new(move |_, cx| {
                this.update(cx, |f, cx| {
                    if let Some(form) = f.form.as_mut() {
                        if form.picker.take().is_some() {
                            cx.notify();
                        }
                    }
                })
                .ok();
            }),
            dismiss_on_outside_click: true,
        })
    }

    /// Opens the target picker, or closes it when already open.
    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let already_open = self.form.as_ref().is_some_and(|f| f.picker.is_some());
        if already_open {
            if let Some(form) = self.form.as_mut() {
                form.picker = None;
            }
            cx.notify();
            return;
        }
        let Some(props) = self.picker_props(timeline.roster.to_vec(), cx) else {
            return;
        };
        let exclude = self
            .form
            .as_ref()
            .map(|f| f.retarget_bounds.clone())
            .unwrap_or_default();
        let picker = cx.new(|cx| TargetPicker::new(props, window, cx).exclude_press(exclude));
        if let Some(form) = self.form.as_mut() {
            form.picker = Some(picker);
        }
        cx.notify();
    }
}

/// A caption over a field of the Overrides section.
pub(super) fn series_column(caption: &'static str, field: Entity<NumberField>) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(field_label(caption).h(theme::rem(1.2)))
        .child(field)
}

impl Render for AddPlacementForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        let Some(ty) = timeline
            .boss_ability_types
            .iter()
            .find(|t| t.id == self.type_id)
        else {
            return div().into_any_element();
        };
        let base = base_series(ty);
        let counts = targeting_counts_for_type(&effective_with(
            ty,
            self.form
                .as_ref()
                .map_or(&BossInstanceOverrides::default(), |f| &f.overrides),
        ));
        let roster = timeline.roster.to_vec();

        if self.form.is_none() {
            return AppButton::new(
                "add-placement-toggle",
                ButtonLook::Kind(ButtonKind::DashedAdd),
            )
            .label("+ Add placement")
            .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
            .into_any_element();
        }

        // Fields the user has not edited follow the ability's current hits and spacing.
        if let Some(form) = self.form.as_ref() {
            if !form.hits_touched && *form.hits.read(cx).value() != f64::from(base.0) {
                form.hits
                    .update(cx, |f, cx| f.set_value(f64::from(base.0), window, cx));
            }
            if !form.spacing_touched && *form.spacing.read(cx).value() != base.1 {
                form.spacing
                    .update(cx, |f, cx| f.set_value(base.1, window, cx));
            }
        }
        // The open picker follows the selection and the pattern's counts.
        let picker_open = self.form.as_ref().is_some_and(|f| f.picker.is_some());
        if picker_open && counts.max_count > 0 {
            if let Some(props) = self.picker_props(roster.clone(), cx) {
                if let Some(picker) = self.form.as_ref().and_then(|f| f.picker.clone()) {
                    picker.update(cx, |p, cx| p.set_props(props, cx));
                }
            }
        }
        let Some(form) = self.form.as_ref() else {
            return div().into_any_element();
        };

        let complete = form.target_ids.is_empty() || form.target_ids.len() >= counts.min_count;
        let targets = (counts.max_count > 0).then(|| {
            let this = cx.weak_entity();
            div()
                .relative()
                .flex_none()
                .self_start()
                .child(track_bounds(form.retarget_bounds.clone()))
                .child(target_chips(&roster, &form.target_ids, complete).on_click(
                    move |_, window, cx| {
                        this.update(cx, |f, cx| f.toggle_picker(window, cx)).ok();
                    },
                ))
        });
        let overrides_open = form.overrides_open;
        let overrides_set = !form.overrides.is_empty();
        let overrides_toggle = div()
            .relative()
            .flex_none()
            .child(
                AppButton::new(
                    "add-placement-overrides",
                    ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
                )
                .icon(IconName::Gear)
                .tooltip("Hits and values for this placement")
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(form) = this.form.as_mut() {
                        form.overrides_open = !form.overrides_open;
                        cx.notify();
                    }
                })),
            )
            .when(overrides_set, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-2.))
                        .right(px(-2.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(rgb_hex(theme::SELECTION)),
                )
            });
        // Time and the gear stay on the first line; the target chips wrap below the time.
        let row = div()
            .flex()
            .items_start()
            .gap(theme::rem(0.4))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_x(theme::rem(0.4))
                    .gap_y(theme::rem(0.3))
                    .child(div().flex_none().w(px(64.)).child(form.timecode.clone()))
                    .children(targets),
            )
            .child(div().flex_none().child(overrides_toggle));
        let overrides_section = overrides_open.then(|| {
            form.fields
                .update(cx, |f, cx| f.set_context(ty, &form.overrides, cx));
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .pt(theme::rem(0.3))
                .border_t_1()
                .border_color(rgb_hex(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .gap(theme::rem(0.4))
                        .child(series_column("Hits", form.hits.clone()))
                        .child(series_column("Spacing (s)", form.spacing.clone())),
                )
                .child(form.fields.clone())
        });
        let error = form.error.clone().map(form_error);
        let actions = div()
            .flex()
            .justify_end()
            .items_center()
            .gap(theme::rem(0.75))
            .child(
                AppButton::new(
                    "add-placement-cancel",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                )
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(
                AppButton::new(
                    "add-placement-save",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Compact)),
                )
                .label("Save")
                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            );
        let popover = (counts.max_count > 0)
            .then(|| form.picker.clone())
            .flatten()
            .map(|picker| {
                fit_popover(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top_full()
                        .mt(px(4.))
                        .flex()
                        .justify_end()
                        .child(picker),
                    POPOVER_PRIORITY,
                )
            });
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(theme::rem(0.3))
            .px(theme::rem(0.4))
            .py(theme::rem(0.3))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_FIELD))
            .bg(rgb_hex(theme::BG_POPOVER))
            .child(row)
            .children(overrides_section)
            .children(error)
            .child(actions)
            .children(popover)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffxiv_timeline_core::domain::types::{MultiHit, TankBuster};

    fn ability(tank_buster: Option<TankBuster>) -> BossAbilityType {
        BossAbilityType {
            id: "t".into(),
            name: "Hit".into(),
            base_damage: 100_000.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Targeted,
            boss_targetable: true,
            description: None,
            tank_buster,
            alias: None,
            multi_hit: None,
        }
    }

    #[test]
    fn a_value_other_than_the_abilitys_becomes_an_override() {
        let ty = ability(None);
        let o = apply_override(
            &ty,
            &BossInstanceOverrides::default(),
            OverrideChange::Damage(5.0),
        );
        assert_eq!(o.base_damage, Some(5.0));
        let o = apply_override(&ty, &o, OverrideChange::DamageType(DamageType::Physical));
        assert_eq!(o.damage_type, Some(DamageType::Physical));
        assert_eq!(o.base_damage, Some(5.0));
    }

    #[test]
    fn the_abilitys_own_value_clears_the_override() {
        let ty = ability(None);
        let o = BossInstanceOverrides {
            base_damage: Some(5.0),
            boss_targetable: Some(false),
            ..Default::default()
        };
        let o = apply_override(&ty, &o, OverrideChange::Damage(100_000.0));
        assert_eq!(o.base_damage, None);
        let o = apply_override(&ty, &o, OverrideChange::Targetable(true));
        assert!(o.is_empty());
    }

    #[test]
    fn raidwide_is_refused_on_a_tank_buster_only() {
        let buster = ability(Some(TankBuster::DEFAULT));
        let o = apply_override(
            &buster,
            &BossInstanceOverrides::default(),
            OverrideChange::Pattern(TargetPattern::Raidwide),
        );
        assert!(o.is_empty());
        let plain = ability(None);
        let o = apply_override(
            &plain,
            &BossInstanceOverrides::default(),
            OverrideChange::Pattern(TargetPattern::Raidwide),
        );
        assert_eq!(o.target_pattern, Some(TargetPattern::Raidwide));
    }

    #[test]
    fn hits_on_exists_on_a_tank_buster_only() {
        let buster = ability(Some(TankBuster {
            all_tanks: true,
            ..TankBuster::DEFAULT
        }));
        let o = apply_override(
            &buster,
            &BossInstanceOverrides::default(),
            OverrideChange::AllTanks(false),
        );
        assert_eq!(o.all_tanks, Some(false));
        let o = apply_override(&buster, &o, OverrideChange::AllTanks(true));
        assert_eq!(o.all_tanks, None);
        let plain = ability(None);
        let o = apply_override(
            &plain,
            &BossInstanceOverrides::default(),
            OverrideChange::AllTanks(false),
        );
        assert!(o.is_empty());
    }

    #[test]
    fn clearing_one_field_keeps_the_others() {
        let o = BossInstanceOverrides {
            base_damage: Some(1.0),
            damage_type: Some(DamageType::Physical),
            ..Default::default()
        };
        let o = clear_override(&o, OverrideField::Damage);
        assert!(!is_overridden(&o, OverrideField::Damage));
        assert!(is_overridden(&o, OverrideField::DamageType));
    }

    #[test]
    fn the_form_sees_the_overridden_pattern() {
        let ty = ability(None);
        let o = BossInstanceOverrides {
            target_pattern: Some(TargetPattern::Raidwide),
            ..Default::default()
        };
        assert_eq!(
            effective_with(&ty, &o).target_pattern,
            TargetPattern::Raidwide
        );
    }

    #[test]
    fn only_a_changed_series_is_sent() {
        assert_eq!(series_input((1, 2.0), 1.0, 2.0), (None, None));
        assert_eq!(series_input((1, 2.0), 3.0, 2.0), (Some(3), None));
        assert_eq!(series_input((4, 2.0), 4.0, 5.0), (None, Some(5.0)));
    }

    #[test]
    fn the_series_fields_start_from_the_abilitys_own() {
        assert_eq!(base_series(&ability(None)), (1, DEFAULT_HIT_SPACING_SEC));
        let mut multi = ability(None);
        multi.multi_hit = Some(MultiHit {
            hits: 3,
            hit_spacing_sec: 4.0,
        });
        assert_eq!(base_series(&multi), (3, 4.0));
    }
}
