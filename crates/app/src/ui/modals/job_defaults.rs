//! The Job HP Defaults modal, one HP input per job grouped by role, plus a Mind input for each
//! healer job and a Strength input for each tank job.
//!
//! Entry: `cx.new(|cx| JobDefaultsModal::new(window, cx))`. The modal host creates the
//! view when the modal opens and drops it on close, so the draft is re-seeded from the
//! saved defaults on every open (Cancel discards this session's edits).

use ffxiv_timeline_core::{
    domain::{
        barrier_size::MIND_DEFAULT,
        job_hp::{job_has_mind, job_has_strength, JobHpDefaults, SLOT_HP_MAX, SLOT_HP_MIN},
        types::{Job, JobOrUnset},
    },
    logic::{
        jobs_by_role::{JobGroup, JOBS_BY_ROLE},
        parse_number::parse_numeric_input,
        roster_panel::{mind_in_range, strength_in_range},
    },
    util::{format_number, trim_whitespace},
};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, Focusable as _, FontWeight, IntoElement,
    Render, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};

use super::form_input::{input_state, plain_input, JOB_DEFAULTS_INPUT};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, modal_header, Modal},
        shared::JobIcon,
        snap::snap_stack,
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

/// The exact height of one row: a 0.85rem input (18px line) with 0.3rem padding and a border.
const ROW_HEIGHT: f32 = 29.6;

/// Width of the Mind and Strength inputs (and of their column captions): `20,000` plus the
/// input padding, and wide enough for the `Strength` caption.
const MIND_INPUT_REM: f32 = 4.6;

/// One row's draft text, in `JOBS_BY_ROLE` order. `mind` is only read for healer jobs and
/// `strength` for tank jobs.
struct DraftRow {
    job: Job,
    hp: String,
    mind: String,
    strength: String,
}

type Draft<'a> = &'a [DraftRow];

/// Invalid only when non-blank and unparseable or out of range; blank clears the default.
fn field_invalid(raw: &str) -> bool {
    number_invalid(raw, |n| (SLOT_HP_MIN..=SLOT_HP_MAX).contains(&n))
}

/// The Mind field takes the roster Mind field's bounds; blank reverts to the stock Mind.
fn mind_field_invalid(raw: &str) -> bool {
    number_invalid(raw, mind_in_range)
}

/// The Strength field takes the roster Strength field's bounds; blank means no Strength.
fn strength_field_invalid(raw: &str) -> bool {
    number_invalid(raw, strength_in_range)
}

fn number_invalid(raw: &str, in_range: impl Fn(f64) -> bool) -> bool {
    if trim_whitespace(raw).is_empty() {
        return false;
    }
    parse_numeric_input(raw).is_none_or(|n| !in_range(n))
}

fn row_invalid(row: &DraftRow) -> bool {
    field_invalid(&row.hp)
        || (job_has_mind(row.job) && mind_field_invalid(&row.mind))
        || (job_has_strength(row.job) && strength_field_invalid(&row.strength))
}

/// The draft as the sparse config: blanks drop out, the rest parse (the store clamps again
/// at its boundary). Assumes no invalid fields.
fn normalize_draft(draft: Draft) -> JobHpDefaults {
    let parsed = |raw: &str| {
        (!trim_whitespace(raw).is_empty())
            .then(|| parse_numeric_input(raw))
            .flatten()
    };
    let mut out = JobHpDefaults::new();
    for row in draft {
        if let Some(hp) = parsed(&row.hp) {
            out.hp.insert(row.job, hp);
        }
        if job_has_mind(row.job) {
            if let Some(mind) = parsed(&row.mind) {
                out.mind.insert(row.job, mind);
            }
        }
        if job_has_strength(row.job) {
            if let Some(strength) = parsed(&row.strength) {
                out.strength.insert(row.job, strength);
            }
        }
    }
    out
}

fn draft_dirty(draft: Draft, defaults: &JobHpDefaults) -> bool {
    !draft.iter().any(row_invalid) && normalize_draft(draft) != *defaults
}

/// The inputs of one job: HP, Mind for a healer, Strength for a tank.
struct RowInputs {
    job: Job,
    hp: Entity<InputState>,
    mind: Option<Entity<InputState>>,
    strength: Option<Entity<InputState>>,
}

pub struct JobDefaultsModal {
    inputs: Vec<RowInputs>,
    focused_first: bool,
    _subs: Vec<Subscription>,
}

impl JobDefaultsModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let defaults = AppState::get(cx).read(cx).job_hp_defaults().clone();
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        let mut make =
            |text: String, placeholder: String, window: &mut Window, cx: &mut Context<Self>| {
                let state = input_state(text, placeholder, window, cx);
                subs.push(cx.subscribe(&state, |_, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }));
                state
            };
        for group in JOBS_BY_ROLE {
            for &job in group.jobs {
                let text = defaults
                    .hp
                    .get(&job)
                    .map_or(String::new(), |v| format_number(*v));
                let hp = make(text, "\u{2014}".to_string(), window, cx);
                let mind = job_has_mind(job).then(|| {
                    let text = defaults
                        .mind
                        .get(&job)
                        .map_or(String::new(), |v| format_number(*v));
                    make(text, format_number(MIND_DEFAULT), window, cx)
                });
                let strength = job_has_strength(job).then(|| {
                    let text = defaults
                        .strength
                        .get(&job)
                        .map_or(String::new(), |v| format_number(*v));
                    make(text, "\u{2014}".to_string(), window, cx)
                });
                inputs.push(RowInputs {
                    job,
                    hp,
                    mind,
                    strength,
                });
            }
        }
        Self {
            inputs,
            focused_first: false,
            _subs: subs,
        }
    }

    fn draft(&self, cx: &gpui::App) -> Vec<DraftRow> {
        self.inputs
            .iter()
            .map(|row| DraftRow {
                job: row.job,
                hp: row.hp.read(cx).value().to_string(),
                mind: row
                    .mind
                    .as_ref()
                    .map_or(String::new(), |m| m.read(cx).value().to_string()),
                strength: row
                    .strength
                    .as_ref()
                    .map_or(String::new(), |m| m.read(cx).value().to_string()),
            })
            .collect()
    }

    /// Saves the defaults and, with `also_apply`, re-seeds the roster's default-derived slots;
    /// closes the modal.
    fn commit(&mut self, also_apply: bool, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        let state = AppState::get(cx);
        if !draft_dirty(&draft, state.read(cx).job_hp_defaults()) {
            return;
        }
        let map = normalize_draft(&draft);
        state.update(cx, |s, cx| {
            s.update_job_hp_defaults(cx, |store| store.set_all(&map));
            if also_apply {
                s.edit(cx, |store, ctx| {
                    store.apply_job_defaults_to_roster(ctx.job_hp_defaults)
                });
            }
            s.close_modal(cx);
        });
    }

    fn row(
        &self,
        job: Job,
        index: usize,
        height: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(inputs) = self.inputs.iter().find(|row| row.job == job) else {
            return div().into_any_element();
        };
        let state = &inputs.hp;
        let invalid = field_invalid(&state.read(cx).value());
        let focus = state.focus_handle(cx);
        let extra_focus: Vec<_> = [&inputs.mind, &inputs.strength]
            .into_iter()
            .flatten()
            .map(|input| input.focus_handle(cx))
            .collect();
        div()
            .id(("job-defaults-row", index))
            .flex()
            .items_center()
            .gap(theme::rem(0.4))
            .on_click(move |_, window, cx| {
                // A click inside the Mind or Strength field keeps the focus it just took.
                if extra_focus.iter().any(|f| f.is_focused(window)) {
                    return;
                }
                window.focus(&focus, cx)
            })
            .child(JobIcon::new(("job-defaults-icon", index), JobOrUnset::Job(job)).size(px(22.0)))
            .child(
                div()
                    .flex_none()
                    .w(theme::rem(2.5))
                    .text_size(theme::rem(0.8))
                    .line_height(theme::line_height(0.0, 0.8))
                    .text_color(rgb_hex(theme::TEXT_LABEL))
                    .child(job.as_str()),
            )
            .child(
                plain_input(
                    ("job-defaults-input", index),
                    state,
                    JOB_DEFAULTS_INPUT,
                    invalid,
                    window,
                    cx,
                )
                .flex_1()
                .min_w_0()
                .h(px(height)),
            )
            .children(inputs.mind.as_ref().map(|mind| {
                let invalid = mind_field_invalid(&mind.read(cx).value());
                plain_input(
                    ("job-defaults-mind-input", index),
                    mind,
                    JOB_DEFAULTS_INPUT,
                    invalid,
                    window,
                    cx,
                )
                .flex_none()
                .w(theme::rem(MIND_INPUT_REM))
                .h(px(height))
            }))
            .children(inputs.strength.as_ref().map(|strength| {
                let invalid = strength_field_invalid(&strength.read(cx).value());
                plain_input(
                    ("job-defaults-strength-input", index),
                    strength,
                    JOB_DEFAULTS_INPUT,
                    invalid,
                    window,
                    cx,
                )
                .flex_none()
                .w(theme::rem(MIND_INPUT_REM))
                .h(px(height))
            }))
            .into_any_element()
    }

    fn group(
        &self,
        group: &JobGroup,
        first_index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Each row is 29.59px (a 0.85rem input with 0.3rem padding and a border) under a
        // 0.25rem gap; whole-pixel rows would drift (see `snap`).
        let rows = snap_stack(&vec![ROW_HEIGHT; group.jobs.len()], 0.25 * theme::REM);
        let two_columns = group
            .jobs
            .iter()
            .any(|j| job_has_mind(*j) || job_has_strength(*j));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(theme::rem(0.3))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::rem(0.4))
                    .when(two_columns, |d| {
                        // The role over the icon and tag, HP over the first field.
                        d.child(
                            div()
                                .flex_none()
                                .w(px(22.0) + theme::rem(0.4) + theme::rem(2.5))
                                .child(role_label(window, group.role)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_center()
                                .child(role_label(window, "HP")),
                        )
                    })
                    .when(!two_columns, |d| {
                        d.child(div().flex_1().child(role_label(window, group.role)))
                    })
                    .when(group.jobs.iter().any(|j| job_has_mind(*j)), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .w(theme::rem(MIND_INPUT_REM))
                                .text_center()
                                .child(role_label(window, "Mind")),
                        )
                    })
                    .when(group.jobs.iter().any(|j| job_has_strength(*j)), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .w(theme::rem(MIND_INPUT_REM))
                                .text_center()
                                .child(role_label(window, "Strength")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(group.jobs.iter().zip(rows).enumerate().map(
                        |(i, (job, snapped))| {
                            div().mt(px(snapped.gap_before)).child(self.row(
                                *job,
                                first_index + i,
                                snapped.height,
                                window,
                                cx,
                            ))
                        },
                    )),
            )
            .into_any_element()
    }
}

/// A role caption: 0.7rem semibold, uppercase, letter spacing 0.05em.
fn role_label(window: &Window, role: &str) -> impl IntoElement {
    div()
        .text_size(theme::rem(0.7))
        .line_height(theme::line_height(0.0, 0.7))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb_hex(theme::TEXT_CAPTION))
        .child(letter_spaced_upper(
            window,
            role,
            0.05,
            0.7,
            FontWeight::SEMIBOLD,
        ))
}

fn note(size: f32, text: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .text_size(theme::rem(size))
        .line_height(theme::line_height(0.0, size))
        .text_color(rgb_hex(theme::TEXT_MUTED))
        .child(text)
}

impl Render for JobDefaultsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_first {
            self.focused_first = true;
            if let Some(first) = self.inputs.first() {
                let handle = first.hp.focus_handle(cx);
                window.defer(cx, move |window, cx| window.focus(&handle, cx));
            }
        }

        let dirty = draft_dirty(
            &self.draft(cx),
            AppState::get(cx).read(cx).job_hp_defaults(),
        );
        let close = |cx: &mut gpui::App| AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));

        // The 2-column grid: groups pair up (Tanks | Healers, ...), a lone last group
        // leaves its partner cell empty.
        let mut index = 0;
        let cells: Vec<AnyElement> = JOBS_BY_ROLE
            .iter()
            .map(|group| {
                let cell = self.group(group, index, window, cx);
                index += group.jobs.len();
                cell
            })
            .collect();
        let mut rows = Vec::new();
        let mut cells = cells.into_iter();
        while let Some(left) = cells.next() {
            let right = cells
                .next()
                .unwrap_or_else(|| div().flex_1().min_w_0().into_any_element());
            rows.push(
                div()
                    .flex()
                    .gap(theme::rem(1.25))
                    .child(left)
                    .child(right)
                    .into_any_element(),
            );
        }

        Modal::new("job-defaults", 560.0)
            .max_height_fraction(0.85)
            .on_close(move |_, cx| close(cx))
            .child(modal_header(window, "job-defaults-close", "Job HP Defaults", move |_, cx| {
                close(cx)
            }))
            .child(note(
                0.8,
                "Newly assigned slots adopt these values. Leave a field blank to use the baseline (100k HP, 6,490 Mind, no Strength).",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(theme::rem(0.75))
                    .children(rows),
            )
            .child(note(
                0.75,
                "Updates roster slots still on their default; hand-tuned values and empty slots are left alone.",
            ))
            .child(form_actions(
                [
                    AppButton::new(
                        "job-defaults-cancel",
                        ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                    )
                    .label("Cancel")
                    .on_click(move |_, _, cx| close(cx))
                    .into_any_element(),
                    AppButton::new(
                        "job-defaults-save",
                        ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                    )
                    .label("Save")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, _, cx| this.commit(false, cx)))
                    .into_any_element(),
                    AppButton::new(
                        "job-defaults-save-apply",
                        ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                    )
                    .label("Save & Apply")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, _, cx| this.commit(true, cx)))
                    .into_any_element(),
                ],
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(entries: &[(Job, &str)]) -> Vec<DraftRow> {
        entries
            .iter()
            .map(|(job, hp)| DraftRow {
                job: *job,
                hp: hp.to_string(),
                mind: String::new(),
                strength: String::new(),
            })
            .collect()
    }

    fn healer(job: Job, hp: &str, mind: &str) -> DraftRow {
        DraftRow {
            job,
            hp: hp.to_string(),
            mind: mind.to_string(),
            strength: String::new(),
        }
    }

    fn tank(job: Job, hp: &str, strength: &str) -> DraftRow {
        DraftRow {
            job,
            hp: hp.to_string(),
            mind: String::new(),
            strength: strength.to_string(),
        }
    }

    #[test]
    fn blank_is_valid_and_out_of_range_or_garbage_is_not() {
        assert!(!field_invalid(""));
        assert!(!field_invalid("   "));
        assert!(!field_invalid("55,000"));
        assert!(!field_invalid("300k"));
        assert!(!field_invalid("1000"));
        assert!(!field_invalid("999000"));
        assert!(field_invalid("999"));
        assert!(field_invalid("1,000,000"));
        assert!(field_invalid("abc"));
    }

    #[test]
    fn mind_takes_the_roster_mind_bounds() {
        assert!(!mind_field_invalid(""));
        assert!(!mind_field_invalid("  "));
        assert!(!mind_field_invalid("6,490"));
        assert!(!mind_field_invalid("100"));
        assert!(!mind_field_invalid("20000"));
        assert!(!mind_field_invalid("7k"));
        assert!(mind_field_invalid("99"));
        assert!(mind_field_invalid("20,001"));
        assert!(mind_field_invalid("abc"));
    }

    #[test]
    fn normalize_drops_blanks_and_parses_the_rest() {
        let d = draft(&[(Job::PLD, "55,000"), (Job::WAR, ""), (Job::DRK, " 90k ")]);
        let map = normalize_draft(&d);
        assert_eq!(map.hp.len(), 2);
        assert_eq!(map.hp[&Job::PLD], 55_000.0);
        assert_eq!(map.hp[&Job::DRK], 90_000.0);
        assert!(map.mind.is_empty());
    }

    #[test]
    fn normalize_reads_mind_for_healers_only() {
        let mut tank = healer(Job::WAR, "", "7000");
        tank.mind = "7000".to_string();
        let d = vec![
            healer(Job::WHM, "110,000", "7,100"),
            healer(Job::SCH, "", ""),
            tank,
        ];
        let map = normalize_draft(&d);
        assert_eq!(map.hp.len(), 1);
        assert_eq!(map.mind.len(), 1);
        assert_eq!(map.mind[&Job::WHM], 7_100.0);
    }

    #[test]
    fn dirty_needs_a_change_and_no_invalid_field() {
        let mut defaults = JobHpDefaults::new();
        defaults.hp.insert(Job::PLD, 55_000.0);
        assert!(!draft_dirty(
            &draft(&[(Job::PLD, "55000"), (Job::WAR, "")]),
            &defaults
        ));
        assert!(!draft_dirty(&draft(&[(Job::PLD, "55,000")]), &defaults));
        assert!(draft_dirty(&draft(&[(Job::PLD, "56000")]), &defaults));
        assert!(draft_dirty(&draft(&[(Job::PLD, "")]), &defaults));
        assert!(!draft_dirty(
            &draft(&[(Job::PLD, "56000"), (Job::WAR, "5")]),
            &defaults
        ));
    }

    #[test]
    fn a_mind_change_makes_the_draft_dirty_and_a_bad_mind_blocks_it() {
        let mut defaults = JobHpDefaults::new();
        defaults.mind.insert(Job::WHM, 7_000.0);
        assert!(!draft_dirty(&[healer(Job::WHM, "", "7000")], &defaults));
        assert!(draft_dirty(&[healer(Job::WHM, "", "7100")], &defaults));
        assert!(draft_dirty(&[healer(Job::WHM, "", "")], &defaults));
        assert!(!draft_dirty(&[healer(Job::WHM, "", "99999")], &defaults));
        // A bad Mind blocks a good HP change on the same row.
        assert!(!draft_dirty(&[healer(Job::WHM, "100000", "5")], &defaults));
    }

    #[test]
    fn strength_takes_the_roster_strength_bounds() {
        assert!(!strength_field_invalid(""));
        assert!(!strength_field_invalid("  "));
        assert!(!strength_field_invalid("6,127"));
        assert!(!strength_field_invalid("100"));
        assert!(!strength_field_invalid("20000"));
        assert!(strength_field_invalid("99"));
        assert!(strength_field_invalid("20,001"));
        assert!(strength_field_invalid("abc"));
    }

    #[test]
    fn normalize_reads_strength_for_tanks_only() {
        let mut healer_row = healer(Job::WHM, "", "");
        healer_row.strength = "6000".to_string();
        let d = vec![
            tank(Job::WAR, "", "6,127"),
            tank(Job::PLD, "", ""),
            healer_row,
        ];
        let map = normalize_draft(&d);
        assert_eq!(map.strength.len(), 1);
        assert_eq!(map.strength[&Job::WAR], 6_127.0);
    }

    #[test]
    fn a_strength_change_makes_the_draft_dirty_and_a_bad_strength_blocks_it() {
        let mut defaults = JobHpDefaults::new();
        defaults.strength.insert(Job::WAR, 6_000.0);
        assert!(!draft_dirty(&[tank(Job::WAR, "", "6000")], &defaults));
        assert!(draft_dirty(&[tank(Job::WAR, "", "6127")], &defaults));
        assert!(draft_dirty(&[tank(Job::WAR, "", "")], &defaults));
        assert!(!draft_dirty(&[tank(Job::WAR, "", "5")], &defaults));
        // A bad Strength blocks a good HP change on the same row.
        assert!(!draft_dirty(&[tank(Job::WAR, "100000", "5")], &defaults));
    }
}
