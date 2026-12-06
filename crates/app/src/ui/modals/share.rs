//! The Share modal ("Share to Discord").
//!
//! Entry: `cx.new(|cx| ShareModal::new(window, cx))`. The modal host (`app/root.rs`) creates
//! the view when the modal opens and drops it when `AppState::close_modal` runs, so the
//! Slice (From / To) starts as the whole fight on every open.
//! The content options write straight to the persisted Share options so the preview updates
//! live and the choice sticks.
//!
//! Layout: header with the title and the `×` button (focused on open), a two-pane body (the
//! scrolling 300px options column and the preview) and the footer with the character count,
//! Copy, Save as .md and Close. The view filters (phase, mitigation, tank busters, hits,
//! names, lead time) use the same toggles and select as the Simple toolbar. Option groups are drawn as a bordered box whose top border runs through the middle
//! of the legend. The radios of the Attribution group are 13px (ring + 7px dot) with the
//! standard arrow-key group behaviour of radio buttons.

use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

use gpui::{
    div, prelude::*, px, AnyElement, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, IntoElement, KeyDownEvent, Render, Subscription, Window,
};
use gpui_component::{
    input::{Textarea, TextareaState},
    scroll::ScrollableElement as _,
};

use ffxiv_timeline_core::{
    domain::boss_ability_name::AliasDisplay,
    logic::{
        share_image::sanitize_filename,
        share_markdown::{render_share_markdown, ShareSlice},
        share_modal::{
            build_share_input, commit_from, commit_to, count_label, is_over_limit, markdown_length,
            phase_choice, phase_pick_label, pick_phase_slice, validate_from, validate_to,
            whole_fight_slice,
        },
    },
    persistence::storage::FileFilter,
    prefs::share_options::{ShareAttribution, ShareOption, ShareOptions},
    util::format_number,
};

use crate::{
    app::{dialogs, state::AppState},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        checkbox::{Checkbox, Radio},
        controls::{AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, TimecodeField},
        focus::focus_ring,
        modal::Modal,
        panels::boss_abilities::select::{SelectChanged, SelectField, SelectLook},
        share_image::write_clipboard,
        shared::observe_state,
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
        toggle::Segmented,
    },
};

/// Width of the From / To fields in px.
const RANGE_FIELD_WIDTH: f32 = 80.0;

/// The save dialog's file filter.
const MARKDOWN_FILTER: FileFilter = FileFilter {
    name: "Markdown",
    extensions: &["md"],
};

/// The Windows default title of a save dialog opened without one.
const SAVE_DIALOG_TITLE: &str = "Save As";

/// The name choices in display order, with their labels.
const ALIAS_CHOICES: [(AliasDisplay, &str); 4] = [
    (AliasDisplay::Official, "Official name"),
    (AliasDisplay::Alias, "Alias"),
    (AliasDisplay::AliasWithOfficial, "Alias (official name)"),
    (AliasDisplay::OfficialWithAlias, "Official name (alias)"),
];

/// The phase select's entry for the whole fight and for a hand-typed range.
const ALL_PHASES: &str = "All phases";
const CUSTOM_RANGE: &str = "Custom range";

/// Width of a view filter's caption.
const FILTER_LABEL_W: f32 = 92.0;

/// State of the Save button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Saved {
    Idle,
    Ok,
    Failed,
}

/// State of the Copy button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copied {
    Idle,
    Ok,
}

/// The boolean share options shown as checkboxes.
#[derive(Clone, Copy)]
enum Toggle {
    HeaderTitle,
    HeaderRange,
    HeaderRoster,
    GroupByPhase,
    ShowDamageType,
    ShowTargetPattern,
    ShowDamage,
    ShowUncovered,
    IncludeHiddenSlots,
}

impl Toggle {
    const HEADER: [Toggle; 4] = [
        Toggle::HeaderTitle,
        Toggle::HeaderRange,
        Toggle::HeaderRoster,
        Toggle::GroupByPhase,
    ];
    const FIELDS: [Toggle; 3] = [
        Toggle::ShowDamageType,
        Toggle::ShowTargetPattern,
        Toggle::ShowDamage,
    ];
    const MIT_APPEARANCE: [Toggle; 2] = [Toggle::ShowUncovered, Toggle::IncludeHiddenSlots];

    fn label(self) -> &'static str {
        match self {
            Toggle::HeaderTitle => "Title",
            Toggle::HeaderRange => "Range",
            Toggle::HeaderRoster => "Roster",
            Toggle::GroupByPhase => "Group by phase",
            Toggle::ShowDamageType => "Damage type",
            Toggle::ShowTargetPattern => "Target pattern",
            Toggle::ShowDamage => "Damage",
            Toggle::ShowUncovered => "Mark uncovered hits",
            Toggle::IncludeHiddenSlots => "Include hidden slots",
        }
    }

    fn get(self, o: &ShareOptions) -> bool {
        match self {
            Toggle::HeaderTitle => o.header_title,
            Toggle::HeaderRange => o.header_range,
            Toggle::HeaderRoster => o.header_roster,
            Toggle::GroupByPhase => o.group_by_phase,
            Toggle::ShowDamageType => o.show_damage_type,
            Toggle::ShowTargetPattern => o.show_target_pattern,
            Toggle::ShowDamage => o.show_damage,
            Toggle::ShowUncovered => o.show_uncovered,
            Toggle::IncludeHiddenSlots => o.include_hidden_slots,
        }
    }

    fn option(self, value: bool) -> ShareOption {
        match self {
            Toggle::HeaderTitle => ShareOption::HeaderTitle(value),
            Toggle::HeaderRange => ShareOption::HeaderRange(value),
            Toggle::HeaderRoster => ShareOption::HeaderRoster(value),
            Toggle::GroupByPhase => ShareOption::GroupByPhase(value),
            Toggle::ShowDamageType => ShareOption::ShowDamageType(value),
            Toggle::ShowTargetPattern => ShareOption::ShowTargetPattern(value),
            Toggle::ShowDamage => ShareOption::ShowDamage(value),
            Toggle::ShowUncovered => ShareOption::ShowUncovered(value),
            Toggle::IncludeHiddenSlots => ShareOption::IncludeHiddenSlots(value),
        }
    }
}

const ATTRIBUTIONS: [(ShareAttribution, &str); 4] = [
    (ShareAttribution::Job, "Job"),
    (ShareAttribution::Name, "Name"),
    (ShareAttribution::Both, "Both"),
    (ShareAttribution::None_, "None"),
];

fn set_option(cx: &mut gpui::App, option: ShareOption) {
    AppState::get(cx).update(cx, |s, cx| {
        s.update_share_options(cx, |store| store.set_option(option));
    });
}

fn close(cx: &mut gpui::App) {
    AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
}

pub struct ShareModal {
    slice: ShareSlice,
    /// The slice the From / To `validate` closures read (they are `Fn` and outlive a render).
    slice_cell: Rc<Cell<ShareSlice>>,
    fight_duration_sec: f64,
    copied: Copied,
    saved: Saved,
    /// The phase the range shows (see `phase_choice`).
    phase_select: Entity<SelectField>,
    alias_select: Entity<SelectField>,
    from: Entity<TimecodeField>,
    to: Entity<TimecodeField>,
    preview: Entity<TextareaState>,
    radios: Vec<FocusHandle>,
    _subs: Vec<Subscription>,
}

impl ShareModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (_state, state_sub) = observe_state(cx);
        let timeline = AppState::get(cx).read(cx).timeline();
        // The range starts as the phase the view is focused on, else the whole fight.
        let focused = {
            let app = AppState::get(cx).read(cx);
            let id = app.view().phase_focus.clone();
            timeline
                .as_ref()
                .and_then(|t| t.phases.iter().position(|p| Some(&p.id) == id.as_ref()))
        };
        let slice = timeline.as_ref().map_or(
            ShareSlice {
                from_sec: 0.0,
                to_sec: 0.0,
            },
            |t| match focused {
                Some(n) => pick_phase_slice(&t.phases, n, t.metadata.fight_duration_sec),
                None => whole_fight_slice(t),
            },
        );
        let fight_duration_sec = timeline
            .as_ref()
            .map_or(0.0, |t| t.metadata.fight_duration_sec);
        let slice_cell = Rc::new(Cell::new(slice));

        let from = cx.new(|cx| {
            let cell = slice_cell.clone();
            TimecodeField::new_timecode(slice.from_sec, FieldLook::Form, window, cx)
                .validate(move |n| validate_from(*n, cell.get()))
                .width(RANGE_FIELD_WIDTH)
                .bubble_escape()
        });
        let to = cx.new(|cx| {
            let cell = slice_cell.clone();
            TimecodeField::new_timecode(slice.to_sec, FieldLook::Form, window, cx)
                .validate(move |n| validate_to(*n, cell.get(), fight_duration_sec))
                .width(RANGE_FIELD_WIDTH)
                .bubble_escape()
        });
        let preview = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(false));
        let phase_select = cx.new(|cx| SelectField::new(&[ALL_PHASES], 0, SelectLook::AddRow, cx));
        let alias_labels: Vec<&str> = ALIAS_CHOICES.iter().map(|(_, l)| *l).collect();
        let alias_select = cx.new(|cx| SelectField::new(&alias_labels, 0, SelectLook::AddRow, cx));

        let subs = vec![
            state_sub,
            cx.subscribe_in(
                &phase_select,
                window,
                |this, _, ev: &SelectChanged, window, cx| {
                    let slice = AppState::get(cx).read(cx).timeline().and_then(|t| {
                        match ev.0 {
                            0 => Some(whole_fight_slice(&t)),
                            n if n <= t.phases.len() => {
                                Some(pick_phase_slice(&t.phases, n - 1, this.fight_duration_sec))
                            }
                            // The custom entry is only a label.
                            _ => None,
                        }
                    });
                    if let Some(slice) = slice {
                        this.set_slice(slice, window, cx);
                    }
                },
            ),
            cx.subscribe(&alias_select, |_, _, ev: &SelectChanged, cx| {
                set_option(cx, ShareOption::AliasDisplay(ALIAS_CHOICES[ev.0].0));
            }),
            cx.subscribe_in(
                &from,
                window,
                |this, _, ev: &DraftEvent<f64>, window, cx| {
                    if let DraftEvent::Commit(n) = ev {
                        let next = commit_from(*n, this.slice);
                        this.set_slice(next, window, cx);
                    }
                },
            ),
            cx.subscribe_in(&to, window, |this, _, ev: &DraftEvent<f64>, window, cx| {
                if let DraftEvent::Commit(n) = ev {
                    let next = commit_to(*n, this.slice, this.fight_duration_sec);
                    this.set_slice(next, window, cx);
                }
            }),
        ];
        Self {
            slice,
            slice_cell,
            fight_duration_sec,
            copied: Copied::Idle,
            saved: Saved::Idle,
            phase_select,
            alias_select,
            from,
            to,
            preview,
            radios: ATTRIBUTIONS.iter().map(|_| cx.focus_handle()).collect(),
            _subs: subs,
        }
    }

    /// Sets the slice and pushes it into both fields.
    fn set_slice(&mut self, slice: ShareSlice, window: &mut Window, cx: &mut Context<Self>) {
        self.slice = slice;
        self.slice_cell.set(slice);
        self.from
            .update(cx, |f, cx| f.set_value(slice.from_sec, window, cx));
        self.to
            .update(cx, |f, cx| f.set_value(slice.to_sec, window, cx));
        cx.notify();
    }

    /// The Markdown for the current slice and options.
    fn markdown(&self, cx: &Context<Self>) -> String {
        let app = AppState::get(cx).read(cx);
        let Some(timeline) = app.timeline() else {
            return String::new();
        };
        let input = build_share_input(
            &timeline,
            &app.view().lanes.hidden_slot_ids,
            self.slice,
            app.share_options(),
            app.app_settings().lead_time_threshold_sec,
        );
        render_share_markdown(&input)
    }

    fn copy(&mut self, markdown: String, cx: &mut Context<Self>) {
        write_clipboard(cx, ClipboardItem::new_string(markdown));
        self.copied = Copied::Ok;
        cx.notify();
        self.reset_copied_after(Duration::from_millis(1500), cx);
    }

    /// Saves the Markdown to a file chosen in the save dialog.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let markdown = self.markdown(cx);
        let name = AppState::get(cx)
            .read(cx)
            .timeline()
            .map(|t| sanitize_filename(&t.metadata.name))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "timeline".into());
        let pick = dialogs::save_file(
            window,
            SAVE_DIALOG_TITLE,
            &format!("{name}.md"),
            &MARKDOWN_FILTER,
        );
        cx.spawn(async move |this, cx| {
            // A cancelled dialog changes nothing.
            let Some(path) = pick.await else { return };
            let path: PathBuf = path;
            let write = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, markdown) });
            let saved = match write.await {
                Ok(()) => Saved::Ok,
                Err(e) => {
                    eprintln!("Markdown save failed: {e}");
                    Saved::Failed
                }
            };
            this.update(cx, |this, cx| {
                this.saved = saved;
                cx.notify();
            })
            .ok();
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            this.update(cx, |this, cx| {
                this.saved = Saved::Idle;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reset_copied_after(&self, after: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                this.copied = Copied::Idle;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_attribution(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        set_option(cx, ShareOption::Attribution(ATTRIBUTIONS[idx].0));
        window.focus(&self.radios[idx], cx);
    }
}

/// A section caption: 0.7rem uppercase, tracking 0.05em, weight 600.
fn caption(window: &Window, text: &str) -> impl IntoElement {
    div()
        .flex_none()
        .text_size(theme::rem(0.7))
        .line_height(theme::line_normal(0.7 * theme::REM))
        .font_weight(FontWeight(600.))
        .text_color(rgb_hex(theme::TEXT_CAPTION))
        .child(letter_spaced_upper(
            window,
            text,
            0.05,
            0.7,
            FontWeight(600.),
        ))
}

/// A caption above its content, 0.4rem apart.
fn section(window: &Window, label: &str, content: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(theme::rem(0.4))
        .child(caption(window, label))
        .child(content)
}

/// An option group: a bordered box titled by a legend. The border box starts at the middle of
/// the legend, which cuts the border out behind its text; the content starts below the legend
/// plus the 0.5rem padding.
fn option_group(
    window: &Window,
    title: &str,
    rows: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    let legend_h = f32::from(theme::line_normal(0.7 * theme::REM));
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(theme::rem(0.3))
        .px(px(13.))
        .pt(px(legend_h + theme::REM * 0.5))
        .pb(px(theme::REM * 0.5 + 1.))
        .child(
            div()
                .absolute()
                .top(px(legend_h / 2.))
                .left_0()
                .right_0()
                .bottom_0()
                .rounded(px(theme::RADIUS_MD))
                .border_1()
                .border_color(rgb_hex(theme::BORDER)),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(13.))
                .px(theme::rem(0.3))
                .bg(rgb_hex(theme::BG_PANEL))
                .child(caption(window, title)),
        )
        .children(rows)
}

/// A view filter: its caption and its control side by side.
fn filter_row(window: &Window, label: &str, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::rem(0.5))
        .child(
            div()
                .flex_none()
                .w(px(FILTER_LABEL_W))
                .child(caption(window, label)),
        )
        .child(control)
        .into_any_element()
}

/// A two-option segmented control: `(value, label)` for each of the two states of a flag;
/// `set` stores the flag.
fn flag_toggle(
    id: &'static str,
    options: [(bool, &'static str); 2],
    value: bool,
    set: impl Fn(bool, &mut gpui::App) + 'static,
) -> impl IntoElement {
    Segmented::new(
        id,
        options.map(|(_, label)| label),
        options.iter().position(|(v, _)| *v == value).unwrap_or(0),
    )
    .on_select(move |i, _, cx| set(options[i].0, cx))
}

impl ShareModal {
    fn checkbox(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        on: impl Fn(bool, &mut gpui::App) + 'static,
    ) -> AnyElement {
        Checkbox::new(id)
            .checked(checked)
            .label(label, rgb_hex(theme::TEXT_LABEL), 0.85, 0.4)
            .on_change(move |value, _, cx| on(value, cx))
            .into_any_element()
    }

    fn toggle_row(&self, toggle: Toggle, options: &ShareOptions) -> AnyElement {
        self.checkbox(
            toggle.label(),
            toggle.label(),
            toggle.get(options),
            move |value, cx| {
                set_option(cx, toggle.option(value));
            },
        )
    }

    /// One radio of the Attribution group; the arrow keys move the choice.
    fn radio(&self, idx: usize, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        div()
            .flex_none()
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let n = ATTRIBUTIONS.len();
                let next = match ev.keystroke.key.as_str() {
                    "down" | "right" => (idx + 1) % n,
                    "up" | "left" => (idx + n - 1) % n,
                    _ => return,
                };
                this.select_attribution(next, window, cx);
                cx.stop_propagation();
            }))
            .child(
                Radio::new(("share-attribution", idx))
                    .selected(selected)
                    .label(ATTRIBUTIONS[idx].1, rgb_hex(theme::TEXT_LABEL), 0.85, 0.4)
                    .focus_handle(self.radios[idx].clone())
                    .on_select(move |window, cx| {
                        this.update(cx, |this, cx| this.select_attribution(idx, window, cx));
                    }),
            )
            .into_any_element()
    }

    fn range_block(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, entity: &Entity<TimecodeField>| {
            div()
                .flex()
                .items_center()
                .gap(theme::rem(0.4))
                .text_size(theme::rem(0.85))
                .text_color(rgb_hex(theme::TEXT_LABEL))
                .line_height(theme::line_height(0.0, 0.85))
                .child(label)
                .child(entity.clone())
        };
        div()
            .flex()
            .gap(theme::rem(1.0))
            .child(field("From", &self.from))
            .child(field("To", &self.to))
    }

    fn preview(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.preview.focus_handle(cx).is_focused(window);
        div()
            .id("share-preview")
            .relative()
            .flex_1()
            .min_h(px(200.))
            .w_full()
            .overflow_hidden()
            .rounded(px(theme::RADIUS_MD))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_APP))
            // Horizontal padding of 0.65rem, less the kit editor's own 10px inset.
            .px(px(0.65 * theme::REM - 10.))
            .child(
                Textarea::new(&self.preview)
                    .appearance(false)
                    .bordered(false)
                    .readonly(true)
                    .aria_label("Markdown preview")
                    .size_full()
                    .p_0()
                    .font_family(theme::FONT_MONO)
                    .text_size(theme::rem(0.8))
                    .line_height(gpui::relative(1.4))
                    .text_color(rgb_hex(theme::TEXT_TOGGLE)),
            )
            .when(focused, |d| d.child(focus_ring(theme::RADIUS_MD)))
    }
}

impl Render for ShareModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = AppState::get(cx).read(cx).share_options();
        let phases: Vec<(usize, String)> = AppState::get(cx)
            .read(cx)
            .timeline()
            .map(|t| {
                (0..t.phases.len())
                    .map(|n| (n, phase_pick_label(n, &t.phases)))
                    .collect()
            })
            .unwrap_or_default();

        let phase_index = AppState::get(cx).read(cx).timeline().map_or(0, |t| {
            phase_choice(&t.phases, self.slice, self.fight_duration_sec)
        });
        let markdown = self.markdown(cx);
        let length = markdown_length(&markdown);
        let over = is_over_limit(length);
        if self.preview.read(cx).value().as_ref() != markdown.as_str() {
            let text = markdown.clone();
            self.preview
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }

        // Options column.
        let header_group = option_group(
            window,
            "Header",
            Toggle::HEADER.map(|t| self.toggle_row(t, &options)),
        );
        let fields_group = option_group(
            window,
            "Ability fields",
            Toggle::FIELDS.map(|t| self.toggle_row(t, &options)),
        );
        let radios: Vec<AnyElement> = (0..ATTRIBUTIONS.len())
            .map(|idx| self.radio(idx, options.attribution == ATTRIBUTIONS[idx].0, cx))
            .collect();
        let attribution_group = option_group(window, "Attribution", radios);
        let mut mit_rows: Vec<AnyElement> = Toggle::MIT_APPEARANCE
            .iter()
            .map(|t| self.toggle_row(*t, &options))
            .collect();
        // "Show full mit coverage" is the inverse of the persisted `list_each_mit_once`.
        mit_rows.push(self.checkbox(
            "Show full mit coverage",
            "Show full mit coverage",
            !options.list_each_mit_once,
            |value, cx| set_option(cx, ShareOption::ListEachMitOnce(!value)),
        ));
        let mit_group = option_group(window, "Mitigation appearance", mit_rows);

        // Keep the selects on the document: the phase entries and the chosen names.
        let phase_labels: Vec<String> = std::iter::once(ALL_PHASES.to_string())
            .chain(phases.iter().map(|(_, label)| label.clone()))
            .chain((phase_index == phases.len() + 1).then(|| CUSTOM_RANGE.to_string()))
            .collect();
        self.phase_select
            .update(cx, |s, cx| s.set_options(&phase_labels, phase_index, cx));
        let alias_index = ALIAS_CHOICES
            .iter()
            .position(|(m, _)| *m == options.alias_display)
            .unwrap_or(0);
        self.alias_select
            .update(cx, |s, cx| s.set_selected(alias_index, cx));
        let threshold = AppState::get(cx)
            .read(cx)
            .app_settings()
            .lead_time_threshold_sec;
        let view_group = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.5))
            .when(phases.len() >= 2, |d| {
                d.child(filter_row(window, "Phase", self.phase_select.clone()))
            })
            .child(filter_row(
                window,
                "Mitigation",
                flag_toggle(
                    "share-mitigation",
                    [(false, "All"), (true, "Group only")],
                    options.group_mitigation_only,
                    |v, cx| set_option(cx, ShareOption::GroupMitigationOnly(v)),
                ),
            ))
            .child(filter_row(
                window,
                "Tank busters",
                flag_toggle(
                    "share-busters",
                    [(false, "Shown"), (true, "Hidden")],
                    options.hide_tank_busters,
                    |v, cx| set_option(cx, ShareOption::HideTankBusters(v)),
                ),
            ))
            .child(filter_row(
                window,
                "Hits",
                flag_toggle(
                    "share-hits",
                    [(false, "First"), (true, "All")],
                    options.all_hits,
                    |v, cx| set_option(cx, ShareOption::AllHits(v)),
                ),
            ))
            .child(filter_row(window, "Names", self.alias_select.clone()))
            .child(filter_row(
                window,
                "Lead time",
                flag_toggle(
                    "share-lead",
                    [(true, "Shown"), (false, "Hidden")],
                    options.show_lead_time,
                    |v, cx| set_option(cx, ShareOption::ShowLeadTime(v)),
                ),
            ))
            .when(options.show_lead_time, |d| {
                d.child(
                    div()
                        .text_size(theme::rem(0.72))
                        .line_height(theme::line_height(1.3, 0.72))
                        .text_color(rgb_hex(theme::TEXT_MUTED))
                        .child(format!(
                            "Shown for casts made over {}s before their first hit (Preferences).",
                            format_number(threshold)
                        )),
                )
            });

        let options_column = div()
            .id("share-options")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(310.))
            .min_h_0()
            .pr(px(10.))
            .gap(theme::rem(0.85))
            .child(section(window, "View", view_group))
            .child(section(window, "Range", self.range_block(cx)))
            .child(section(
                window,
                "Options",
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::rem(0.75))
                    .child(header_group)
                    .child(fields_group)
                    .child(attribution_group)
                    .child(mit_group),
            ))
            .overflow_y_scrollbar();

        let preview_column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(theme::rem(0.4))
            .child(caption(window, "Preview"))
            .child(self.preview(window, cx))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::rem(0.75))
                    .line_height(theme::line_height(1.3, 0.75))
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child(
                        "Each cast is listed for the length of its window. A shield that was used up earlier is not marked here; the timeline shows where it ended.",
                    ),
            );

        // The body may shrink inside the panel (88% of the window height); the options column then overflows over
        // the footer.
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .gap(theme::rem(1.25))
            .child(options_column)
            .child(preview_column);

        let copy_label = match self.copied {
            Copied::Ok => "Copied!",
            Copied::Idle => "Copy",
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::rem(1.0))
            .child(
                div()
                    .text_size(theme::rem(0.8))
                    .line_height(theme::line_height(0.0, 0.8))
                    .text_color(rgb_hex(if over {
                        theme::STATUS_ERROR
                    } else {
                        theme::TEXT_MUTED
                    }))
                    .when(over, |d| d.font_weight(FontWeight(600.)))
                    .child(count_label(length)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::rem(0.5))
                    .child(
                        AppButton::new(
                            "share-copy",
                            ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                        )
                        .label(copy_label)
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                let markdown = this.markdown(cx);
                                this.copy(markdown, cx);
                            },
                        )),
                    )
                    .child(
                        AppButton::new(
                            "share-save",
                            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                        )
                        .label(match self.saved {
                            Saved::Idle => "Save as .md",
                            Saved::Ok => "Saved",
                            Saved::Failed => "Save failed",
                        })
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.save(window, cx);
                            },
                        )),
                    )
                    .child(
                        AppButton::new(
                            "share-close-link",
                            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                        )
                        .label("Close")
                        .on_click(|_, _, cx| close(cx)),
                    ),
            );

        Modal::new("share", 900.)
            .max_height_fraction_clipped(0.88)
            .title("Share to Discord")
            .on_close(|_, cx| close(cx))
            .child(body)
            .child(footer)
    }
}
