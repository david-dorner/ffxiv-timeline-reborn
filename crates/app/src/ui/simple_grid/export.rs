//! The Simple toolbar's image export: copies or saves what the grid shows as a PNG.
//!
//! The image is the Simple view as it is set right now (see `ui::share_image`), under a title
//! band with the fight name. While a capture or delivery is in flight the buttons are
//! disabled.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{
    div, prelude::*, ClipboardItem, Context, Image, ImageFormat, IntoElement, Render, Window,
};

use ffxiv_timeline_core::{
    logic::share_image::sanitize_filename, persistence::storage::FileFilter,
};

use crate::{
    app::{dialogs, state::AppState},
    ui::{
        buttons::{ButtonKind, ButtonSize},
        controls::{AppButton, ButtonLook},
        share_image::{self, CaptureOptions},
        theme::{self, rgb_hex},
    },
};

/// The save dialog's file filter.
const PNG_FILTER: FileFilter = FileFilter {
    name: "PNG Image",
    extensions: &["png"],
};

/// The Windows default title of a save dialog opened without one.
const SAVE_DIALOG_TITLE: &str = "Save As";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Idle,
    Capturing,
    Copying,
    Saving,
    Saved,
    Copied,
    SaveError,
    CopyError,
}

impl Status {
    fn text(self) -> &'static str {
        match self {
            Status::Idle => "",
            Status::Capturing => "Capturing\u{2026}",
            Status::Copying => "Copying\u{2026}",
            Status::Saving => "Saving\u{2026}",
            Status::Saved => "Saved",
            Status::Copied => "Copied!",
            Status::SaveError => "Save failed",
            Status::CopyError => "Copy failed",
        }
    }

    fn is_error(self) -> bool {
        matches!(self, Status::SaveError | Status::CopyError)
    }
}

/// The "Copy to clipboard" and "Save as PNG" buttons with their status text.
pub struct ImageExportControls {
    status: Status,
    /// Bumped on every status change so a stale flash timer does nothing.
    status_generation: u64,
    busy: Rc<Cell<bool>>,
}

impl ImageExportControls {
    pub fn new() -> Self {
        Self {
            status: Status::Idle,
            status_generation: 0,
            busy: Rc::new(Cell::new(false)),
        }
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        self.status = status;
        self.status_generation += 1;
        cx.notify();
    }

    /// Shows `status`, then falls back to idle after `ms`.
    fn flash_status(&mut self, status: Status, ms: u64, cx: &mut Context<Self>) {
        self.set_status(status, cx);
        let generation = self.status_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            this.update(cx, |this, cx| {
                if this.status_generation == generation {
                    this.set_status(Status::Idle, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Starts a capture: the status reads "Capturing…" while the raster runs.
    fn start_capture(&mut self, cx: &mut Context<Self>) -> CaptureOptions {
        let title = AppState::get(cx)
            .read(cx)
            .timeline()
            .map_or_else(String::new, |t| {
                if t.metadata.name.is_empty() {
                    t.metadata.boss_name.clone()
                } else {
                    t.metadata.name.clone()
                }
            });
        self.set_status(Status::Capturing, cx);
        CaptureOptions {
            title,
            content: share_image::grid_content(),
        }
    }

    /// Captures the grid and saves it as a PNG through the save dialog.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(true) {
            return;
        }
        let options = self.start_capture(cx);
        let default_name = format!(
            "{}.png",
            Some(sanitize_filename(&options.title))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "timeline".into())
        );
        cx.spawn_in(window, async move |this, cx| {
            let captured = share_image::capture(options, cx).await;
            let outcome = async {
                let png = share_image::encode_png(captured?, cx).await?;
                this.update(cx, |this, cx| this.set_status(Status::Idle, cx))
                    .map_err(|e| e.to_string())?;
                let pick = this
                    .update_in(cx, |_, window, _| {
                        dialogs::save_file(window, SAVE_DIALOG_TITLE, &default_name, &PNG_FILTER)
                    })
                    .map_err(|e| e.to_string())?;
                // The user cancelled the save dialog: no status flash.
                let Some(path) = pick.await else {
                    return Ok(None);
                };
                this.update(cx, |this, cx| this.set_status(Status::Saving, cx))
                    .map_err(|e| e.to_string())?;
                let write = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(path, png) });
                write.await.map_err(|e| e.to_string())?;
                Ok::<_, String>(Some(()))
            }
            .await;
            this.update(cx, |this, cx| {
                this.busy.set(false);
                match outcome {
                    Ok(Some(())) => this.flash_status(Status::Saved, 2000, cx),
                    Ok(None) => this.set_status(Status::Idle, cx),
                    Err(e) => {
                        eprintln!("Image save failed: {e}");
                        this.flash_status(Status::SaveError, 2500, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Captures the grid and copies it to the clipboard as a PNG.
    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.replace(true) {
            return;
        }
        let options = self.start_capture(cx);
        cx.spawn_in(window, async move |this, cx| {
            let captured = share_image::capture(options, cx).await;
            let outcome = async {
                let png = share_image::encode_png(captured?, cx).await?;
                this.update(cx, |this, cx| {
                    this.set_status(Status::Copying, cx);
                    share_image::write_clipboard(
                        cx,
                        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)),
                    );
                })
                .map_err(|e| e.to_string())
            }
            .await;
            this.update(cx, |this, cx| {
                this.busy.set(false);
                match outcome {
                    Ok(()) => this.flash_status(Status::Copied, 2000, cx),
                    Err(e) => {
                        eprintln!("Image copy failed: {e}");
                        this.flash_status(Status::CopyError, 2500, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for ImageExportControls {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy.get();
        let status = self.status;
        div()
            .flex()
            .items_center()
            .gap(theme::rem(0.4))
            .child(
                AppButton::new(
                    "sg-export-copy",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                )
                .label("Copy to clipboard")
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
            )
            .child(
                AppButton::new(
                    "sg-export-save",
                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                )
                .label("Save as PNG")
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .when(status != Status::Idle, |d| {
                d.child(
                    div()
                        .text_size(theme::fs_xs())
                        .text_color(rgb_hex(if status.is_error() {
                            theme::STATUS_ERROR
                        } else {
                            theme::STATUS_OK
                        }))
                        .child(status.text()),
                )
            })
    }
}
