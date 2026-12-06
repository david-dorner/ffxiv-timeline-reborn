//! The conflicts list (right sidebar, bottom).
//!
//! Entry: `cx.new(|cx| ConflictsPanel::new(window, cx))` (the right sidebar, bottom; takes the
//! remaining height and scrolls).
//!
//! Sections ([`ConflictSection`]): Needs target (boss ability / mitigation rows that open an
//! inline popover-mode `TargetPicker`), Missing prerequisite, Locked out, Orphan mit and Still
//! counted (the non-blocking kind: the cast stays in the damage math). Row actions: `→`
//! selects the boss ability / asks the canvas to scroll to and flash the mit
//! (`AppState::request_mit_jump`), `×` deletes an orphan mit.

use std::collections::HashMap;

use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Context, ElementId, Entity, FontWeight,
    IntoElement, Render, ScrollHandle, SharedString, Subscription, Window,
};
use gpui_component::tooltip::Tooltip;

use ffxiv_timeline_core::{
    data::mit_library::get_mit_by_id,
    domain::{
        boss_ability_name::display_name,
        conflicts::Conflict,
        hit_series::hits_of,
        phases::phase_label_for,
        tank_buster::picker_excluded_slot_ids,
        targeting::{targeting_for_boss, targeting_for_mit},
        types::{effective_type, MitAffects, Phase, PlayerSlot},
    },
    logic::{
        conflict_sections::{section_of, ConflictSection},
        target_picker::slot_label,
        timeline_constants::seconds_to_timecode,
    },
    state::timeline_store::{BossInstancePatch, MitInstancePatch, SeriesHitPatch},
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{delete_glyph, AppButton, ButtonLook},
        icons::{icon, IconName},
        panels::{
            mit_inspector::caption,
            target_picker::{track_bounds, PressBounds, TargetPicker, TargetPickerProps},
        },
        scrollbar::classic_scrollbars,
        shared::{observe_state, section_heading, JobIcon, WindowCallback},
        theme::{self, rgb_hex},
    },
};

/// The `P2: ` / `I1: ` prefix of an instance title, empty outside any phase.
fn prefix_for_instance(effect_time: f64, phases: &[Phase]) -> String {
    phase_label_for(effect_time, phases).map_or(String::new(), |l| format!("{}: ", l.prefix()))
}

/// Everything one "Needs target" row shows.
struct UnsetRow {
    /// Row id: `b-<boss id>` / `m-<mit id>`.
    key: String,
    slot_chip: AnyElement,
    title: String,
    detail: String,
    action_title: &'static str,
    on_action: WindowCallback,
    props: TargetPickerProps,
}

pub struct ConflictsPanel {
    state: Entity<AppState>,
    /// One inline picker open at a time (its row id). A resolved conflict removes its row
    /// (and the picker with it); the stale id is harmless until the next user action.
    open_id: Option<String>,
    /// The picker entity of the open row, kept while that row is rendered.
    picker: Option<(String, Entity<TargetPicker>)>,
    /// Whether the open row was rendered in the current pass.
    picker_rendered: bool,
    /// Per-row bounds of the toggle: a press there does not count as "outside" for the picker.
    toggle_bounds: HashMap<String, PressBounds>,
    /// The list's scroll position.
    scroll: ScrollHandle,
    _state_sub: Subscription,
}

impl ConflictsPanel {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        Self {
            state,
            open_id: None,
            picker: None,
            picker_rendered: false,
            toggle_bounds: HashMap::new(),
            scroll: ScrollHandle::new(),
            _state_sub: sub,
        }
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.open_id = None;
        self.picker = None;
        cx.notify();
    }

    fn toggle_picker(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.open_id.as_deref() == Some(key) {
            self.open_id = None;
        } else {
            self.open_id = Some(key.to_string());
        }
        cx.notify();
    }
}

/// The 14px caution icon with a "Warning" tooltip.
fn caution(id: impl Into<ElementId>) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .child(icon(IconName::Caution, px(14.), rgb_hex(theme::WARNING)))
        .tooltip(|window, cx| Tooltip::new("Warning").build(window, cx))
}

/// The slot number and job icon of a conflict row.
fn slot_chip(id: impl Into<ElementId>, slot: &PlayerSlot, index: usize) -> AnyElement {
    let label = slot_label(slot);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(theme::rem(0.2))
        .tooltip({
            let title = format!("Slot {} · {label}", index + 1);
            move |window, cx| Tooltip::new(title.clone()).build(window, cx)
        })
        .child(slot_num((index + 1).to_string()))
        .child(
            JobIcon::new(("conflict-slot-icon", index), slot.job)
                .size(px(18.))
                .title(label),
        )
        .into_any_element()
}

/// A small slot number (or marker glyph) next to a job icon.
fn slot_num(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .min_w(px(10.))
        .text_right()
        .text_color(rgb_hex(theme::TEXT_FAINT))
        .text_size(theme::rem(0.65))
        .line_height(theme::line_height(0.0, 0.65))
        .child(text.into())
}

/// A row action button: `→` is an icon button, `danger` (the `×`) the delete glyph.
fn action_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    title: &'static str,
    danger: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AppButton {
    let button = if danger {
        delete_glyph(id)
    } else {
        AppButton::new(
            id,
            ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
        )
        .label(glyph)
    };
    button
        .tooltip(title)
        .on_click(move |_, window, cx| on_click(window, cx))
}

/// Title and detail text of a conflict row. Layout lengths snap to whole pixels, so the
/// row's 0.4rem and 0.2rem gaps (6.4 and 3.2 px) come out as 6 and 3: the column would start about 1px
/// early and end up about 2.5px wider than the intended 127.5px. The margin and the detail's
/// right padding restore that width, so the detail text wraps at the intended width.
fn body(title: String, detail: String, hover_group: Option<SharedString>) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .ml(px(1.0))
        .child(
            div()
                .truncate()
                .text_color(rgb_hex(theme::TEXT_BRIGHT))
                .text_size(theme::rem(0.78))
                .line_height(theme::line_height(0.0, 0.78))
                .font_weight(FontWeight::SEMIBOLD)
                .when_some(hover_group, |d, group| {
                    d.group_hover(group, |s| s.text_color(rgb_hex(theme::TEXT_STRONG)))
                })
                .child(title),
        )
        .child(
            div()
                .pr(px(2.5))
                .text_color(rgb_hex(theme::TEXT_SUBTLE))
                .text_size(theme::rem(0.7))
                .line_height(theme::line_height(1.3, 0.7))
                .child(detail),
        )
}

/// Plain row without a target picker (every section but Needs target).
fn plain_row(
    id: SharedString,
    slot: &PlayerSlot,
    index: usize,
    title: String,
    message: String,
    action: AppButton,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .bg(rgb_hex(theme::BG_CONFLICT_ROW))
        .border_1()
        .border_color(rgb_hex(theme::BORDER))
        .rounded(px(theme::RADIUS_MD))
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::rem(0.4))
                .px(theme::rem(0.45))
                .py(theme::rem(0.35))
                .child(caution((ElementId::from("conflict-caution"), id.clone())))
                .child(slot_chip(
                    (ElementId::from("conflict-slot"), id),
                    slot,
                    index,
                ))
                .child(body(title, message, None))
                .child(action),
        )
}

impl ConflictsPanel {
    /// A "Needs target" row: a toggle that opens an inline target picker, plus the row action.
    fn unset_row(
        &mut self,
        row: UnsetRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = row.key;
        let is_open = self.open_id.as_deref() == Some(key.as_str());
        let bounds = self.toggle_bounds.entry(key.clone()).or_default().clone();

        let picker = is_open.then(|| {
            self.picker_rendered = true;
            match &self.picker {
                Some((k, picker)) if *k == key => {
                    picker.update(cx, |p, cx| p.set_props(row.props.clone(), cx));
                    picker.clone()
                }
                _ => {
                    let bounds = bounds.clone();
                    let props = row.props.clone();
                    let picker = cx.new(|cx| {
                        TargetPicker::new(props, window, cx)
                            .bare()
                            .single_column()
                            .exclude_press(bounds)
                    });
                    self.picker = Some((key.clone(), picker.clone()));
                    picker
                }
            }
        });

        let group: SharedString = format!("conflict-toggle-{key}").into();
        let panel = cx.entity();
        let toggle_key = key.clone();
        let focus = window
            .use_keyed_state(
                (ElementId::from("conflict-toggle-focus"), key.clone()),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone();
        let toggle = div()
            .id((ElementId::from("conflict-toggle"), key.clone()))
            .group(group.clone())
            .track_focus(&focus.tab_stop(true))
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(theme::rem(0.4))
            .cursor_pointer()
            .tooltip(|window, cx| Tooltip::new("Click to pick a target").build(window, cx))
            .on_click(move |_, _, cx| {
                panel.update(cx, |p, cx| p.toggle_picker(&toggle_key, cx));
            })
            .child(track_bounds(bounds))
            .child(caution((ElementId::from("conflict-caution"), key.clone())))
            .child(row.slot_chip)
            .child(body(row.title, row.detail, Some(group)));

        let on_action = row.on_action;
        let action = action_button(
            (ElementId::from("conflict-action"), key.clone()),
            "→",
            row.action_title,
            false,
            move |window, cx| on_action(window, cx),
        );

        div()
            .id((ElementId::from("conflict-row"), key))
            .flex()
            .flex_col()
            .bg(rgb_hex(theme::BG_CONFLICT_ROW))
            .border_1()
            .border_color(rgb_hex(if is_open {
                theme::SELECTION
            } else {
                theme::BORDER
            }))
            .rounded(px(theme::RADIUS_MD))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::rem(0.4))
                    .px(theme::rem(0.45))
                    .py(theme::rem(0.35))
                    .child(toggle)
                    .child(action),
            )
            .children(picker.map(|picker| {
                div()
                    .border_t_1()
                    .border_color(rgb_hex(theme::BORDER))
                    .pt(theme::rem(0.4))
                    .px(theme::rem(0.45))
                    .pb(theme::rem(0.45))
                    .child(picker)
            }))
    }
}

impl Render for ConflictsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("ConflictsPanel");
        let (timeline, evaluation, alias_display) = {
            let app = self.state.read(cx);
            (
                app.timeline(),
                app.evaluation(),
                app.app_settings().alias_display,
            )
        };
        let Some(timeline) = timeline else {
            return div().into_any_element();
        };
        self.picker_rendered = false;

        let roster = &timeline.roster;
        let conflicts = &evaluation.conflicts;
        let phases = &timeline.phases;
        let slot_index = |id: &str| roster.iter().position(|s| s.id == id);

        let mut unset_rows: Vec<UnsetRow> = Vec::new();
        // Rows without a picker, with the section each belongs to.
        let mut plain_rows: Vec<(ConflictSection, AnyElement)> = Vec::new();

        for c in conflicts {
            match c {
                Conflict::UnsetTargetBossAbility {
                    boss_instance_id, ..
                } => {
                    let Some(inst) = timeline
                        .boss_ability_instances
                        .iter()
                        .find(|b| &b.id == boss_instance_id)
                    else {
                        continue;
                    };
                    let Some(ty) = timeline
                        .boss_ability_types
                        .iter()
                        .find(|t| t.id == inst.type_id)
                    else {
                        continue;
                    };
                    let effective = effective_type(inst, ty);
                    // The picker edits the first hit that still lacks a target: a hit with
                    // targets of its own is patched itself, one that inherits patches the
                    // placement.
                    let hits = hits_of(inst);
                    let hit_index = hits
                        .iter()
                        .position(|h| !targeting_for_boss(h, &effective_type(h, ty)).is_complete)
                        .unwrap_or(0);
                    let hit_effective = effective_type(&hits[hit_index], ty);
                    let own_hit_id = inst
                        .series
                        .as_ref()
                        .and_then(|s| s.hits.get(hit_index))
                        .filter(|h| h.target_slot_ids.is_some())
                        .map(|h| {
                            if hit_index == 0 {
                                inst.id.clone()
                            } else {
                                h.id.clone()
                            }
                        });
                    let targeting = targeting_for_boss(&hits[hit_index], &hit_effective);
                    let hit_ty = hit_effective.into_owned();
                    let ty = &*effective;
                    let state = self.state.clone();
                    let on_change_state = self.state.clone();
                    let id = boss_instance_id.clone();
                    let change_id = boss_instance_id.clone();
                    let panel = cx.entity();
                    unset_rows.push(UnsetRow {
                        key: format!("b-{boss_instance_id}"),
                        slot_chip: div()
                            .id((ElementId::from("conflict-slot-boss"), id.clone()))
                            .flex()
                            .items_center()
                            .gap(theme::rem(0.2))
                            .tooltip(|window, cx| Tooltip::new("Boss ability").build(window, cx))
                            .child(slot_num("⌬"))
                            .into_any_element(),
                        title: format!(
                            "{}{}",
                            prefix_for_instance(inst.effect_time, phases),
                            display_name(&ty.name, ty.alias.as_deref(), alias_display)
                        ),
                        detail: format!(
                            "{} at {} — pick a target",
                            ty.target_pattern.as_str(),
                            seconds_to_timecode(inst.effect_time)
                        ),
                        action_title: "Select this boss ability",
                        on_action: std::rc::Rc::new(move |_, cx| {
                            state.update(cx, |s, cx| s.select_boss_instance(&id, cx));
                        }),
                        props: TargetPickerProps {
                            roster: roster.to_vec(),
                            selected_ids: targeting.selection.clone(),
                            max_selections: targeting.max_count,
                            min_selections: Some(targeting.min_count),
                            excluded_slot_ids: picker_excluded_slot_ids(&hit_ty, roster),
                            on_change: std::rc::Rc::new(move |ids, _, cx| {
                                on_change_state.update(cx, |s, cx| {
                                    s.edit(cx, |store, _| match &own_hit_id {
                                        Some(hit_id) => store.update_series_hit(
                                            hit_id,
                                            SeriesHitPatch {
                                                target_slot_ids: Some(Some(ids)),
                                                ..Default::default()
                                            },
                                        ),
                                        None => store.update_boss_ability_instance(
                                            &change_id,
                                            BossInstancePatch {
                                                target_slot_ids: Some(ids),
                                                ..Default::default()
                                            },
                                        ),
                                    });
                                });
                            }),
                            on_close: std::rc::Rc::new(move |_, cx| {
                                panel.update(cx, |p, cx| p.close_picker(cx));
                            }),
                            dismiss_on_outside_click: true,
                        },
                    });
                }
                Conflict::UnsetTargetMitigation {
                    mit_instance_id, ..
                } => {
                    let Some(m) = timeline
                        .mitigation_instances
                        .iter()
                        .find(|m| &m.id == mit_instance_id)
                    else {
                        continue;
                    };
                    let Some(mt) = get_mit_by_id(&m.type_id) else {
                        continue;
                    };
                    let Some(idx) = slot_index(&m.player_slot_id) else {
                        continue;
                    };
                    let targeting = targeting_for_mit(m, mt);
                    let state = self.state.clone();
                    let on_change_state = self.state.clone();
                    let id = mit_instance_id.clone();
                    let change_id = mit_instance_id.clone();
                    let panel = cx.entity();
                    unset_rows.push(UnsetRow {
                        key: format!("m-{mit_instance_id}"),
                        slot_chip: slot_chip(
                            (ElementId::from("conflict-slot"), format!("m-{id}")),
                            &roster[idx],
                            idx,
                        ),
                        title: mt.name.clone(),
                        detail: format!(
                            "placed {} — pick a target",
                            seconds_to_timecode(m.effect_time)
                        ),
                        action_title: "Scroll to this mit",
                        on_action: std::rc::Rc::new(move |_, cx| {
                            state.update(cx, |s, cx| s.request_mit_jump(&id, cx));
                        }),
                        props: TargetPickerProps {
                            roster: roster.to_vec(),
                            selected_ids: targeting.selection.clone(),
                            max_selections: targeting.max_count,
                            min_selections: Some(targeting.min_count),
                            excluded_slot_ids: if mt.affects == MitAffects::Target {
                                vec![m.player_slot_id.clone()]
                            } else {
                                Vec::new()
                            },
                            on_change: std::rc::Rc::new(move |ids, _, cx| {
                                on_change_state.update(cx, |s, cx| {
                                    s.edit(cx, |store, _| {
                                        store.update_mitigation_instance(
                                            &change_id,
                                            MitInstancePatch {
                                                target_slot_ids: Some(ids),
                                                ..Default::default()
                                            },
                                        )
                                    });
                                });
                            }),
                            on_close: std::rc::Rc::new(move |_, cx| {
                                panel.update(cx, |p, cx| p.close_picker(cx));
                            }),
                            dismiss_on_outside_click: true,
                        },
                    });
                }
                Conflict::MissingConsumedMit {
                    mit_instance_id,
                    message,
                }
                | Conflict::LockedOut {
                    mit_instance_id,
                    message,
                    ..
                }
                | Conflict::OutsideParentWindow {
                    mit_instance_id,
                    message,
                }
                | Conflict::ResourceShort {
                    mit_instance_id,
                    message,
                }
                | Conflict::CardNotInHand {
                    mit_instance_id,
                    message,
                }
                | Conflict::NothingToSpread {
                    mit_instance_id,
                    message,
                }
                | Conflict::NothingToRemove {
                    mit_instance_id,
                    message,
                } => {
                    let Some(m) = timeline
                        .mitigation_instances
                        .iter()
                        .find(|m| &m.id == mit_instance_id)
                    else {
                        continue;
                    };
                    let Some(mt) = get_mit_by_id(&m.type_id) else {
                        continue;
                    };
                    let Some(idx) = slot_index(&m.player_slot_id) else {
                        continue;
                    };
                    let state = self.state.clone();
                    let id = mit_instance_id.clone();
                    plain_rows.push((
                        section_of(c),
                        plain_row(
                            SharedString::from(format!("missing-{id}")),
                            &roster[idx],
                            idx,
                            mt.name.clone(),
                            message.clone(),
                            action_button(
                                (ElementId::from("conflict-action-missing"), id.clone()),
                                "→",
                                "Scroll to this mit",
                                false,
                                move |_, cx| {
                                    state.update(cx, |s, cx| s.request_mit_jump(&id, cx));
                                },
                            ),
                        )
                        .into_any_element(),
                    ));
                }
                Conflict::OrphanMit {
                    mit_instance_id,
                    message,
                } => {
                    let Some(m) = timeline
                        .mitigation_instances
                        .iter()
                        .find(|m| &m.id == mit_instance_id)
                    else {
                        continue;
                    };
                    let Some(mt) = get_mit_by_id(&m.type_id) else {
                        continue;
                    };
                    let Some(idx) = slot_index(&m.player_slot_id) else {
                        continue;
                    };
                    let state = self.state.clone();
                    let id = mit_instance_id.clone();
                    plain_rows.push((
                        section_of(c),
                        plain_row(
                            SharedString::from(format!("orphan-{id}")),
                            &roster[idx],
                            idx,
                            mt.name.clone(),
                            message.clone(),
                            action_button(
                                (ElementId::from("conflict-action-orphan"), id.clone()),
                                "×",
                                "Delete this orphan mit",
                                true,
                                move |_, cx| {
                                    state.update(cx, |s, cx| {
                                        s.edit(cx, |store, _| {
                                            store.remove_mitigation_instance(&id)
                                        });
                                    });
                                },
                            ),
                        )
                        .into_any_element(),
                    ));
                }
            }
        }

        let unset_elements: Vec<AnyElement> = unset_rows
            .into_iter()
            .map(|row| self.unset_row(row, window, cx).into_any_element())
            .collect();
        // The open row is gone (resolved): its picker is dropped with it.
        if !self.picker_rendered {
            self.picker = None;
        }

        let section = |title: &str, rows: Vec<AnyElement>| {
            (!rows.is_empty()).then(|| {
                div()
                    .child(
                        div()
                            .mb(theme::rem(0.35))
                            .child(section_heading(window, title, 0.7)),
                    )
                    .child(div().flex().flex_col().gap(theme::rem(0.35)).children(rows))
            })
        };
        let needs_target = section(ConflictSection::NeedsTarget.title(), unset_elements);
        let mut by_section: Vec<(ConflictSection, Vec<AnyElement>)> = [
            ConflictSection::MissingPrerequisite,
            ConflictSection::LockedOut,
            ConflictSection::OrphanMit,
            ConflictSection::StillCounted,
        ]
        .into_iter()
        .map(|kind| (kind, Vec::new()))
        .collect();
        for (kind, row) in plain_rows {
            if let Some((_, rows)) = by_section.iter_mut().find(|(k, _)| *k == kind) {
                rows.push(row);
            }
        }
        let plain_sections: Vec<_> = by_section
            .into_iter()
            .filter_map(|(kind, rows)| section(kind.title(), rows))
            .collect();

        let count = conflicts.len();
        let badge = div()
            .min_w(theme::rem(1.5))
            .text_center()
            .px(theme::rem(0.4))
            .py(theme::rem(0.05))
            .rounded(px(999.))
            .bg(rgb_hex(if count == 0 {
                theme::BADGE_ZERO_BG
            } else {
                theme::BADGE_BG
            }))
            .text_color(rgb_hex(if count == 0 {
                theme::BADGE_ZERO_TEXT
            } else {
                theme::TEXT_ON_SOLID
            }))
            .text_size(theme::rem(0.72))
            .line_height(theme::line_height(0.0, 0.72))
            .font_weight(FontWeight::BOLD)
            .child(count.to_string());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme::rem(0.5))
            .child(caption(
                window,
                "Conflicts",
                0.04,
                0.85,
                FontWeight::BOLD,
                theme::TEXT_LABEL,
            ))
            .child(badge);

        // The right padding grows by the scrollbar track width once the list overflows.
        let overflows = f32::from(self.scroll.max_offset().y).abs() > 0.5;
        // The scroll extent is only known after layout: draw once more when it flips.
        let settle = {
            let handle = self.scroll.clone();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    if (f32::from(handle.max_offset().y).abs() > 0.5) != overflows {
                        window.request_animation_frame();
                    }
                },
            )
            .absolute()
            .inset_0()
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .id("conflicts-panel")
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .gap(theme::rem(0.75))
                    .pl(theme::rem(0.9))
                    .pr(px(0.9 * theme::REM
                        + if overflows {
                            theme::SCROLLBAR_WIDTH
                        } else {
                            0.0
                        }))
                    .py(theme::rem(0.75))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(header)
                    .when(count == 0, |d| {
                        d.child(
                            div()
                                .italic()
                                .text_color(rgb_hex(theme::TEXT_EMPTY))
                                .text_size(theme::rem(0.75))
                                .line_height(theme::line_height(0.0, 0.75))
                                .child("No conflicts. Timeline is clean."),
                        )
                    })
                    .children(needs_target)
                    .children(plain_sections),
            )
            .child(settle)
            .when(overflows, |d| {
                d.child(classic_scrollbars(
                    "conflicts-bar",
                    &self.scroll,
                    true,
                    false,
                ))
            })
            .into_any_element()
    }
}
