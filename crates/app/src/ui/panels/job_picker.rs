//! The anchored popover that changes a roster slot's job, plus the tile grid
//! ([`JobTile`], [`job_picker_groups`]) it shares with the setup wizard.
//!
//! Entry point:
//!
//! ```ignore
//! let picker = cx.new(|cx| JobPicker::new(props, window, cx));
//! ```

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ClickEvent, Context, DispatchPhase, Div,
    ElementId, Entity, Focusable as _, Hsla, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Render, RenderOnce, SharedString, Subscription, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};

use ffxiv_timeline_core::{
    domain::types::{Job, JobOrUnset, MAX_NAME_LEN},
    logic::{
        job_picker::{
            clear_slot, confirm_ok_label, confirm_text, header_line, pick_job, NameFlush,
            PendingChange, PickAction,
        },
        jobs_by_role::JOBS_BY_ROLE,
    },
};

use crate::ui::{
    buttons::{ButtonKind, ButtonSize},
    controls::{AppButton, ButtonLook},
    fields::limit_length,
    focus::{focus_ring_shadows, focus_ring_style, offset_outline},
    modal::popover_header,
    panels::target_picker::PressBounds,
    popover_fit::fit_popover,
    shared::{job_color, JobIcon},
    text::letter_spaced_upper,
    theme::{self, rgb_hex},
};

type Pick = Rc<dyn Fn(JobOrUnset, &mut Window, &mut App)>;
type Rename = Rc<dyn Fn(String, &mut Window, &mut App)>;
type Close = Rc<dyn Fn(&mut Window, &mut App)>;
type TileClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// `deferred` priority of the popover (menu bar 200, modal 100, target picker 50).
pub const POPOVER_PRIORITY: usize = 20;

/// Props of the [`JobPicker`]. Callbacks are `Rc` so the props can be cloned into closures.
#[derive(Clone)]
pub struct JobPickerProps {
    pub current_job: JobOrUnset,
    pub slot_index: usize,
    /// The slot's current name label (`None` = falls back to the job code).
    pub current_name: Option<String>,
    /// Mit instances bound to the slot; when > 0 a pick/clear shows the drop confirmation.
    pub mit_count: usize,
    /// Right-half slots pin the popover to the right edge of the tile.
    pub anchor_right: bool,
    pub on_pick: Pick,
    /// Empty string clears the label back to the job-code fallback.
    pub on_rename: Rename,
    pub on_close: Close,
}

/// The job-change popover. Position: absolutely below its parent (6px gap), so the parent
/// must be `.relative()`; it paints in a `deferred` layer above the editor.
pub struct JobPicker {
    props: JobPickerProps,
    pending: Option<PendingChange>,
    name: Entity<InputState>,
    name_flush: NameFlush,
    bounds: PressBounds,
    exclude: Option<PressBounds>,
    _subs: Vec<Subscription>,
}

impl JobPicker {
    pub fn new(props: JobPickerProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seed = props.current_name.clone().unwrap_or_default();
        let placeholder = props.current_job.as_str();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(seed.clone())
                .placeholder(placeholder)
        });
        limit_length(&name, MAX_NAME_LEN, cx);
        let mut subs = vec![cx.subscribe_in(&name, window, Self::on_name_event)];
        // Escape anywhere in the window: leaves the confirmation first, else dismisses.
        let this = cx.weak_entity();
        let window_id = window.window_handle().window_id();
        subs.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id || event.keystroke.key != "escape" {
                return;
            }
            this.update(cx, |p, cx| p.escape(window, cx)).ok();
        }));
        Self {
            name_flush: NameFlush::new(props.current_name.as_deref()),
            props,
            pending: None,
            name,
            bounds: Rc::new(Cell::new(Bounds::default())),
            exclude: None,
            _subs: subs,
        }
    }

    /// A press inside `bounds` (the roster trigger that toggles the picker) is not an
    /// outside press.
    pub fn exclude_press(mut self, bounds: PressBounds) -> Self {
        self.exclude = Some(bounds);
        self
    }

    fn on_name_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value();
                self.name_flush.typed(&value);
            }
            InputEvent::Blur => self.flush_name(window, cx),
            InputEvent::PressEnter { .. } => self.request_close(window, cx),
            InputEvent::Focus => {}
        }
    }

    /// Hands the typed name to `on_rename` once per distinct value.
    fn flush_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.name_flush.flush() {
            let on_rename = self.props.on_rename.clone();
            on_rename(name, window, cx);
        }
    }

    /// Closes the popover; every dismissal saves the typed name.
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_name(window, cx);
        let on_close = self.props.on_close.clone();
        on_close(window, cx);
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.take().is_some() {
            cx.notify();
        } else {
            self.request_close(window, cx);
        }
    }

    /// Saves the typed name, then applies the picked job.
    fn commit(&mut self, next: JobOrUnset, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_name(window, cx);
        let on_pick = self.props.on_pick.clone();
        on_pick(next, window, cx);
    }

    fn act(&mut self, action: PickAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PickAction::Nothing => {}
            PickAction::Close => self.request_close(window, cx),
            PickAction::Confirm(change) => {
                self.pending = Some(change);
                cx.notify();
            }
            PickAction::Commit(job) => self.commit(job, window, cx),
        }
    }

    /// The drop confirmation shown when the change would delete the slot's mits.
    fn confirm_view(&self, pending: PendingChange, cx: &mut Context<Self>) -> Div {
        let p = &self.props;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(theme::rem(0.6))
                    .text_size(theme::rem(0.8))
                    .line_height(gpui::relative(1.35))
                    .text_color(rgb_hex(theme::TEXT_TOGGLE))
                    .child(confirm_text(pending, p.mit_count, p.current_job)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(theme::rem(0.5))
                    .child(
                        AppButton::new(
                            "job-picker-confirm-cancel",
                            ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                        )
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        AppButton::new(
                            "job-picker-confirm-ok",
                            ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Compact)),
                        )
                        .label(confirm_ok_label(pending))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.commit(pending.target(), window, cx);
                            },
                        )),
                    ),
            )
    }
}

/// The "Clear slot (unset)" button.
fn clear_button(
    cx: &mut Context<JobPicker>,
    current: JobOrUnset,
    mit_count: usize,
) -> impl IntoElement {
    div().mt(theme::rem(0.55)).flex().justify_center().child(
        AppButton::new(
            "job-picker-clear",
            ButtonLook::Kind(ButtonKind::Danger(ButtonSize::Compact)),
        )
        .label("Clear slot (unset)")
        .on_click(cx.listener(move |this, _, window, cx| {
            this.act(clear_slot(current, mit_count), window, cx);
        })),
    )
}

impl Render for JobPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.props.clone();
        let body: Div = match self.pending {
            Some(pending) => self.confirm_view(pending, cx),
            None => {
                let focused = self.name.read(cx).focus_handle(cx).is_focused(window);
                let input = Input::new(&self.name)
                    .appearance(false)
                    .text_color(rgb_hex(theme::TEXT_TYPE_NAME))
                    // Arial, 12px with a 14px line box.
                    .font_family(theme::FONT_FIELD)
                    .text_size(theme::rem(0.75))
                    .line_height(px(14.))
                    .p_0()
                    .h_auto();
                let header = div().mb(theme::rem(0.45)).child(popover_header(
                    window,
                    "job-picker-popover-close",
                    header_line(p.current_job, p.slot_index),
                    {
                        let this = cx.weak_entity();
                        move |window, cx| {
                            this.update(cx, |this, cx| this.request_close(window, cx))
                                .ok();
                        }
                    },
                ));
                let rename = div().mb(theme::rem(0.5)).child(
                    div()
                        .relative()
                        .w_full()
                        .px(theme::rem(0.45))
                        .py(theme::rem(0.3))
                        .rounded(px(theme::RADIUS_SM))
                        .border_1()
                        .border_color(theme::rgba_hex(theme::INSET_FIELD_BORDER))
                        .bg(theme::rgba_hex(theme::INSET_FIELD_BG))
                        .child(input)
                        .when(focused, |d| {
                            d.child(offset_outline(
                                2.0,
                                rgb_hex(theme::SELECTION),
                                1.0,
                                theme::RADIUS_SM,
                            ))
                        }),
                );
                let current = p.current_job;
                let mit_count = p.mit_count;
                let groups = job_picker_groups(window, |job| {
                    let this = cx.weak_entity();
                    JobTile::new(("job-picker-tile", job as usize), job, 28.0)
                        .compact(true)
                        .selected(current == JobOrUnset::Job(job))
                        .on_click(move |_, window, cx| {
                            this.update(cx, |picker, cx| {
                                picker.act(pick_job(current, mit_count, job), window, cx);
                            })
                            .ok();
                        })
                });
                div()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(rename)
                    .child(groups)
                    .when(current != JobOrUnset::Unset, |d| {
                        d.child(clear_button(cx, current, mit_count))
                    })
            }
        };

        let bounds = self.bounds.clone();
        let exclude = self.exclude.clone();
        let this = cx.weak_entity();
        let outside = canvas(
            {
                let bounds = bounds.clone();
                move |b, _, _| bounds.set(b)
            },
            move |_, _, window, _| {
                let (bounds, exclude, this) = (bounds.clone(), exclude.clone(), this.clone());
                // A mouse press outside the popover closes it.
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && !bounds.get().contains(&ev.position)
                        && !exclude
                            .as_ref()
                            .is_some_and(|e| e.get().contains(&ev.position))
                    {
                        this.update(cx, |p, cx| p.request_close(window, cx)).ok();
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let popover = div()
            .id("job-picker-popover")
            .absolute()
            .top_full()
            .mt(px(6.))
            .when(p.anchor_right, |d| d.right_0())
            .when(!p.anchor_right, |d| d.left_0())
            .min_w(px(320.))
            .max_w(px(360.))
            .p(theme::rem(0.6))
            .bg(rgb_hex(theme::BG_POPOVER))
            .border_1()
            .border_color(rgb_hex(theme::BORDER_FIELD))
            .rounded(px(6.))
            .shadow(vec![gpui::BoxShadow {
                color: theme::shadow_a(0.6),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_color(rgb_hex(theme::TEXT))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(outside)
            .child(body);
        fit_popover(popover, POPOVER_PRIORITY)
    }
}

/// One job tile button: job icon over the job code. 54px wide (the grid
/// column), `selected` paints the role colour with white text and no border.
#[derive(IntoElement)]
pub struct JobTile {
    id: ElementId,
    job: Job,
    icon_size: f32,
    selected: bool,
    disabled: bool,
    compact: bool,
    on_click: Option<TileClick>,
}

impl JobTile {
    /// `icon_size` is 32 in the setup wizard, 28 in the compact popover.
    pub fn new(id: impl Into<ElementId>, job: Job, icon_size: f32) -> Self {
        Self {
            id: id.into(),
            job,
            icon_size,
            selected: false,
            disabled: false,
            compact: false,
            on_click: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Compact tile (the roster popover): 44px minimum width, `0.25rem 0.3rem` padding,
    /// `0.65rem` text.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

/// Scales the RGB channels by `factor` (clamped to 1.0); used for the tile fill only,
/// the icon is not brightened.
fn brighten(color: Hsla, factor: f32) -> Hsla {
    let mut rgba = color.to_rgb();
    rgba.r = (rgba.r * factor).min(1.0);
    rgba.g = (rgba.g * factor).min(1.0);
    rgba.b = (rgba.b * factor).min(1.0);
    rgba.into()
}

impl RenderOnce for JobTile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let selected = self.selected;
        let disabled = self.disabled;
        let role = job_color(JobOrUnset::Job(self.job));
        let code: SharedString = self.job.as_str().into();
        let mut el = div()
            .id(self.id.clone())
            .track_focus(&focus.tab_stop(!disabled))
            .flex()
            .flex_col()
            .items_center()
            .gap(theme::rem(0.2))
            .w(px(54.))
            .min_w(px(if self.compact { 44. } else { 52. }))
            .px(theme::rem(if self.compact { 0.3 } else { 0.45 }))
            .py(theme::rem(if self.compact { 0.25 } else { 0.35 }))
            .rounded(px(theme::RADIUS_LG))
            .border_1()
            .text_size(theme::rem(if self.compact { 0.65 } else { 0.7 }))
            .line_height(theme::line_height(
                0.0,
                if self.compact { 0.65 } else { 0.7 },
            ))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(
                JobIcon::new((self.id.clone(), "icon"), JobOrUnset::Job(self.job))
                    .size(px(self.icon_size))
                    .title(code.clone()),
            )
            .child(code);
        el = if selected {
            el.bg(role)
                .border_color(Hsla::transparent_black())
                .text_color(rgb_hex(theme::TEXT_STRONG))
        } else {
            el.bg(rgb_hex(theme::BG_APP))
                .border_color(rgb_hex(theme::BORDER))
                .text_color(rgb_hex(theme::TEXT_LABEL))
        };
        if disabled {
            return el.opacity(0.4).into_any_element();
        }
        el = el
            .cursor_pointer()
            .focus_visible(|s| focus_ring_style(s, focus_ring_shadows()));
        el = if selected {
            el.hover(move |s| s.bg(brighten(role, 1.15)))
        } else {
            el.hover(|s| {
                s.border_color(rgb_hex(theme::BORDER_STRONG))
                    .bg(rgb_hex(theme::BG_TILE_HOVER))
            })
        };
        if let Some(f) = self.on_click {
            el = el.on_click(move |e, w, cx| f(e, w, cx));
        }
        el.into_any_element()
    }
}

/// The tile column: one group per role of `JOBS_BY_ROLE` with its uppercase
/// heading and a 4-column grid of 54px tiles (`0.35rem` gap, `0.6rem` between groups).
/// `tile` builds the tile of a job.
pub fn job_picker_groups(window: &Window, mut tile: impl FnMut(Job) -> JobTile) -> Div {
    let mut column = div().flex().flex_col().gap(theme::rem(0.6));
    for group in JOBS_BY_ROLE.iter() {
        let mut rows = div().flex().flex_col().gap(theme::rem(0.35));
        for chunk in group.jobs.chunks(4) {
            let mut row = div().flex().gap(theme::rem(0.35));
            for job in chunk {
                row = row.child(tile(*job));
            }
            rows = rows.child(row);
        }
        column = column.child(
            div()
                .flex()
                .flex_col()
                .gap(theme::rem(0.3))
                .child(
                    div()
                        .text_size(theme::rem(0.7))
                        .line_height(theme::line_height(0.0, 0.7))
                        .text_color(rgb_hex(theme::TEXT_STRONG))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(letter_spaced_upper(
                            window,
                            group.role,
                            0.05,
                            0.7,
                            gpui::FontWeight::SEMIBOLD,
                        )),
                )
                .child(rows),
        );
    }
    column
}
