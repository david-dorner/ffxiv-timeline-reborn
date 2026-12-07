//! The Update Notice ("Update available").
//!
//! Entry: `cx.new(|cx| UpdateNoticeModal::new(window, cx))`. The modal host (`app/root.rs`)
//! creates it while `AppState::update_notice().is_open` and drops it when that closes.
//!
//! Every dismissal (Later, Escape, a press on the backdrop) is a decline, remembered per
//! version through `AppState::decline_update_version`, so each release interrupts at most once;
//! the update then stays reachable as the menu-bar "Update available" button (the Deferred
//! Update). No dismissal while an install runs.
//!
//! "Install and restart" (`app::update_install`) downloads the installer with a progress bar
//! in the Notice, checks its signature, saves, starts the installer and quits; a failure shows
//! its reason in the Notice and enables the buttons again. A copy that is not the installed one
//! cannot be updated that way: there the button opens the release page in the browser and then
//! counts as a dismissal (the update stays deferred). Off Windows that button says so ("Open
//! release page"); on Linux only a self-replacing AppImage installs from the Notice.

use gpui::{div, prelude::*, px, relative, Context, IntoElement, Render, Subscription, Window};
use gpui_component::scroll::ScrollableElement as _;

use ffxiv_timeline_core::logic::{
    modal_state::UpdateStatus, update_check::LATEST_RELEASE_PAGE_URL,
    update_install::DownloadProgress,
};

use crate::{
    app::{state::AppState, update_install},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        modal::{form_actions, Modal},
        shared::observe_state,
        theme::{self, rgb_hex},
    },
};

pub struct UpdateNoticeModal {
    _state: Subscription,
}

impl UpdateNoticeModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (_, sub) = observe_state(cx);
        Self { _state: sub }
    }
}

/// Remembers the pending version as declined and closes the Notice, unless an install is
/// running.
fn dismiss(cx: &mut gpui::App) {
    AppState::get(cx).update(cx, |s, cx| {
        let notice = s.update_notice();
        if notice.status == UpdateStatus::Downloading {
            return;
        }
        if let Some(pending) = notice.pending.clone() {
            s.decline_update_version(&pending.version, cx);
        }
        s.close_update_notice(cx);
    });
}

/// "Install and restart": see the module docs.
fn install(cx: &mut gpui::App) {
    let downloading =
        AppState::get(cx).read(cx).update_notice().status == UpdateStatus::Downloading;
    if downloading {
        return;
    }
    if update_install::can_self_update() {
        update_install::start(cx);
    } else {
        cx.open_url(LATEST_RELEASE_PAGE_URL);
        dismiss(cx);
    }
}

/// The download progress: a caption and a thin bar (the bar stays empty while the size is
/// unknown).
fn progress_block(progress: Option<DownloadProgress>) -> impl IntoElement {
    let caption = progress.map_or_else(|| "Starting\u{2026}".to_string(), |p| p.caption());
    let fraction = progress.and_then(|p| p.fraction()).unwrap_or(0.0);
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(theme::rem(0.35))
        .child(
            div()
                .text_size(theme::rem(0.75))
                .line_height(theme::line_height(0.0, 0.75))
                .text_color(rgb_hex(theme::TEXT_CAPTION))
                .child(caption),
        )
        .child(
            div()
                .id("update-notice-progress")
                .h(px(6.))
                .w_full()
                .overflow_hidden()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(rgb_hex(theme::BORDER))
                .bg(rgb_hex(theme::BG_APP))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .bg(rgb_hex(theme::ACCENT)),
                ),
        )
}

impl Render for UpdateNoticeModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (pending, status, progress, error) = {
            let notice = AppState::get(cx).read(cx).update_notice();
            (
                notice.pending.clone(),
                notice.status,
                notice.progress,
                notice.error.clone(),
            )
        };
        // Nothing to show without a pending update.
        let Some(pending) = pending else {
            return div().into_any_element();
        };
        let downloading = status == UpdateStatus::Downloading;
        let viewport = window.viewport_size();

        Modal::new("update-notice", 440.)
            .title("Update available")
            .on_close(|_, cx| dismiss(cx))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::rem(0.85))
                    .line_height(theme::line_height(0.0, 0.85))
                    .text_color(rgb_hex(theme::TEXT_CAPTION))
                    .child(format!("Version {} is ready to install.", pending.version)),
            )
            .when(!pending.body.is_empty(), |d| {
                // The release notes: plain text, line breaks kept, scrolls past 40% of the window height.
                d.child(
                    div()
                        .id("update-notice-notes")
                        .flex_none()
                        .max_h(viewport.height * 0.4)
                        .overflow_y_scrollbar()
                        .rounded(px(theme::RADIUS_MD))
                        .border_1()
                        .border_color(rgb_hex(theme::BORDER))
                        .bg(rgb_hex(theme::BG_APP))
                        .px(theme::rem(0.75))
                        .py(theme::rem(0.6))
                        .text_size(theme::rem(0.85))
                        .line_height(gpui::relative(1.45))
                        .text_color(rgb_hex(theme::TEXT_LABEL))
                        .child(pending.body.clone()),
                )
            })
            .when(downloading, |d| d.child(progress_block(progress)))
            .when(status == UpdateStatus::Error, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(theme::rem(0.75))
                        .line_height(theme::line_height(0.0, 0.75))
                        .text_color(rgb_hex(theme::DANGER_TEXT))
                        .child(error.unwrap_or_default()),
                )
            })
            .child(form_actions([
                AppButton::new(
                    "update-later",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Regular)),
                )
                .label("Later")
                .disabled(downloading)
                .on_click(|_, _, cx| dismiss(cx))
                .into_any_element(),
                AppButton::new(
                    "update-install",
                    ButtonLook::Kind(ButtonKind::Primary(ButtonSize::Regular)),
                )
                .label(if downloading {
                    "Downloading\u{2026}"
                } else if !cfg!(windows) && !update_install::can_self_update() {
                    "Open release page"
                } else {
                    "Install and restart"
                })
                .disabled(downloading)
                .on_click(|_, _, cx| install(cx))
                .into_any_element(),
            ]))
            .into_any_element()
    }
}
