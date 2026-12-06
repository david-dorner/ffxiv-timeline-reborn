//! The Boss Abilities panel in the left sidebar.
//!
//! Entry: `cx.new(|cx| BossAbilityPanel::new(window, cx))` (the left sidebar, below the phases).
//!
//! Header (title, Import / Export), the `+ New Ability` toggle or the new-type form, a search
//! and sort row, a hint and the list of ability types: collapsed entries (chevron, name,
//! remove; draggable to reorder in the custom sort) and the expanded entries
//! ([`type_editor::TypeEditor`]). Selecting a boss instance anywhere expands its type and
//! scrolls its row into view ([`scroll::SidebarScroll`]); the editor layout hands the sidebar's
//! scroll handle to [`BossAbilityPanel::scroll`]. Any number of entries can be expanded at
//! once.

mod add_placement;
mod details;
mod hit_row;
mod instance_row;
mod new_type;
mod plain;
mod scroll;
pub(crate) mod select;
mod type_editor;

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui::{
    div, point, prelude::*, px, BoxShadow, Context, Entity, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, Render, SharedString, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use ffxiv_timeline_core::{
    domain::{
        boss_ability_name::{display_name, AliasDisplay},
        hit_series::find_hit,
        tank_buster::hit_series,
        types::{BossAbilityType, TimelineFile},
    },
    logic::{
        ability_color::ability_text_color,
        boss_panel::{filter_types, ordered_types, TypeSort, TYPE_SORTS},
    },
    state::timeline_store::SelectedKind,
};

use self::{
    new_type::NewTypeForm,
    scroll::SidebarScroll,
    select::{SelectChanged, SelectField, SelectLook},
    type_editor::TypeEditor,
};
use crate::{
    app::{file_ops, state::AppState},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{delete_glyph, AppButton, ButtonLook},
        modals::{
            delete_boss_type::request_delete,
            form_input::{input_state, plain_input, InputLook},
        },
        shared::observe_state,
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

/// The search field: the compact control height (24px), font 0.78rem.
const SEARCH_INPUT: InputLook = InputLook {
    pad_x: 0.4,
    pad_y: 0.0,
    font: 0.78,
};

/// What a collapsed entry carries while it is dragged: the type's index in the timeline's list.
struct TypeDrag {
    index: usize,
}

/// The view that follows the pointer during a drag.
struct DragGhost {
    label: SharedString,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(theme::rem(0.6))
            .py(theme::rem(0.3))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb_hex(theme::SELECTION))
            .bg(rgb_hex(theme::BG_BUTTON))
            .text_size(theme::rem(0.85))
            .line_height(theme::line_height(0.0, 0.85))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb_hex(theme::TEXT_TYPE_NAME))
            .child(self.label.clone())
    }
}

/// Inline error text shown under a form field.
pub(super) fn form_error(message: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_size(theme::rem(0.75))
        .line_height(theme::line_height(0.0, 0.75))
        .text_color(rgb_hex(theme::DANGER_TEXT))
        .child(message.into())
}

pub struct BossAbilityPanel {
    state: Entity<AppState>,
    /// The new-type form, while it is open.
    new_form: Option<Entity<NewTypeForm>>,
    /// Ids of the expanded ability types.
    expanded: Vec<String>,
    /// The editors of the expanded entries (created only while expanded).
    editors: HashMap<String, Entity<TypeEditor>>,
    scroll: Rc<SidebarScroll>,
    /// How the list is ordered; a viewing choice that is not stored.
    sort: TypeSort,
    sort_select: Entity<SelectField>,
    search: Entity<InputState>,
    /// Selection serial and timeline seen by the last render; a change of either re-runs
    /// [`Self::follow_selection`].
    last_serial: u64,
    last_timeline: Option<Arc<TimelineFile>>,
    _subs: Vec<Subscription>,
}

impl BossAbilityPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        let sort_labels: Vec<&str> = TYPE_SORTS.iter().map(|s| s.label()).collect();
        let sort_select = cx.new(|cx| SelectField::new(&sort_labels, 0, SelectLook::Compact, cx));
        let search = input_state("", "Search\u{2026}", window, cx);
        let subs = vec![
            sub,
            cx.subscribe(&sort_select, |this, select, ev: &SelectChanged, cx| {
                if let Some(sort) = TYPE_SORTS.get(ev.0) {
                    this.sort = *sort;
                    select.update(cx, |s, cx| s.set_selected(ev.0, cx));
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            state,
            new_form: None,
            expanded: Vec::new(),
            editors: HashMap::new(),
            scroll: Rc::new(SidebarScroll::default()),
            sort: TypeSort::default(),
            sort_select,
            search,
            last_serial: 0,
            last_timeline: None,
            _subs: subs,
        }
    }

    /// The sidebar scroll helper; the editor layout sets the sidebar's `ScrollHandle` on it.
    pub fn scroll(&self) -> Rc<SidebarScroll> {
        self.scroll.clone()
    }

    /// Expands or collapses a type, and drops the instance selection.
    fn toggle(&mut self, type_id: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.expanded.iter().position(|id| id == type_id) {
            self.expanded.remove(at);
        } else {
            self.expanded.push(type_id.to_string());
        }
        self.state.update(cx, |s, cx| s.deselect_instance(cx));
        cx.notify();
    }

    /// Moves the type at list index `from` to index `to` (one undo step).
    fn move_type(&self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| store.reorder_boss_ability_type(from, to));
        });
    }

    /// The text typed in the search field.
    fn query(&self, cx: &Context<Self>) -> String {
        self.search.read(cx).value().to_string()
    }

    /// A selected boss instance expands its type and is scrolled into view.
    fn follow_selection(&mut self, timeline: &Arc<TimelineFile>, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let serial = state.boss_selection_serial();
        let selected = state
            .selected_instance()
            .filter(|s| s.kind == SelectedKind::Boss)
            .map(|s| s.id.clone());
        let document_changed = self
            .last_timeline
            .as_ref()
            .is_none_or(|last| !Arc::ptr_eq(last, timeline));
        let selection_changed = serial != self.last_serial;
        if let Some(id) = selected {
            let mut expanded_changed = false;
            if selection_changed || document_changed {
                // The selection may be a later hit of a series: its placement's type opens.
                if let Some(hit) = find_hit(&timeline.boss_ability_instances, &id) {
                    let type_id = &hit.instance.type_id;
                    if !self.expanded.contains(type_id) {
                        self.expanded.push(type_id.clone());
                        expanded_changed = true;
                    }
                }
            }
            if selection_changed || expanded_changed {
                let row = find_hit(&timeline.boss_ability_instances, &id)
                    .map_or(id, |hit| hit.instance.id.clone());
                self.scroll.request(&row);
            }
        }
        self.last_serial = serial;
        self.last_timeline = Some(timeline.clone());
    }

    /// How type names are shown in the list: the preferred alias form, or the official name
    /// when the preference is off.
    fn alias_mode(&self, cx: &Context<Self>) -> AliasDisplay {
        let settings = self.state.read(cx).app_settings();
        if settings.alias_in_list {
            settings.alias_display
        } else {
            AliasDisplay::Official
        }
    }

    /// A collapsed ability type row: chevron, name, remove. `index` is the type's position in
    /// the timeline's list; with `draggable` the row can be dropped on another one.
    fn collapsed_entry(
        &self,
        ty: &BossAbilityType,
        index: usize,
        draggable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.state.read(cx).ability_colors();
        let name_color = ability_text_color(
            ty.damage_type,
            ty.target_pattern,
            colors.surfaced_scheme,
            colors,
        )
        .and_then(theme::parse_hex_color)
        .map(theme::readable_text)
        .unwrap_or_else(|| rgb_hex(theme::TEXT_TYPE_NAME));
        let this = cx.weak_entity();
        let id = ty.id.clone();
        let badges = type_badges(ty);
        let shown_name = display_name(&ty.name, ty.alias.as_deref(), self.alias_mode(cx));
        let stop =
            |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut gpui::App| cx.stop_propagation();
        let chevron = {
            let (this, id) = (this.clone(), id.clone());
            div()
                .flex_none()
                .on_mouse_down(MouseButton::Left, stop)
                .child(
                    AppButton::new(
                        SharedString::from(format!("boss-type-chevron-{}", ty.id)),
                        ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Compact)),
                    )
                    .label("\u{25b8}")
                    .on_click(move |_, _, cx| {
                        this.update(cx, |panel, cx| panel.toggle(&id, cx)).ok();
                    }),
                )
        };
        let remove = {
            let id = id.clone();
            div()
                .flex_none()
                .on_mouse_down(MouseButton::Left, stop)
                .child(
                    delete_glyph(SharedString::from(format!("boss-type-remove-{}", ty.id)))
                        .tooltip("Delete type (also removes its instances)")
                        .on_click(move |_, _, cx| {
                            request_delete(&id, cx);
                        }),
                )
        };
        div()
            .id(SharedString::from(format!("boss-type-entry-{}", ty.id)))
            .flex()
            .items_center()
            .gap(theme::rem(0.3))
            .px(theme::rem(0.5))
            .py(theme::rem(0.4))
            // Fixed row height; the 0.4rem paddings would snap to 6px and give a shorter row.
            .h(px(41.2))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_BUTTON))
            .bg(rgb_hex(theme::BG_BUTTON))
            .cursor_pointer()
            .hover(|s| {
                s.border_color(rgb_hex(theme::BORDER_ENTRY_HOVER))
                    .bg(rgb_hex(theme::BG_ENTRY_HOVER))
            })
            .on_click({
                let id = id.clone();
                cx.listener(move |this, _, _, cx| this.toggle(&id, cx))
            })
            .when(draggable, |row| {
                let label = SharedString::from(shown_name.clone());
                row.on_drag(TypeDrag { index }, move |_, _, _, cx| {
                    let label = label.clone();
                    cx.new(|_| DragGhost { label })
                })
                .drag_over::<TypeDrag>(move |style, drag, _, _| {
                    if drag.index == index {
                        return style;
                    }
                    // A 2px line on the edge the dragged row would land on.
                    let dy = if drag.index > index { 3. } else { -3. };
                    style
                        .border_color(rgb_hex(theme::SELECTION))
                        .shadow(vec![BoxShadow {
                            color: rgb_hex(theme::SELECTION),
                            offset: point(px(0.), px(dy)),
                            blur_radius: px(0.),
                            spread_radius: px(0.),
                            inset: true,
                        }])
                })
                .on_drop(cx.listener(move |this, drag: &TypeDrag, _, cx| {
                    this.move_type(drag.index, index, cx)
                }))
            })
            .child(chevron)
            .child(
                // The name gives way to the tags and the delete button: it is cut with an
                // ellipsis, never drawn under them.
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .px(theme::rem(0.3))
                    .py(theme::rem(0.2))
                    .text_size(theme::rem(0.9))
                    .line_height(theme::line_height(0.0, 0.9))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(name_color)
                    .child(SharedString::from(shown_name)),
            )
            .child(badges)
            .child(remove)
    }
}

/// A small outlined tag.
fn tag(text: SharedString, color: theme::Token) -> impl IntoElement {
    div()
        .flex_none()
        .px(theme::rem(0.3))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb_hex(color))
        .text_size(theme::rem(0.6))
        .line_height(theme::line_height(0.0, 0.6))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb_hex(color))
        .child(text)
}

/// The tags after a type's name, the same in the list and in the editor: "TANK" for a tank
/// buster and "x3" for a type that places several hits.
pub(super) fn type_badges(ty: &BossAbilityType) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::rem(0.25))
        .children(
            ty.tank_buster
                .map(|_| tag("TANK".into(), theme::TANK_BUSTER)),
        )
        .children(hit_series(ty).map(|(hits, _)| tag(format!("x{hits}").into(), theme::TEXT_MUTED)))
}

/// Panel title with the Import / Export links.
fn header(window: &Window) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(theme::rem(0.5))
        .pb(theme::rem(0.5))
        .mb(theme::rem(0.5))
        .border_b_1()
        .border_color(rgb_hex(theme::BORDER_PANEL_RULE))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(theme::rem(0.85))
                .line_height(theme::line_height(0.0, 0.85))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb_hex(theme::TEXT_LABEL))
                .child(letter_spaced_upper(
                    window,
                    "Boss Abilities",
                    0.04,
                    0.85,
                    FontWeight::BOLD,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::rem(0.35))
                .child(
                    AppButton::new(
                        "boss-panel-import",
                        ButtonLook::Kind(ButtonKind::HeaderLink),
                    )
                    .label("Import")
                    .on_click(|_, window, cx| file_ops::import_boss_abilities(window, cx)),
                )
                .child(
                    AppButton::new(
                        "boss-panel-export",
                        ButtonLook::Kind(ButtonKind::HeaderLink),
                    )
                    .label("Export")
                    .on_click(|_, window, cx| file_ops::export_boss_abilities(window, cx)),
                ),
        )
}

impl Render for BossAbilityPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("BossAbilityPanel");
        let Some(timeline) = self.state.read(cx).timeline() else {
            return div().into_any_element();
        };
        self.follow_selection(&timeline, cx);

        // Create the editors of the expanded types; drop the others.
        self.expanded
            .retain(|id| timeline.boss_ability_types.iter().any(|t| &t.id == id));
        self.editors.retain(|id, _| self.expanded.contains(id));
        for id in self.expanded.clone() {
            if self.editors.contains_key(&id) {
                continue;
            }
            let Some(ty) = timeline.boss_ability_types.iter().find(|t| t.id == id) else {
                continue;
            };
            let scroll = self.scroll.clone();
            let this = cx.weak_entity();
            let type_id = id.clone();
            let on_toggle: type_editor::ToggleCallback = Rc::new(move |_, cx| {
                this.update(cx, |panel, cx| panel.toggle(&type_id, cx)).ok();
            });
            let editor = cx.new(|cx| TypeEditor::new(ty, scroll, on_toggle, window, cx));
            self.editors.insert(id, editor);
        }

        let this = cx.weak_entity();
        let close_form: type_editor::ToggleCallback = Rc::new(move |_, cx| {
            this.update(cx, |panel, cx| {
                panel.new_form = None;
                cx.notify();
            })
            .ok();
        });
        let new_ability = match &self.new_form {
            None => {
                let open_button = |id: &'static str, label: &'static str, tank_buster: bool| {
                    let close_form = close_form.clone();
                    // Each button keeps room for its label; when both no longer fit on
                    // one line the second wraps below, full width.
                    div().flex_1().min_w(theme::rem(9.0)).child(
                        AppButton::new(id, ButtonLook::Kind(ButtonKind::DashedAdd))
                            .label(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let on_close = close_form.clone();
                                this.new_form =
                                    Some(cx.new(|cx| {
                                        NewTypeForm::new(tank_buster, on_close, window, cx)
                                    }));
                                cx.notify();
                            })),
                    )
                };
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme::rem(0.4))
                    .mb(theme::rem(0.5))
                    .child(open_button("new-ability-toggle", "+ New Ability", false))
                    .child(open_button(
                        "new-tank-buster-toggle",
                        "+ New Tank Buster",
                        true,
                    ))
                    .into_any_element()
            }
            Some(form) => form.clone().into_any_element(),
        };

        let types = &timeline.boss_ability_types;
        let searchable = types.len() >= 2;
        let query = if searchable {
            self.query(cx)
        } else {
            String::new()
        };
        let searching = !query.trim().is_empty();
        let draggable = searchable && self.sort == TypeSort::Custom && !searching;
        let search_row = searchable.then(|| {
            let search = plain_input(
                "boss-type-search",
                &self.search.clone(),
                SEARCH_INPUT,
                false,
                window,
                cx,
            )
            .w_full()
            .h(px(theme::CONTROL_HEIGHT_COMPACT))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    window.blur(cx);
                    cx.stop_propagation();
                }
            }));
            // The two controls are stacked: side by side the search field is too narrow to
            // show its placeholder in a narrow sidebar.
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.25))
                .mb(theme::rem(0.5))
                .child(search)
                .child(self.sort_select.clone())
                .children((!draggable).then(|| {
                    div()
                        .text_size(theme::rem(0.68))
                        .line_height(theme::line_height(0.0, 0.68))
                        .text_color(rgb_hex(theme::TEXT_MUTED))
                        .child("Switch to Custom to reorder")
                }))
        });

        let hint = div()
            .mb(theme::rem(0.75))
            .text_size(theme::rem(0.75))
            .line_height(theme::line_height(0.0, 0.75))
            .text_color(rgb_hex(theme::TEXT_MUTED))
            .child("Edit metadata here. Click the boss lane to place at a time.");

        let list = if timeline.boss_ability_types.is_empty() {
            div()
                .py(theme::rem(0.5))
                .text_size(theme::rem(0.8))
                .line_height(theme::line_height(0.0, 0.8))
                .italic()
                .text_color(rgb_hex(theme::TEXT_FAINT))
                .child("None defined yet. Use \u{201c}+ New Ability\u{201d} above.")
                .into_any_element()
        } else {
            let mut entries = div().flex().flex_col().gap(theme::rem(0.5));
            let ordered = ordered_types(
                types,
                &timeline.boss_ability_instances,
                self.sort,
                self.alias_mode(cx),
            );
            let matching: Vec<&str> = filter_types(ordered.iter().copied(), &query)
                .iter()
                .map(|t| t.id.as_str())
                .collect();
            let mut shown = 0;
            for ty in ordered {
                // An expanded type stays on screen whatever the search says.
                let editor = self.editors.get(&ty.id);
                if editor.is_none() && !matching.contains(&ty.id.as_str()) {
                    continue;
                }
                shown += 1;
                entries = match editor {
                    Some(editor) => entries.child(editor.clone()),
                    None => {
                        let index = types.iter().position(|t| t.id == ty.id).unwrap_or(0);
                        entries.child(self.collapsed_entry(ty, index, draggable, cx))
                    }
                };
            }
            if shown == 0 {
                entries = entries.child(
                    div()
                        .py(theme::rem(0.5))
                        .text_size(theme::rem(0.8))
                        .line_height(theme::line_height(0.0, 0.8))
                        .italic()
                        .text_color(rgb_hex(theme::TEXT_FAINT))
                        .child("No abilities match"),
                );
            }
            entries.into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(header(window))
            .child(new_ability)
            .children(search_row)
            .child(hint)
            .child(div().mb(theme::rem(0.75)).child(list))
            .into_any_element()
    }
}
