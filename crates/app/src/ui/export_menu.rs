//! The header "Export" button with its dropdown (Share as text/image).
//!
//! The dropdown rows: Markdown (Discord) opens the Share modal, Image (.png) switches to the
//! Simple view, where its toolbar exports the image; the Spreadsheet and CSV rows are the
//! disabled placeholders with the "Soon" badge.
//!
//! Behaviour: click the button to toggle; ArrowDown / Enter / Space on the focused
//! button open the menu and focus the first row on the next frame; ArrowDown / ArrowUp
//! move between the enabled rows (wrapping); a row click runs its handler and closes; a
//! press outside the button and its panel closes; Escape closes and focuses the button
//! again. The panel is `deferred` (priority 50, above the editor) and hangs
//! `4px` under the button, right-aligned.

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, point, prelude::*, px, Bounds, ClickEvent, Context, FocusHandle, IntoElement,
    KeyDownEvent, MouseDownEvent, Pixels, Render, SharedString, Window,
};

use crate::{
    app::state::{AppState, ModalKind},
    ui::{
        controls::{AppButton, ButtonLook},
        icons::{icon, IconName},
        popover_fit::fit_popover,
        text::letter_spaced_upper,
        theme::{self, rgb_hex},
    },
};

/// Draw priority of the dropdown panel, above the editor.
const PANEL_PRIORITY: usize = 50;

/// What a row does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Share,
    Image,
    /// A placeholder for a deferred export: disabled, with the "Soon" badge.
    Soon,
}

struct Row {
    label: &'static str,
    hint: &'static str,
    icon: IconName,
    action: RowAction,
}

const ROWS: [Row; 4] = [
    Row {
        label: "Markdown",
        hint: "Discord",
        icon: IconName::FileText,
        action: RowAction::Share,
    },
    Row {
        label: "Spreadsheet",
        hint: ".xlsx",
        icon: IconName::Table,
        action: RowAction::Soon,
    },
    Row {
        label: "CSV",
        hint: ".csv",
        icon: IconName::Table,
        action: RowAction::Soon,
    },
    Row {
        label: "Image",
        hint: ".png",
        icon: IconName::Image,
        action: RowAction::Image,
    },
];

pub struct ExportMenu {
    open: bool,
    trigger: FocusHandle,
    items: Vec<FocusHandle>,
    root_bounds: Rc<Cell<Bounds<Pixels>>>,
    panel_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl ExportMenu {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            open: false,
            trigger: cx.focus_handle(),
            items: ROWS.iter().map(|_| cx.focus_handle()).collect(),
            root_bounds: Rc::default(),
            panel_bounds: Rc::default(),
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    /// Focuses row `idx` counted over the enabled rows, wrapping.
    fn focus_item(&self, idx: isize, window: &mut Window, cx: &mut Context<Self>) {
        let enabled: Vec<usize> = ROWS
            .iter()
            .enumerate()
            .filter(|(_, r)| r.action != RowAction::Soon)
            .map(|(i, _)| i)
            .collect();
        if enabled.is_empty() {
            return;
        }
        let wrapped = idx.rem_euclid(enabled.len() as isize) as usize;
        window.focus(&self.items[enabled[wrapped]], cx);
    }

    /// Open the menu and focus the first row on the next frame.
    fn open_and_focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        cx.notify();
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |menu, cx| menu.focus_item(0, window, cx));
        });
    }

    fn run(&mut self, action: RowAction, cx: &mut Context<Self>) {
        let state = AppState::get(cx);
        match action {
            RowAction::Share => state.update(cx, |s, cx| s.open_modal(ModalKind::Share, cx)),
            RowAction::Image => state.update(cx, |s, cx| s.open_image_export(cx)),
            RowAction::Soon => return,
        }
        self.close(cx);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.open && key == "escape" {
            self.close(cx);
            window.focus(&self.trigger, cx);
            cx.stop_propagation();
            return;
        }
        if self.trigger.is_focused(window) {
            if matches!(key, "down" | "enter" | "space") {
                // The button must not also toggle on Enter / Space.
                window.prevent_default();
                self.open_and_focus_first(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if !self.open {
            return;
        }
        let Some(here) = self.items.iter().position(|h| h.is_focused(window)) else {
            return;
        };
        let enabled_pos = ROWS[..here]
            .iter()
            .filter(|r| r.action != RowAction::Soon)
            .count() as isize;
        match key {
            "down" => self.focus_item(enabled_pos + 1, window, cx),
            "up" => self.focus_item(enabled_pos - 1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for ExportMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.open;
        let has_timeline = AppState::get(cx).read(cx).has_timeline();
        let this = cx.entity();

        let trigger = AppButton::new("export-menu", ButtonLook::Export)
            .focus_handle(self.trigger.clone())
            .icon(IconName::Export)
            .label("Export")
            .chevron(open)
            .disabled(!has_timeline)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open = !this.open;
                // Key events (Escape) need the focus on the trigger after a click.
                window.focus(&this.trigger, cx);
                cx.notify();
            }));

        let root_bounds = self.root_bounds.clone();
        let panel_bounds = self.panel_bounds.clone();
        let outside = {
            let (root_bounds, panel_bounds) = (root_bounds.clone(), panel_bounds.clone());
            canvas(
                {
                    let root_bounds = root_bounds.clone();
                    move |bounds, _, _| root_bounds.set(bounds)
                },
                move |_, _, window, _| {
                    let (root, panel, this) =
                        (root_bounds.clone(), panel_bounds.clone(), this.clone());
                    // Window-level key listener: Escape closes from wherever the focus is
                    // and returns it to the trigger.
                    let escape = this.clone();
                    window.on_key_event(move |ev: &KeyDownEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture && ev.keystroke.key == "escape" {
                            escape.update(cx, |menu, cx| {
                                menu.close(cx);
                                window.focus(&menu.trigger, cx);
                            });
                            cx.stop_propagation();
                        }
                    });
                    // Close on a press anywhere but the button and its panel.
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Capture
                            && !root.get().contains(&ev.position)
                            && !panel.get().contains(&ev.position)
                        {
                            this.update(cx, |menu, cx| menu.close(cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        };

        let mut root = div()
            .id("export-menu-root")
            .relative()
            .flex_none()
            .capture_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)),
            )
            .child(trigger);
        if open {
            root = root.child(outside).child(self.panel(window, cx));
        }
        root
    }
}

impl ExportMenu {
    fn panel(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel_bounds = self.panel_bounds.clone();
        let mut panel = div()
            .id("export-menu-panel")
            .occlude()
            .absolute()
            .top_full()
            .mt(px(4.))
            .right_0()
            .min_w(px(230.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .p(theme::rem(0.3))
            .bg(rgb_hex(theme::BG_PANEL))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_SUBTLE))
            .rounded(px(6.))
            .shadow(vec![gpui::BoxShadow {
                color: theme::shadow_a(0.5),
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(
                canvas(
                    move |bounds, _, _| panel_bounds.set(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        for (idx, row) in ROWS.iter().enumerate() {
            panel = panel.child(self.item(idx, row, window, cx));
        }
        fit_popover(panel, PANEL_PRIORITY)
    }

    fn item(
        &self,
        idx: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let soon = row.action == RowAction::Soon;
        let action = row.action;
        let hint_rem = 0.72;
        let mut item = div()
            .id(("export-menu-item", idx))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::rem(0.6))
            .w_full()
            .rounded(px(4.))
            .px(theme::rem(0.55))
            .py(theme::rem(0.45))
            .text_size(theme::fs_sm())
            .line_height(theme::line_normal(12.8))
            .text_color(rgb_hex(if soon {
                theme::TEXT_DISABLED_ROW
            } else {
                theme::TEXT
            }));
        if soon {
            item = item.cursor_default();
        } else {
            let highlight = |s: gpui::StyleRefinement| {
                s.bg(rgb_hex(theme::BG_MENU_HOVER))
                    .text_color(rgb_hex(theme::TEXT_MENU_HOVER))
            };
            item = item
                .track_focus(&self.items[idx].clone().tab_stop(true))
                .cursor_pointer()
                .hover(highlight)
                .focus_visible(highlight)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.run(action, cx)));
        }
        item.child(icon(
            row.icon,
            px(16.),
            rgb_hex(if soon {
                theme::EXPORT_GLYPH_DISABLED
            } else {
                theme::GOLD_GLYPH
            }),
        ))
        .child(div().font_weight(gpui::FontWeight(500.)).child(row.label))
        .child(
            div()
                .ml_auto()
                .text_size(theme::rem(hint_rem))
                .line_height(theme::line_normal(hint_rem * theme::REM))
                .text_color(rgb_hex(if soon {
                    theme::TEXT_DISABLED
                } else {
                    theme::TEXT_MUTED
                }))
                .child(row.hint),
        )
        .when(soon, |d| d.child(soon_badge(window)))
    }
}

/// The "Soon" badge of a disabled row.
fn soon_badge(window: &Window) -> impl IntoElement {
    let font_rem = 0.6;
    div()
        .flex_none()
        .ml(theme::rem(0.5))
        .px(theme::rem(0.3))
        .py(theme::rem(0.05))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb_hex(theme::EXPORT_BADGE_BORDER))
        .bg(theme::rgba_hex(theme::EXPORT_BADGE_BG))
        .text_color(rgb_hex(theme::EXPORT_BADGE_TEXT))
        .text_size(theme::rem(font_rem))
        .line_height(theme::line_normal(font_rem * theme::REM))
        .child(letter_spaced_upper(
            window,
            SharedString::from("Soon"),
            0.06,
            font_rem,
            gpui::FontWeight(400.),
        ))
}
