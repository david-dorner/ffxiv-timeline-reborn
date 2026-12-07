//! The 8-slot roster strip above the editor.
//!
//! Entry: `cx.new(|cx| RosterPanel::new(window, cx))` (the first row of the app body: full
//! width, auto height).
//!
//! The Job picker popover is a `deferred` child so it paints over the editor below (see
//! `job_picker.rs`).

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui::{
    deferred, div, prelude::*, px, Bounds, Context, Entity, FocusHandle, FontWeight, Hsla,
    IntoElement, Render, SharedString, Subscription, Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    domain::types::{JobOrUnset, Role},
    logic::roster_panel::{
        anchor_right, committed_hp, committed_mind, committed_strength, format_hp, hover_glyph,
        hp_field_label, hp_in_range, mind_field_label, mind_in_range, mit_count_by_slot,
        move_label, move_target, refocus_dir, shows_strength, slot_name, strength_field_hint,
        strength_in_range, trigger_label, visibility_title, MoveDir,
    },
};

use crate::{
    app::state::{AppState, ModalKind},
    ui::{
        anim::hover_reveal_opacity,
        buttons::ButtonKind,
        controls::{AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, NumberField},
        focus::offset_outline,
        icons::{icon_inherit, IconName},
        panels::{
            job_picker::{JobPicker, JobPickerProps},
            target_picker::{track_bounds, PressBounds},
        },
        shared::{job_color, observe_state, JobIcon},
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

const SLOTS: usize = 8;

/// Width in px of the HP, Mind and Strength fields: all three share both edges.
const FIELD_PX: f32 = 48.0;

/// Width in px of the caption column (`HP:`, `MND:`, `STR:`), right-aligned against the
/// fields.
const CAPTION_PX: f32 = 28.0;

/// Minimum width in px of the job icon button: the name truncates first, never the icon.
const TRIGGER_MIN_PX: f32 = 28.0;
/// Width reserved for the visibility button beside the trigger.
const VISIBILITY_PX: f32 = 16.0;

/// Minimum height in px of a tile: two field rows (a 12px line, 0.15rem padding and a
/// border each, 2px apart) plus the tile's padding. Every tile has it, so the tiles of a
/// roster are equally high whatever fields they hold.
const TILE_MIN_HEIGHT: f32 = 51.0;

pub struct RosterPanel {
    state: Entity<AppState>,
    /// One HP field per slot.
    hp_fields: Vec<Entity<NumberField>>,
    /// One Mind field per slot (shown on healer slots only).
    mind_fields: Vec<Entity<NumberField>>,
    /// One Strength field per slot (shown on tank slots only). Its value 0 is a blank field.
    strength_fields: Vec<Entity<NumberField>>,
    /// The slot whose Job picker is open and its view.
    picker: Option<(usize, Entity<JobPicker>)>,
    trigger_bounds: Vec<PressBounds>,
    trigger_focus: Vec<FocusHandle>,
    /// Focus of each slot row, to tell when focus is inside it.
    slot_focus: Vec<FocusHandle>,
    /// Reorder arrows by slot id.
    arrow_focus: HashMap<String, [FocusHandle; 2]>,
    trigger_hover: [bool; SLOTS],
    slot_hover: [bool; SLOTS],
    /// The reorder pill hangs below the slot, so hovering it is tracked separately
    /// from hovering the slot's own box.
    pill_hover: [bool; SLOTS],
    _subs: Vec<Subscription>,
}

impl RosterPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        let mut subs = vec![sub];
        let hp_fields: Vec<Entity<NumberField>> = (0..SLOTS)
            .map(|i| {
                let field = cx.new(|cx| {
                    NumberField::new_number(
                        committed_hp(None),
                        Some(|n| format_hp(*n)),
                        FieldLook::Dense,
                        window,
                        cx,
                    )
                    .width(FIELD_PX)
                    .validate(|n| hp_in_range(*n))
                    .on_clear()
                });
                subs.push(
                    cx.subscribe_in(&field, window, move |this, field, ev, window, cx| {
                        this.on_hp_event(i, field, ev, window, cx);
                    }),
                );
                field
            })
            .collect();
        let mind_fields: Vec<Entity<NumberField>> = (0..SLOTS)
            .map(|i| {
                let field = cx.new(|cx| {
                    NumberField::new_number(
                        committed_mind(None),
                        None,
                        FieldLook::Dense,
                        window,
                        cx,
                    )
                    .width(FIELD_PX)
                    .validate(|n| mind_in_range(*n))
                    .on_clear()
                });
                subs.push(
                    cx.subscribe_in(&field, window, move |this, field, ev, window, cx| {
                        this.on_mind_event(i, field, ev, window, cx);
                    }),
                );
                field
            })
            .collect();
        let strength_fields: Vec<Entity<NumberField>> = (0..SLOTS)
            .map(|i| {
                let field = cx.new(|cx| {
                    NumberField::new_optional_number(0.0, FieldLook::Dense, window, cx)
                        .width(FIELD_PX)
                        .validate(|n| strength_in_range(*n))
                        .on_clear()
                });
                subs.push(
                    cx.subscribe_in(&field, window, move |this, field, ev, window, cx| {
                        this.on_strength_event(i, field, ev, window, cx);
                    }),
                );
                field
            })
            .collect();
        Self {
            state,
            hp_fields,
            mind_fields,
            strength_fields,
            picker: None,
            trigger_bounds: (0..SLOTS)
                .map(|_| Rc::new(Cell::new(Bounds::default())))
                .collect(),
            trigger_focus: (0..SLOTS).map(|_| cx.focus_handle()).collect(),
            slot_focus: (0..SLOTS).map(|_| cx.focus_handle()).collect(),
            arrow_focus: HashMap::new(),
            trigger_hover: [false; SLOTS],
            slot_hover: [false; SLOTS],
            pill_hover: [false; SLOTS],
            _subs: subs,
        }
    }

    /// A committed HP value sets the slot's HP; clearing the field resets it to the default.
    fn on_hp_event(
        &mut self,
        i: usize,
        field: &Entity<NumberField>,
        event: &DraftEvent<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hp = match event {
            DraftEvent::Commit(v) => Some(*v),
            DraftEvent::Clear => None,
        };
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, ctx| {
                store.set_slot_hp(i, hp, ctx.job_hp_defaults)
            });
        });
        // The store clamps; show what it kept.
        let kept = self
            .state
            .read(cx)
            .timeline()
            .and_then(|t| t.roster.get(i).map(|s| committed_hp(s.hp)));
        if let Some(kept) = kept {
            field.update(cx, |f, cx| f.set_value(kept, window, cx));
        }
    }

    /// A committed Mind value sets the slot's Mind; clearing the field restores the default.
    fn on_mind_event(
        &mut self,
        i: usize,
        field: &Entity<NumberField>,
        event: &DraftEvent<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mind = match event {
            DraftEvent::Commit(v) => Some(*v),
            DraftEvent::Clear => None,
        };
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, ctx| {
                store.set_slot_mind(i, mind, ctx.job_hp_defaults)
            });
        });
        // The store clamps; show what it kept.
        let kept = self
            .state
            .read(cx)
            .timeline()
            .and_then(|t| t.roster.get(i).map(|s| committed_mind(s.mind)));
        if let Some(kept) = kept {
            field.update(cx, |f, cx| f.set_value(kept, window, cx));
        }
    }

    /// A committed Strength sets the slot's Strength; clearing the field returns to the job
    /// default (or to no Strength). A slot that already follows the default has nothing to
    /// clear.
    fn on_strength_event(
        &mut self,
        i: usize,
        field: &Entity<NumberField>,
        event: &DraftEvent<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let strength = match event {
            DraftEvent::Commit(v) => Some(*v),
            DraftEvent::Clear => {
                let typed = self
                    .state
                    .read(cx)
                    .timeline()
                    .and_then(|t| t.roster.get(i).map(|s| s.strength_is_manual()))
                    .unwrap_or(false);
                if !typed {
                    return;
                }
                None
            }
        };
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, ctx| {
                store.set_slot_strength(i, strength, ctx.job_hp_defaults)
            });
        });
        // The store clamps; show what it kept.
        let kept = self.state.read(cx).timeline().and_then(|t| {
            t.roster
                .get(i)
                .map(|s| committed_strength(s.strength).unwrap_or(0.0))
        });
        if let Some(kept) = kept {
            field.update(cx, |f, cx| f.set_value(kept, window, cx));
        }
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
        }
    }

    /// The trigger click: opens the Job picker of slot `i`, or closes it when already open.
    fn toggle_picker(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.picker, Some((open, _)) if open == i) {
            self.close_picker(cx);
            return;
        }
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(slot) = timeline.roster.get(i) else {
            return;
        };
        let mit_counts = mit_count_by_slot(&timeline.mitigation_instances);
        let this = cx.weak_entity();
        let state = self.state.clone();
        let exclude = self.trigger_bounds[i].clone();
        let props = JobPickerProps {
            current_job: slot.job,
            slot_index: i,
            current_name: slot.name_label.clone(),
            mit_count: mit_counts.get(&slot.id).copied().unwrap_or(0),
            anchor_right: anchor_right(i, timeline.roster.len()),
            on_pick: {
                let (this, state) = (this.clone(), state.clone());
                Rc::new(move |job, _, cx| {
                    state.update(cx, |s, cx| {
                        s.edit(cx, |store, ctx| {
                            store.set_slot_job(i, job, ctx.job_hp_defaults)
                        });
                    });
                    this.update(cx, |r, cx| r.close_picker(cx)).ok();
                })
            },
            on_rename: {
                let state = state.clone();
                Rc::new(move |name: String, _, cx| {
                    state.update(cx, |s, cx| {
                        s.edit(cx, |store, _| store.set_slot_label(i, Some(&name)));
                    });
                })
            },
            on_close: {
                let this = this.clone();
                Rc::new(move |_, cx| {
                    this.update(cx, |r, cx| r.close_picker(cx)).ok();
                })
            },
        };
        let picker = cx.new(|cx| JobPicker::new(props, window, cx).exclude_press(exclude));
        self.picker = Some((i, picker));
        cx.notify();
    }

    /// The arrow click: reorder, then focus follows the moved slot.
    fn move_slot(
        &mut self,
        i: usize,
        slot_id: &str,
        dir: MoveDir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(to) = move_target(i, dir, SLOTS) else {
            return;
        };
        self.close_picker(cx);
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.reorder_slot(i, to));
        });
        let focus_dir = refocus_dir(to, dir, SLOTS);
        if let Some(handles) = self.arrow_focus.get(slot_id) {
            let handle = &handles[usize::from(focus_dir == MoveDir::Right)];
            window.focus(handle, cx);
        }
    }

    fn arrow_handles(&mut self, slot_id: &str, cx: &mut Context<Self>) -> [FocusHandle; 2] {
        self.arrow_focus
            .entry(slot_id.to_string())
            .or_insert_with(|| [cx.focus_handle(), cx.focus_handle()])
            .clone()
    }
}

/// The colour's luma as a gray of the same alpha.
fn gray(color: Hsla) -> Hsla {
    let c = color.to_rgb();
    let luma = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    gpui::Rgba {
        r: luma,
        g: luma,
        b: luma,
        a: c.a,
    }
    .into()
}

/// Fill of the reorder pill and the hover badge.
fn badge_bg() -> Hsla {
    theme::rgba_hex(theme::ROLE_BADGE_BG)
}

impl Render for RosterPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("RosterPanel");
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        let hidden: Vec<bool> = {
            let view = self.state.read(cx).view();
            timeline
                .roster
                .iter()
                .map(|s| view.lanes.is_hidden(&s.id))
                .collect()
        };
        let state = self.state.clone();

        let header = div()
            .flex()
            .items_center()
            .justify_start()
            .gap(theme::rem(0.75))
            .mb(theme::rem(0.4))
            .child(
                div()
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(letter_spaced_upper(
                        window,
                        "Roster",
                        0.05,
                        1.0,
                        FontWeight::SEMIBOLD,
                    )),
            )
            .child(
                AppButton::new(
                    "roster-job-defaults",
                    ButtonLook::Kind(ButtonKind::HeaderLink),
                )
                .child(
                    div()
                        .group("roster-job-defaults-label")
                        .flex()
                        .items_center()
                        .gap(theme::rem(0.3))
                        .child(
                            icon_inherit(IconName::Gear, px(13.))
                                .text_color(rgb_hex(theme::TEXT_LINK).opacity(0.85))
                                .group_hover("roster-job-defaults-label", |s| {
                                    s.text_color(rgb_hex(theme::TEXT_MENU_HOVER).opacity(0.85))
                                }),
                        )
                        .child("Configure job HP defaults"),
                )
                .on_click({
                    let state = state.clone();
                    move |_, _, cx| {
                        state.update(cx, |s, cx| s.open_modal(ModalKind::JobDefaults, cx));
                    }
                }),
            );

        let mut list = div()
            .grid()
            .grid_cols(SLOTS as u16)
            .gap(theme::rem(0.5))
            .w_full();
        for (i, slot) in timeline.roster.iter().enumerate() {
            let is_unset = slot.job == JobOrUnset::Unset;
            let is_hidden = hidden[i];
            let picker_open = matches!(self.picker, Some((open, _)) if open == i);
            let name = slot_name(slot);
            let slot_id = slot.id.clone();

            // Skip the job colour when hidden so the muted background wins.
            let bg = if is_unset {
                rgb_hex(theme::BG_PANEL)
            } else if is_hidden {
                rgb_hex(theme::BG_BUTTON)
            } else {
                job_color(slot.job)
            };
            let bg = if is_hidden { gray(bg) } else { bg };
            let opacity = if picker_open {
                1.0
            } else if is_hidden {
                0.55
            } else if is_unset {
                0.6
            } else {
                1.0
            };

            let trigger_hover = self.trigger_hover[i];
            let trigger_focus = self.trigger_focus[i].clone();
            let trigger_focused =
                trigger_focus.is_focused(window) && window.last_input_was_keyboard();
            let glyph_alpha = hover_reveal_opacity(
                ("roster-glyph", i),
                trigger_hover || trigger_focused,
                window,
                cx,
            );
            let trigger = div()
                .id(("roster-slot-trigger", i))
                .track_focus(&trigger_focus.tab_stop(true))
                .relative()
                .flex()
                .min_w(px(TRIGGER_MIN_PX))
                .items_center()
                .justify_start()
                .gap(theme::rem(0.5))
                .rounded(px(theme::RADIUS_SM))
                .cursor_pointer()
                .hover(|s| s.bg(theme::overlay_a(0.07)))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.trigger_hover[i] = *hovered;
                    cx.notify();
                }))
                // The picker excludes this trigger's bounds from its outside-press handler,
                // so the press does not close the popover before this click toggles it.
                .child(track_bounds(self.trigger_bounds[i].clone()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_picker(i, window, cx);
                }))
                .tooltip({
                    let label = SharedString::from(trigger_label(i, slot));
                    move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                })
                .child(
                    JobIcon::new(("roster-icon", i), slot.job)
                        .size(px(28.))
                        .title(name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .text_size(theme::rem(0.75))
                        .line_height(theme::line_height(0.0, 0.75))
                        .child(
                            div()
                                .text_color(rgb_hex(theme::TEXT))
                                .truncate()
                                .child(name.clone()),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .size(px(16.))
                        .rounded_full()
                        .bg(badge_bg())
                        .border_1()
                        .border_color(theme::rgba_hex(theme::ROLE_BADGE_BORDER))
                        .text_color(rgb_hex(theme::TEXT_STRONG))
                        .text_size(theme::rem(0.75))
                        .font_weight(FontWeight::BOLD)
                        .line_height(gpui::relative(1.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(glyph_alpha)
                        .child(hover_glyph(slot.job)),
                )
                .when(trigger_focused, |d| {
                    d.child(offset_outline(
                        2.0,
                        rgb_hex(theme::SELECTION),
                        2.0,
                        theme::RADIUS_SM,
                    ))
                });

            // The slot's field rows: a caption column and a field column, both fixed width, so
            // HP, Mind and Strength share their edges.
            let field_row = |id: &'static str,
                             caption: &'static str,
                             tooltip: String,
                             field: gpui::AnyElement,
                             focus: Option<gpui::Entity<gpui_component::input::InputState>>,
                             dimmed: bool,
                             window: &mut Window| {
                div()
                    .id((id, i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::rem(0.25))
                    .when(dimmed, |d| d.opacity(0.4).cursor_not_allowed())
                    .when(!dimmed, |d| d.cursor_text())
                    .tooltip({
                        let label = SharedString::from(tooltip);
                        move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .id((id, i + SLOTS))
                            .flex()
                            .flex_none()
                            .justify_end()
                            .w(px(CAPTION_PX))
                            .text_color(rgb_hex(theme::TEXT_CAPTION))
                            .text_size(theme::rem(0.65))
                            .line_height(theme::line_height(0.0, 0.65))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(letter_spaced_upper(
                                window,
                                caption,
                                0.04,
                                0.65,
                                FontWeight::SEMIBOLD,
                            ))
                            // Pressing the caption focuses the input.
                            .on_click(move |_, window, cx| {
                                if let Some(focus) = &focus {
                                    window.focus(&gpui::Focusable::focus_handle(focus, cx), cx);
                                }
                            }),
                    )
                    .child(field)
            };

            // HP field of the slot.
            let committed = committed_hp(slot.hp);
            let hp_field = &self.hp_fields[i];
            if !is_unset && *hp_field.read(cx).value() != committed {
                hp_field.update(cx, |f, cx| f.set_value(committed, window, cx));
            }
            let hp_input = if is_unset {
                // A disabled look-alike showing the default HP, not editable.
                div()
                    .w(px(FIELD_PX))
                    .px(theme::rem(0.2))
                    .py(theme::rem(0.15))
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(theme::rgba_hex(theme::DENSE_FIELD_BORDER))
                    .bg(theme::rgba_hex(theme::DENSE_FIELD_BG))
                    .text_color(rgb_hex(theme::TEXT_ON_ROLE))
                    .text_size(theme::rem(0.7))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(12.))
                    .text_center()
                    .font_family(theme::FONT_FIELD)
                    .child(format_hp(committed))
                    .into_any_element()
            } else {
                div()
                    .font_family(theme::FONT_FIELD)
                    .child(hp_field.clone())
                    .into_any_element()
            };
            let hp = field_row(
                "slot-hp-field",
                "HP:",
                hp_field_label(i),
                hp_input,
                (!is_unset).then(|| hp_field.read(cx).input().clone()),
                is_unset,
                window,
            );

            // Mind field of a healer slot.
            let mind = slot
                .job
                .job()
                .is_some_and(|j| j.role() == Role::Healer)
                .then(|| {
                    let committed = committed_mind(slot.mind);
                    let mind_field = &self.mind_fields[i];
                    if *mind_field.read(cx).value() != committed {
                        mind_field.update(cx, |f, cx| f.set_value(committed, window, cx));
                    }
                    field_row(
                        "slot-mind-field",
                        "MND:",
                        mind_field_label(i),
                        div()
                            .font_family(theme::FONT_FIELD)
                            .child(mind_field.clone())
                            .into_any_element(),
                        Some(mind_field.read(cx).input().clone()),
                        false,
                        window,
                    )
                });

            // Strength field of a tank slot; blank when the slot has none.
            let strength = shows_strength(slot).then(|| {
                let committed = committed_strength(slot.strength).unwrap_or(0.0);
                let strength_field = &self.strength_fields[i];
                if *strength_field.read(cx).value() != committed {
                    strength_field.update(cx, |f, cx| f.set_value(committed, window, cx));
                }
                field_row(
                    "slot-strength-field",
                    "STR:",
                    strength_field_hint(i),
                    div()
                        .font_family(theme::FONT_FIELD)
                        .child(strength_field.clone())
                        .into_any_element(),
                    Some(strength_field.read(cx).input().clone()),
                    false,
                    window,
                )
            });

            // A bare icon: the tile has no room for a bordered button beside the name.
            let visibility = div()
                .id(("slot-visibility", i))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(VISIBILITY_PX))
                .rounded(px(theme::RADIUS_SM))
                .cursor_pointer()
                .hover(|s| s.bg(theme::overlay_a(0.15)))
                .tooltip({
                    let label = SharedString::from(visibility_title(is_hidden));
                    move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                })
                .child(
                    icon_inherit(
                        if is_hidden {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                        px(13.),
                    )
                    .text_color(rgb_hex(theme::TEXT_ON_ROLE)),
                )
                .on_click({
                    let (state, slot_id) = (state.clone(), slot_id.clone());
                    move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            s.update_view(cx, |v| v.lanes.toggle_slot(&slot_id));
                        });
                    }
                });

            // Reorder pill: revealed on slot hover or focus within the slot.
            let [left_focus, right_focus] = self.arrow_handles(&slot.id, cx);
            let shown = self.slot_hover[i]
                || self.pill_hover[i]
                || self.slot_focus[i].contains_focused(window, cx);
            let pill_alpha = hover_reveal_opacity(("roster-reorder", i), shown, window, cx);
            let arrow = |dir: MoveDir, handle: FocusHandle| {
                let disabled = move_target(i, dir, SLOTS).is_none();
                let slot_id = slot_id.clone();
                let label = SharedString::from(move_label(slot, dir));
                let glyph = div()
                    .id((
                        "roster-slot-move",
                        i * 2 + usize::from(dir == MoveDir::Right),
                    ))
                    .track_focus(&handle.tab_stop(!disabled))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(20.))
                    // Each half fills the pill edge to edge, matching its inner radius (the
                    // 22px-tall pill minus its 1px border) on the outer side only.
                    .map(|d| match dir {
                        MoveDir::Left => d.rounded_l(px(10.)),
                        MoveDir::Right => d.rounded_r(px(10.)),
                    })
                    .text_size(px(10.))
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(dir.glyph());
                if disabled {
                    return glyph.opacity(0.35);
                }
                glyph
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(theme::overlay_a(0.12))
                            .text_color(rgb_hex(theme::TEXT_STRONG))
                    })
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.move_slot(i, &slot_id, dir, window, cx);
                    }))
            };
            let pill = div()
                .id(("roster-reorder-pill", i))
                .absolute()
                .bottom(px(-10.))
                .left(gpui::relative(0.5))
                .ml(px(-26.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(badge_bg())
                .border_1()
                .border_color(theme::rgba_hex(theme::ROLE_BADGE_BORDER))
                .opacity(pill_alpha)
                // Painted above the sibling slots.
                .occlude()
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.pill_hover[i] = *hovered;
                    cx.notify();
                }))
                .child(arrow(MoveDir::Left, left_focus))
                .child(
                    div()
                        .w(px(1.))
                        .h(px(12.))
                        .bg(theme::rgba_hex(theme::ROLE_BADGE_BORDER)),
                )
                .child(arrow(MoveDir::Right, right_focus));
            // The pill overhangs the strip: draw it in the top layer so the editor area below
            // does not cover it.
            let pill = deferred(pill).with_priority(5);

            let li = div()
                .id(("roster-slot", i))
                .track_focus(&self.slot_focus[i])
                .relative()
                .flex()
                .flex_col()
                .justify_center()
                .min_h(px(TILE_MIN_HEIGHT))
                .min_w_0()
                .px(theme::rem(0.4))
                .py(theme::rem(0.35))
                .rounded(px(theme::RADIUS_MD))
                .bg(bg)
                .opacity(opacity)
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.slot_hover[i] = *hovered;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme::rem(0.25))
                        .min_w_0()
                        .child(
                            // The visibility button sits next to the job name, in the
                            // header line of the tile.
                            div()
                                .flex()
                                .items_center()
                                .flex_1()
                                .min_w(px(TRIGGER_MIN_PX + VISIBILITY_PX))
                                .child(div().flex().min_w(px(TRIGGER_MIN_PX)).child(trigger))
                                .child(div().flex_none().child(visibility)),
                        )
                        .child(
                            // A healer's Mind and a tank's Strength sit under the HP: side by
                            // side they do not fit the tile.
                            div()
                                .flex()
                                .flex_none()
                                .flex_col()
                                .gap(px(2.))
                                .child(hp)
                                .children(mind)
                                .children(strength),
                        ),
                )
                .child(pill)
                .when_some(
                    self.picker
                        .as_ref()
                        .filter(|(open, _)| *open == i)
                        .map(|(_, p)| p.clone()),
                    |d, picker| d.child(picker),
                );
            list = list.child(li);
        }

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .px(theme::rem(1.0))
            .py(theme::rem(0.5))
            .border_b_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_STRIP))
            .child(header)
            .child(list)
            .into_any_element()
    }
}
