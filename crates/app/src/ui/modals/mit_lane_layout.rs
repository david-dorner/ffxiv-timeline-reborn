//! The Mitigation Layout modal. A role-grouped job list on the left,
//! the selected job's mitigation rows (reorder + show/hide) on the right.
//!
//! Entry: `cx.new(|cx| MitLaneLayoutModal::new(window, cx))`. The modal host creates the view
//! when the modal opens and drops it on close, so the draft is re-seeded from the saved
//! layout and the selection resets to the first job on every open (Cancel discards edits).
//!
//! The master-detail frame (job list, scroll panes, hint) is shared with the Mitigation
//! Reference modal: the `pub(super)` helpers below build it.

use std::{collections::HashMap, rc::Rc};

use ffxiv_timeline_core::{
    data::mit_library::get_mit_by_id,
    domain::types::{Job, JobOrUnset},
    logic::{
        gauge_sub_lane::gauge_lanes_for_job,
        jobs_by_role::{FIRST_JOB, JOBS_BY_ROLE},
        mit_lane_order::{
            default_layout_entries, is_gauge_entry, layout_entries, non_gated_mits_for_job,
            resolve_job_layout,
        },
    },
    prefs::mit_lane_layout::{MitLaneEntry, MitLaneLayout},
};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, ElementId, FocusHandle, FontWeight,
    IntoElement, Render, ScrollHandle, SharedString, Window,
};

use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        focus::focus_ring,
        icons::{icon, IconName},
        modal::{form_actions, modal_header, Modal},
        scrollbar::classic_scrollbars,
        shared::{JobIcon, MitIcon},
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

/// Height of a row: 2px border + 2 x 0.3rem padding + the 1.6rem buttons. Pinned so
/// the whole-pixel snapping of the layout does not grow every row to 38px.
const ROW_HEIGHT: f32 = 37.2;

/// One entry list per job, the FULL reconciled list (hidden rows included): the
/// job's gauges first, then its non-gated mit types in order.
type Draft = HashMap<Job, Vec<MitLaneEntry>>;

/// The job's gauges (visible), then its non-gated library types in library order,
/// each visible unless the library hides it by default.
fn default_entries(job: Job) -> Vec<MitLaneEntry> {
    default_layout_entries(job)
}

/// How many entries at the top of a job's list are gauges (they cannot be moved).
fn gauge_count(entries: &[MitLaneEntry]) -> usize {
    entries
        .iter()
        .take_while(|e| is_gauge_entry(&e.type_id))
        .count()
}

/// Seeds the draft: every job resolved against the stored layout (an absent job resolves to the
/// library default).
fn seed_draft(layout: &MitLaneLayout) -> Draft {
    let mut draft = Draft::new();
    for group in JOBS_BY_ROLE {
        for &job in group.jobs {
            let base = non_gated_mits_for_job(job);
            let resolved = resolve_job_layout(
                &gauge_lanes_for_job(job),
                &base,
                layout.get(&job).map(Vec::as_slice),
            );
            draft.insert(job, layout_entries(&resolved));
        }
    }
    draft
}

fn is_job_default(job: Job, entries: &[MitLaneEntry]) -> bool {
    entries == default_entries(job).as_slice()
}

/// The sparse stored map: a job equal to the library default drops out.
fn normalize_draft(draft: &Draft) -> MitLaneLayout {
    let mut out = MitLaneLayout::new();
    for group in JOBS_BY_ROLE {
        for &job in group.jobs {
            if let Some(entries) = draft.get(&job) {
                if !is_job_default(job, entries) {
                    out.insert(job, entries.clone());
                }
            }
        }
    }
    out
}

/// Swaps a row with its neighbour; `false` when out of range.
fn swap_rows(entries: &mut [MitLaneEntry], index: usize, dir: isize) -> bool {
    let Some(other) = index.checked_add_signed(dir) else {
        return false;
    };
    if index >= entries.len() || other >= entries.len() {
        return false;
    }
    entries.swap(index, other);
    true
}

/// [`swap_rows`] for a mit row: gauges stay on top, so a mit row never trades places
/// with one.
fn swap_mit_rows(entries: &mut [MitLaneEntry], index: usize, dir: isize) -> bool {
    let first_mit = gauge_count(entries);
    let target = index.checked_add_signed(dir);
    index >= first_mit && target.is_some_and(|t| t >= first_mit) && swap_rows(entries, index, dir)
}

pub struct MitLaneLayoutModal {
    draft: Draft,
    selected: Job,
    job_focus: Vec<FocusHandle>,
    jobs_scroll: ScrollHandle,
    rows_scroll: ScrollHandle,
    focused_first: bool,
    settle_frames: u8,
}

impl MitLaneLayoutModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let layout = AppState::get(cx).read(cx).mit_lane_layout().clone();
        Self {
            draft: seed_draft(&layout),
            selected: FIRST_JOB,
            job_focus: job_focus_handles(cx),
            jobs_scroll: ScrollHandle::new(),
            rows_scroll: ScrollHandle::new(),
            focused_first: false,
            settle_frames: 2,
        }
    }

    fn select(&mut self, job: Job, cx: &mut Context<Self>) {
        self.selected = job;
        cx.notify();
    }

    fn move_row(&mut self, index: usize, dir: isize, cx: &mut Context<Self>) {
        if let Some(entries) = self.draft.get_mut(&self.selected) {
            if swap_mit_rows(entries, index, dir) {
                cx.notify();
            }
        }
    }

    fn entry_hidden(&self, index: usize) -> bool {
        self.draft
            .get(&self.selected)
            .and_then(|entries| entries.get(index))
            .is_some_and(|entry| entry.hidden)
    }

    fn toggle_hidden(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .draft
            .get_mut(&self.selected)
            .and_then(|entries| entries.get_mut(index))
        {
            entry.hidden = !entry.hidden;
            cx.notify();
        }
    }

    fn reset_selected_job(&mut self, cx: &mut Context<Self>) {
        self.draft
            .insert(self.selected, default_entries(self.selected));
        cx.notify();
    }

    /// Resets the draft only; Cancel still discards, Save still commits.
    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.draft = seed_draft(&MitLaneLayout::new());
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let normalized = normalize_draft(&self.draft);
        let state = AppState::get(cx);
        if normalized == *state.read(cx).mit_lane_layout() {
            return;
        }
        state.update(cx, |s, cx| {
            s.update_mit_lane_layout(cx, |store| store.set_all(normalized));
            s.close_modal(cx);
        });
    }

    fn row(
        &self,
        index: usize,
        entry: &MitLaneEntry,
        first_mit: usize,
        last: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let gauge = is_gauge_entry(&entry.type_id);
        let (icon_name, label): (Option<SharedString>, SharedString) = if gauge {
            let lane = gauge_lanes_for_job(self.selected)
                .into_iter()
                .find(|l| l.layout_id == entry.type_id)?;
            (None, format!("Gauge: {}", lane.name).into())
        } else {
            let ty = get_mit_by_id(&entry.type_id)?;
            (Some(ty.name.clone().into()), ty.name.clone().into())
        };
        let hidden = entry.hidden;
        let faded = |d: gpui::Div| d.when(hidden, |d| d.opacity(0.4));
        let eye = AppButton::new(
            ("mit-lane-eye", index),
            ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Regular)),
        )
        .tooltip_live({
            let modal = cx.weak_entity();
            move |cx| {
                let hidden = modal
                    .read_with(cx, |this, _| this.entry_hidden(index))
                    .unwrap_or(false);
                hidden_tooltip(hidden).into()
            }
        })
        .child(eye_glyph(index, hidden))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_hidden(index, cx)));
        let up = AppButton::new(
            ("mit-lane-up", index),
            ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Regular)),
        )
        .label("\u{2191}")
        .disabled(index == first_mit)
        .on_click(cx.listener(move |this, _, _, cx| this.move_row(index, -1, cx)));
        let down = AppButton::new(
            ("mit-lane-down", index),
            ButtonLook::Kind(ButtonKind::IconButton(ButtonSize::Regular)),
        )
        .label("\u{2193}")
        .disabled(last)
        .on_click(cx.listener(move |this, _, _, cx| this.move_row(index, 1, cx)));
        // A gauge row has no icon (its text lines up with the mit names) and no arrows (it
        // cannot be moved).
        let mut row = div()
            .flex()
            .flex_none()
            .h(px(ROW_HEIGHT))
            .items_center()
            .gap(theme::rem(0.5))
            .px(theme::rem(0.45))
            .py(theme::rem(0.3))
            .rounded(px(theme::RADIUS_MD))
            .border_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_APP))
            .child(faded(
                div()
                    .flex_none()
                    .size(px(20.0))
                    .when_some(icon_name, |d, name| {
                        d.child(MitIcon::new(("mit-lane-icon", index), name).size(px(20.0)))
                    }),
            ))
            .child(faded(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .text_size(theme::rem(0.85))
                    .line_height(theme::line_height(0.0, 0.85))
                    .child(label),
            ))
            .child(eye);
        if gauge {
            // Room for the two arrows, so the eye lines up with the mit rows'.
            row = row.child(div().flex_none().w(theme::rem(1.6 * 2.0 + 0.5)));
        } else {
            row = row.child(up).child(down);
        }
        Some(row.into_any_element())
    }
}

/// Tooltip of a row's eye button.
fn hidden_tooltip(hidden: bool) -> &'static str {
    if hidden {
        "Show this row"
    } else {
        "Hide this row"
    }
}

/// One focus handle per job button, in `JOBS_BY_ROLE` order.
pub(super) fn job_focus_handles<V: 'static>(cx: &mut Context<V>) -> Vec<FocusHandle> {
    JOBS_BY_ROLE
        .iter()
        .flat_map(|g| g.jobs.iter())
        .map(|_| cx.focus_handle())
        .collect()
}

/// The eye / eye-slash glyph, drawn 11.6px to fit the content width of the 25.6px button; the
/// colour follows the button (`#ccc`, `#7a7a7a` while the row is hidden, `#e0e0e0` on hover).
fn eye_glyph(index: usize, hidden: bool) -> impl IntoElement {
    let group = SharedString::from(format!("mit-lane-eye-{index}"));
    let rest = if hidden {
        theme::TEXT_EYE_HIDDEN
    } else {
        theme::TEXT_LABEL
    };
    let name = if hidden {
        IconName::EyeOff
    } else {
        IconName::Eye
    };
    div()
        .group(group.clone())
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon(name, px(11.6), rgb_hex(rest))
                .group_hover(group, |s| s.text_color(rgb_hex(theme::TEXT))),
        )
}

/// Whether the content overflows vertically. The scrollbar track is kept out of the content
/// box, so its width is reserved once this is true (the kit scrollbar overlays instead).
pub(super) fn overflows(handle: &ScrollHandle) -> bool {
    f32::from(handle.max_offset().y).abs() > 0.5
}

/// A vertically scrolling column: the scroll area (right padding added by the caller through
/// `pad_right`) plus the classic scrollbar overlay. `id` keys the scroll area.
pub(super) fn scroll_pane(
    id: &'static str,
    handle: &ScrollHandle,
    pad_right: f32,
    content: impl IntoElement,
) -> Div {
    let need = overflows(handle);
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(
            div()
                .id((ElementId::from(id), "scroll"))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(handle)
                .pr(px(
                    pad_right + if need { theme::SCROLLBAR_WIDTH } else { 0.0 }
                ))
                .child(content),
        )
        .when(need, |d| {
            d.child(classic_scrollbars(id, handle, true, false))
        })
}

/// Selecting a job: the callback gets the job.
pub(super) type SelectJob = Rc<dyn Fn(Job, &mut Window, &mut App)>;

/// The job list: role headings with one button per job.
pub(super) fn job_nav(
    id: &'static str,
    selected: Job,
    focus: &[FocusHandle],
    scroll: &ScrollHandle,
    window: &Window,
    on_select: SelectJob,
) -> AnyElement {
    let mut index = 0;
    let groups = JOBS_BY_ROLE.iter().map(|group| {
        let buttons: Vec<AnyElement> = group
            .jobs
            .iter()
            .map(|&job| {
                let i = index;
                index += 1;
                job_button(
                    id,
                    i,
                    job,
                    job == selected,
                    &focus[i],
                    window,
                    on_select.clone(),
                )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.15))
            .child(
                div()
                    .mb(theme::rem(0.1))
                    .text_size(theme::rem(0.7))
                    .line_height(theme::line_height(0.0, 0.7))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb_hex(theme::TEXT_CAPTION))
                    .child(letter_spaced_upper(
                        window,
                        group.role,
                        0.05,
                        0.7,
                        FontWeight::SEMIBOLD,
                    )),
            )
            .children(buttons)
    });
    scroll_pane(
        id,
        scroll,
        f32::from(theme::rem(0.5)),
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::rem(0.6))
            .children(groups),
    )
    .w(theme::rem(8.5))
    .flex_none()
    .border_r_1()
    .border_color(rgb_hex(theme::BORDER))
    .into_any_element()
}

fn job_button(
    id: &'static str,
    index: usize,
    job: Job,
    selected: bool,
    focus: &FocusHandle,
    window: &Window,
    on_select: SelectJob,
) -> AnyElement {
    let focus_visible = focus.is_focused(window) && window.last_input_was_keyboard();
    let (fg, bg, border) = if selected {
        (theme::TEXT, Some(theme::BG_JOB_NAV_SELECTED), theme::ACCENT)
    } else {
        (theme::TEXT_LABEL, None, theme::CLEAR)
    };
    div()
        .id((id, index))
        .track_focus(&focus.clone().tab_stop(true))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::rem(0.4))
        .px(theme::rem(0.4))
        .py(theme::rem(0.25))
        .rounded(px(theme::RADIUS_MD))
        .border_1()
        .border_color(if selected {
            rgb_hex(border)
        } else {
            gpui::transparent_black()
        })
        .when_some(bg, |d, bg| d.bg(rgb_hex(bg)))
        .when(!selected, |d| {
            d.hover(|s| s.bg(rgb_hex(theme::BG_JOB_NAV_HOVER)))
        })
        .text_color(rgb_hex(fg))
        .text_size(theme::rem(0.85))
        .line_height(theme::line_height(0.0, 0.85))
        .cursor_pointer()
        .on_click(move |_, window, cx| on_select(job, window, cx))
        .child(JobIcon::new(("mit-lane-job-icon", index), JobOrUnset::Job(job)).size(px(20.0)))
        .child(job.as_str())
        .when(focus_visible, |d| d.child(focus_ring(theme::RADIUS_MD)))
        .into_any_element()
}

/// The rows title: the job icon and code.
pub(super) fn rows_title(id: &'static str, job: Job) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(theme::rem(0.4))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb_hex(theme::TEXT))
        .text_size(theme::rem(0.9))
        .line_height(theme::line_height(0.0, 0.9))
        .child(
            JobIcon::new((ElementId::from(id), "title-icon"), JobOrUnset::Job(job)).size(px(20.0)),
        )
        .child(job.as_str())
}

/// A muted hint line.
pub(super) fn hint(text: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(rgb_hex(theme::TEXT_MUTED))
        .text_size(theme::rem(0.8))
        .line_height(theme::line_height(0.0, 0.8))
        .child(text)
}

/// The rows header: title on the left, an optional action on the right.
pub(super) fn rows_header(title: impl IntoElement, action: Option<AnyElement>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .child(title)
        .children(action)
}

/// The body: job list + rows pane, filling what the panel's maximum height leaves.
pub(super) fn body(nav: AnyElement, pane: impl IntoElement) -> Div {
    div()
        .flex()
        .gap(theme::rem(1.0))
        .flex_1()
        .min_h_0()
        .child(nav)
        .child(pane)
}

/// Re-render once the scroll handles know their layout, so the track width can be reserved
/// (the first frame has no measurements).
pub(super) fn settle<V: 'static>(frames: &mut u8, cx: &mut Context<V>, window: &mut Window) {
    if *frames > 0 {
        *frames -= 1;
        let this = cx.entity();
        window.defer(cx, move |_, cx| this.update(cx, |_, cx| cx.notify()));
    }
}

/// Focuses the first job button once.
pub(super) fn focus_first(
    done: &mut bool,
    handle: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    if !*done {
        *done = true;
        if let Some(handle) = handle.cloned() {
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
    }
}

impl Render for MitLaneLayoutModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        focus_first(&mut self.focused_first, self.job_focus.first(), window, cx);
        settle(&mut self.settle_frames, cx, window);

        let normalized = normalize_draft(&self.draft);
        let dirty = normalized != *AppState::get(cx).read(cx).mit_lane_layout();
        let all_default = normalized.is_empty();
        let close = |cx: &mut App| AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));

        let weak = cx.weak_entity();
        let on_select: SelectJob = Rc::new(move |job, _, cx| {
            weak.update(cx, |this, cx| this.select(job, cx)).ok();
        });
        let nav = job_nav(
            "mit-lane-jobs",
            self.selected,
            &self.job_focus,
            &self.jobs_scroll,
            window,
            on_select,
        );

        let rows: Vec<MitLaneEntry> = self.draft.get(&self.selected).cloned().unwrap_or_default();
        let last = rows.len().saturating_sub(1);
        let first_mit = gauge_count(&rows);
        let mut gauge_elements: Vec<AnyElement> = Vec::new();
        let mut row_elements: Vec<AnyElement> = Vec::new();
        for (i, entry) in rows.iter().enumerate() {
            if let Some(element) = self.row(i, entry, first_mit, i == last, cx) {
                if i < first_mit {
                    gauge_elements.push(element);
                } else {
                    row_elements.push(element);
                }
            }
        }
        let job_is_default = is_job_default(self.selected, &rows);
        let reset = AppButton::new(
            "mit-lane-reset",
            ButtonLook::Kind(ButtonKind::Link(ButtonSize::Compact)),
        )
        .label("Reset")
        .on_click(cx.listener(move |this, _, _, cx| {
            if !job_is_default {
                this.reset_selected_job(cx);
            }
        }))
        .into_any_element();
        let pane = scroll_pane(
            "mit-lane-rows-pane",
            &self.rows_scroll,
            0.0,
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(theme::rem(0.5))
                .child(rows_header(
                    rows_title("mit-lane-rows", self.selected),
                    Some(reset),
                ))
                .when(!gauge_elements.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .gap(theme::rem(0.25))
                            .children(gauge_elements),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(theme::rem(0.25))
                        .children(row_elements),
                ),
        )
        .flex_1()
        .min_w_0();

        Modal::new("mit-lane-layout", 640.0)
            .max_height_fraction_clipped(0.85)
            .on_close(move |_, cx| close(cx))
            .child(modal_header(window, "mit-lane-close", "Mitigation Layout", move |_, cx| {
                close(cx)
            }))
            .child(hint(
                "Reorder or hide each job's mitigation rows on the timeline canvas. Hidden rows still mitigate; the Simple view is unaffected. Gauges always stay at the top of a lane.",
            ))
            .child(body(nav, pane))
            .child(form_actions(
                [
                    div()
                        .mr_auto()
                        .child(
                            AppButton::new(
                                "mit-lane-reset-all",
                                ButtonLook::Kind(ButtonKind::Link(ButtonSize::Regular)),
                            )
                            .label("Reset all jobs")
                            .tooltip("Restore every job to the default order, all rows visible")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !all_default {
                                    this.reset_all(cx);
                                }
                            })),
                        )
                        .into_any_element(),
                    AppButton::new("mit-lane-cancel", ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)))
                        .label("Cancel")
                        .on_click(move |_, _, cx| close(cx))
                        .into_any_element(),
                    AppButton::new("mit-lane-save", ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)))
                        .label("Save")
                        .disabled(!dirty)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        .into_any_element(),
                ],
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, hidden: bool) -> MitLaneEntry {
        MitLaneEntry {
            type_id: id.to_string(),
            hidden,
        }
    }

    #[test]
    fn untouched_draft_is_the_library_default_and_normalises_to_nothing() {
        let draft = seed_draft(&MitLaneLayout::new());
        assert_eq!(draft.len(), 21);
        assert!(normalize_draft(&draft).is_empty());
        assert!(is_job_default(Job::PLD, &draft[&Job::PLD]));
    }

    #[test]
    fn a_changed_job_stays_in_the_sparse_map_and_a_restored_one_drops_out() {
        let mut draft = seed_draft(&MitLaneLayout::new());
        let rows = draft.get_mut(&Job::PLD).expect("PLD seeded");
        assert!(rows.len() >= 2);
        rows[0].hidden = true;
        let normalized = normalize_draft(&draft);
        assert_eq!(normalized.len(), 1);
        assert!(normalized[&Job::PLD][0].hidden);
        draft.insert(Job::PLD, default_entries(Job::PLD));
        assert!(normalize_draft(&draft).is_empty());
    }

    #[test]
    fn stored_order_is_kept_and_unknown_ids_are_dropped() {
        let defaults = default_entries(Job::PLD);
        let mut layout = MitLaneLayout::new();
        layout.insert(
            Job::PLD,
            vec![
                entry("gone.mit", false),
                MitLaneEntry {
                    type_id: defaults[1].type_id.clone(),
                    hidden: true,
                },
                entry(&defaults[0].type_id, false),
            ],
        );
        let draft = seed_draft(&layout);
        let rows = &draft[&Job::PLD];
        assert_eq!(rows.len(), defaults.len());
        let at = |id: &str| rows.iter().position(|r| r.type_id == id).unwrap();
        assert!(at(&defaults[1].type_id) < at(&defaults[0].type_id));
        assert!(rows[at(&defaults[1].type_id)].hidden);
    }

    #[test]
    fn swap_rows_stays_inside_the_list() {
        let mut rows = vec![entry("a", false), entry("b", false), entry("c", false)];
        assert!(!swap_rows(&mut rows, 0, -1));
        assert!(!swap_rows(&mut rows, 2, 1));
        assert!(swap_rows(&mut rows, 0, 1));
        assert_eq!(rows[0].type_id, "b");
        assert_eq!(rows[1].type_id, "a");
        assert!(swap_rows(&mut rows, 2, -1));
        assert_eq!(rows[1].type_id, "c");
        assert!(!swap_rows(&mut rows, 3, -1));
    }

    #[test]
    fn a_job_with_gauges_seeds_them_on_top_and_a_hidden_gauge_is_stored() {
        let mut draft = seed_draft(&MitLaneLayout::new());
        let rows = draft.get_mut(&Job::SCH).expect("SCH seeded");
        assert_eq!(gauge_count(rows), 2);
        assert_eq!(rows[0].type_id, "gauge:sch.aetherflow");
        assert!(normalize_draft(&draft).is_empty());
        draft.get_mut(&Job::SCH).expect("SCH seeded")[0].hidden = true;
        let normalized = normalize_draft(&draft);
        assert_eq!(normalized.len(), 1);
        assert!(normalized[&Job::SCH][0].hidden);
        // A job without gauges has none.
        assert_eq!(gauge_count(&draft[&Job::PLD]), 0);
    }

    #[test]
    fn a_layout_stored_before_gauges_existed_opens_with_the_gauges_on_top() {
        let defaults = default_entries(Job::SCH);
        let first_mit = &defaults[2];
        let mut layout = MitLaneLayout::new();
        layout.insert(Job::SCH, vec![entry(&first_mit.type_id, true)]);
        let rows = &seed_draft(&layout)[&Job::SCH];
        assert_eq!(gauge_count(rows), 2);
        assert!(!rows[0].hidden && rows[1].hidden);
        assert_eq!(rows[2].type_id, first_mit.type_id);
        assert!(rows[2].hidden);
    }

    #[test]
    fn a_mit_row_cannot_move_into_the_gauges() {
        let mut rows = vec![
            entry("gauge:a", false),
            entry("gauge:b", false),
            entry("x", false),
            entry("y", false),
        ];
        assert!(!swap_mit_rows(&mut rows, 2, -1));
        assert!(!swap_mit_rows(&mut rows, 0, 1));
        assert!(!swap_mit_rows(&mut rows, 1, 1));
        assert!(swap_mit_rows(&mut rows, 2, 1));
        assert_eq!(rows[2].type_id, "y");
        assert_eq!(rows[0].type_id, "gauge:a");
        assert_eq!(rows[1].type_id, "gauge:b");
    }
}
