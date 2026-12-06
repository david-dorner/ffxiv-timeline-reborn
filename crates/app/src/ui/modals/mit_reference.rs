//! The read-only Mitigation Reference modal. The same master-detail
//! frame as the Mitigation Layout modal; the right pane lists every mitigation of the
//! selected job (gated children included) through `MitReferenceDetail`.
//!
//! Entry: `cx.new(|cx| MitReferenceModal::new(window, cx))`. The modal host creates the view
//! when the modal opens and drops it on close, so a re-open always starts at the first job.

use std::rc::Rc;

use ffxiv_timeline_core::{
    data::mit_library::get_mits_for_job, domain::types::Job, logic::jobs_by_role::FIRST_JOB,
};
use gpui::{
    div, prelude::*, px, App, Context, FocusHandle, IntoElement, Render, ScrollHandle, Window,
};

use super::mit_lane_layout::{
    body, focus_first, hint, job_focus_handles, job_nav, rows_header, rows_title, scroll_pane,
    settle, SelectJob,
};
use crate::{
    app::state::AppState,
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, modal_header, Modal},
        panels::mit_reference_detail::MitReferenceDetail,
        theme::{self, rgb_hex},
    },
};

pub struct MitReferenceModal {
    selected: Job,
    job_focus: Vec<FocusHandle>,
    jobs_scroll: ScrollHandle,
    rows_scroll: ScrollHandle,
    focused_first: bool,
    settle_frames: u8,
}

impl MitReferenceModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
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
}

/// One mitigation card.
fn mit_row(mit: ffxiv_timeline_core::domain::types::MitigationType) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(theme::rem(0.55))
        .py(theme::rem(0.4))
        .rounded(px(theme::RADIUS_MD))
        .border_1()
        .border_color(rgb_hex(theme::BORDER))
        .bg(rgb_hex(theme::BG_APP))
        .child(MitReferenceDetail::new(mit))
}

impl Render for MitReferenceModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        focus_first(&mut self.focused_first, self.job_focus.first(), window, cx);
        settle(&mut self.settle_frames, cx, window);

        let close = |cx: &mut App| AppState::get(cx).update(cx, |s, cx| s.close_modal(cx));
        let weak = cx.weak_entity();
        let on_select: SelectJob = Rc::new(move |job, _, cx| {
            weak.update(cx, |this, cx| this.select(job, cx)).ok();
        });
        let nav = job_nav(
            "mit-ref-jobs",
            self.selected,
            &self.job_focus,
            &self.jobs_scroll,
            window,
            on_select,
        );
        let pane = scroll_pane(
            "mit-ref-rows-pane",
            &self.rows_scroll,
            0.0,
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(theme::rem(0.5))
                .child(rows_header(rows_title("mit-ref-rows", self.selected), None))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(theme::rem(0.3))
                        .children(
                            get_mits_for_job(self.selected)
                                .into_iter()
                                .map(|m| mit_row(m.clone())),
                        ),
                ),
        )
        .flex_1()
        .min_w_0();

        Modal::new("mit-reference", 640.0)
            .max_height_fraction_clipped(0.85)
            .on_close(move |_, cx| close(cx))
            .child(modal_header(
                window,
                "mit-ref-close",
                "Mitigation Reference",
                move |_, cx| close(cx),
            ))
            .child(hint(
                "Every mitigation the app models, and the numbers behind it. Read-only.",
            ))
            .child(body(nav, pane))
            .child(form_actions([AppButton::new(
                "mit-ref-done",
                ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
            )
            .label("Close")
            .on_click(move |_, _, cx| close(cx))
            .into_any_element()]))
    }
}
