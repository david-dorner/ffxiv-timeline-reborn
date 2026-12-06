//! A single-choice select as the boss ability panel styles it: a dark box with a drop-down
//! chevron and a popup list. The popup uses the field's own background and text colour with
//! a light-blue highlight, and flips above the box when it does not fit.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    anchored, canvas, deferred, div, point, prelude::*, px, Anchor, Bounds, ClickEvent, Context,
    DispatchPhase, EventEmitter, FocusHandle, FontWeight, Hsla, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, PathBuilder, Pixels, Render, ScrollHandle, SharedString,
    Subscription, Window,
};

use crate::ui::{
    focus::focus_ring,
    text::shaped_width,
    theme::{self, rgb_hex},
};

/// `deferred` priority of the popup list: above the target pickers' 50 and the modal
/// backdrop's 100 (a select inside a modal), below the menu bar's 200.
const POPUP_PRIORITY: usize = 150;

/// How long a pause ends a type-ahead search.
const TYPE_AHEAD_RESET: Duration = Duration::from_millis(1000);

/// The popup's highlighted item: fill and text colour.
const POPUP_HIGHLIGHT: theme::Token = theme::SELECT_HIGHLIGHT;
const POPUP_HIGHLIGHT_TEXT: theme::Token = theme::SELECT_HIGHLIGHT_TEXT;
/// The popup's 1px border.
const POPUP_BORDER: theme::Token = theme::SELECT_POPUP_BORDER;

/// Where the select is used; sets its size and colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectLook {
    /// Modals and forms: 28px high, 0.85rem text, `#444` border.
    Regular,
    /// Sidebars, inline rows and toolbars: 24px high, 0.78rem text, `#444` border.
    Compact,
    /// `Compact`, as wide as its widest option (the add row, phase and attribution selects).
    AddRow,
}

impl SelectLook {
    fn is_regular(self) -> bool {
        matches!(self, SelectLook::Regular)
    }

    fn font_rem(self) -> f32 {
        if self.is_regular() {
            0.85
        } else {
            0.78
        }
    }

    fn height(self) -> f32 {
        if self.is_regular() {
            theme::CONTROL_HEIGHT_REGULAR
        } else {
            theme::CONTROL_HEIGHT_COMPACT
        }
    }

    fn pad_x(self) -> f32 {
        0.4
    }

    fn border(self) -> theme::Token {
        theme::BORDER_FIELD
    }

    fn background(self) -> theme::Token {
        theme::BG_FIELD
    }

    fn font_family(self) -> &'static str {
        theme::FONT_FAMILY
    }

    fn text(self) -> theme::Token {
        theme::TEXT
    }
}

/// Rows of the popup list shown before it scrolls.
const POPUP_MAX_ROWS: usize = 20;

/// Width of `text` in `family` at `font_rem`.
fn text_width(window: &Window, text: &str, family: &'static str, font_rem: f32) -> f32 {
    shaped_width(
        window,
        text,
        family,
        FontWeight::NORMAL,
        theme::rem(font_rem),
    )
}

/// Emitted when the user picks another option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectChanged(pub usize);

pub struct SelectField {
    options: Vec<SharedString>,
    selected: usize,
    look: SelectLook,
    open: bool,
    /// The option under the keyboard / pointer while the list is open.
    highlight: usize,
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The popup list's scroll position (keeps the highlight in view).
    popup_scroll: ScrollHandle,
    /// Type-ahead search text and when it was last extended.
    search: String,
    searched_at: Option<Instant>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SelectChanged> for SelectField {}

/// The drop-down arrow: a 2px-stroked chevron about 9px wide and 5px high.
fn arrow(color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut builder = PathBuilder::stroke(px(2.0));
            let c = bounds.center();
            builder.move_to(point(c.x - px(3.9), c.y - px(1.7)));
            builder.line_to(point(c.x, c.y + px(2.4)));
            builder.line_to(point(c.x + px(3.9), c.y - px(1.7)));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(10.))
    .h(px(10.))
    .flex_none()
}

impl SelectField {
    pub fn new(
        options: &[&str],
        selected: usize,
        look: SelectLook,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            options: options
                .iter()
                .map(|o| SharedString::from(o.to_string()))
                .collect(),
            selected,
            look,
            open: false,
            highlight: selected,
            focus: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
            popup_scroll: ScrollHandle::new(),
            search: String::new(),
            searched_at: None,
            _subs: Vec::new(),
        }
    }

    /// The value follows the document.
    pub fn set_selected(&mut self, selected: usize, cx: &mut Context<Self>) {
        if self.selected != selected {
            self.selected = selected;
            cx.notify();
        }
    }

    /// The options follow the document.
    pub fn set_options(&mut self, options: &[String], selected: usize, cx: &mut Context<Self>) {
        let changed = self.options.len() != options.len()
            || self
                .options
                .iter()
                .zip(options)
                .any(|(a, b)| a.as_ref() != b);
        if changed {
            self.options = options
                .iter()
                .map(|o| SharedString::from(o.clone()))
                .collect();
        }
        if changed || self.selected != selected {
            self.selected = selected;
            self.highlight = self.highlight.min(self.options.len().saturating_sub(1));
            cx.notify();
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open = false;
        if index < self.options.len() && index != self.selected {
            cx.emit(SelectChanged(index));
        }
        cx.notify();
    }

    /// Move to `index` (the highlight while the list is open, the value otherwise).
    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.open {
            self.highlight = index;
            self.popup_scroll.scroll_to_item(index);
            cx.notify();
        } else {
            self.pick(index, cx);
        }
    }

    /// Incremental search by typed text.
    fn type_ahead(&mut self, ch: char, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .searched_at
            .is_none_or(|at| now.duration_since(at) > TYPE_AHEAD_RESET)
        {
            self.search.clear();
        }
        self.searched_at = Some(now);
        self.search.extend(ch.to_lowercase());
        let current = if self.open {
            self.highlight
        } else {
            self.selected
        };
        let repeated = self.search.chars().all(|c| self.search.starts_with(c));
        // The same letter again cycles through the options starting with it.
        let (needle, from) = if repeated && self.search.chars().count() > 1 {
            (self.search.chars().take(1).collect::<String>(), current + 1)
        } else if self.search.chars().count() == 1 {
            (self.search.clone(), current + 1)
        } else {
            (self.search.clone(), current)
        };
        let count = self.options.len();
        let found = (0..count)
            .map(|k| (from + k) % count.max(1))
            .find(|&i| self.options[i].to_lowercase().starts_with(&needle));
        if let Some(i) = found {
            self.go_to(i, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let last = self.options.len().saturating_sub(1);
        match ev.keystroke.key.as_str() {
            "escape" if self.open => {
                self.open = false;
                cx.stop_propagation();
                cx.notify();
            }
            "down" if self.open => {
                self.highlight = (self.highlight + 1).min(last);
                self.popup_scroll.scroll_to_item(self.highlight);
                cx.notify();
            }
            "up" if self.open => {
                self.highlight = self.highlight.saturating_sub(1);
                self.popup_scroll.scroll_to_item(self.highlight);
                cx.notify();
            }
            "home" => self.go_to(0, cx),
            "end" => self.go_to(last, cx),
            "enter" if self.open => {
                let at = self.highlight;
                self.pick(at, cx);
            }
            "space" if self.open && !self.search_active() => {
                let at = self.highlight;
                self.pick(at, cx);
            }
            "enter" | "space" if !self.search_active() => {
                self.open = true;
                self.highlight = self.selected;
                cx.notify();
            }
            // A closed select changes value with the arrow keys.
            "down" => self.pick((self.selected + 1).min(last), cx),
            "up" => self.pick(self.selected.saturating_sub(1), cx),
            _ => {
                let modified = ev.keystroke.modifiers.control
                    || ev.keystroke.modifiers.alt
                    || ev.keystroke.modifiers.platform;
                if !modified {
                    if let Some(ch) = ev
                        .keystroke
                        .key_char
                        .as_deref()
                        .and_then(|k| k.chars().next())
                        .filter(|c| !c.is_control())
                    {
                        self.type_ahead(ch, cx);
                    }
                }
            }
        }
    }

    /// Whether a type-ahead search is still running (a space then belongs to it).
    fn search_active(&self) -> bool {
        !self.search.is_empty()
            && self
                .searched_at
                .is_some_and(|at| at.elapsed() <= TYPE_AHEAD_RESET)
    }
}

impl Render for SelectField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look;
        let font_rem = look.font_rem();
        let font_px = font_rem * theme::REM;
        let height = look.height();
        let family = look.font_family();
        // The add row's select is as wide as its widest option plus padding, border and arrow;
        // the panels' selects fill their column.
        let width = (look == SelectLook::AddRow).then(|| {
            let widest = self
                .options
                .iter()
                .map(|o| text_width(window, o, family, font_rem))
                .fold(0.0_f32, f32::max);
            widest + 35.8
        });
        let focused = self.focus.is_focused(window);
        let label = self.options.get(self.selected).cloned().unwrap_or_default();
        let bounds = self.bounds.clone();
        let tracker = canvas(
            {
                let bounds = bounds.clone();
                move |b, _, _| bounds.set(b)
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let text_color = rgb_hex(look.text());
        let mut field = div()
            .id("select-field")
            .key_context("SelectField")
            .track_focus(&self.focus.clone().tab_stop(true))
            .relative()
            .flex()
            .items_center()
            .when_some(width, |d, w| d.flex_none().w(px(w)))
            .when(width.is_none(), |d| d.w_full())
            .h(px(height))
            .px(theme::rem(look.pad_x()))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(look.border()))
            .bg(rgb_hex(look.background()))
            .text_color(text_color)
            .font_family(family)
            .text_size(theme::rem(font_rem))
            .line_height(theme::line_height(0.0, font_rem))
            .cursor_default()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                // Enter and Space on the focused box arrive as clicks too; `on_key` owns them.
                if ev.is_keyboard() {
                    return;
                }
                window.focus(&this.focus, cx);
                this.open = !this.open;
                this.highlight = this.selected;
                cx.notify();
            }))
            .child(tracker)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(4.))
                    .pr(px(14.))
                    .truncate()
                    .child(label),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(3.))
                    .flex()
                    .items_center()
                    .child(arrow(text_color)),
            );
        if focused {
            field = field.child(focus_ring(theme::RADIUS_SM));
        }

        let popup = self.open.then(|| {
            let this = cx.weak_entity();
            let box_bounds = bounds.clone();
            let list_bounds = Rc::new(Cell::new(Bounds::default()));
            let closer = canvas(
                {
                    let list_bounds = list_bounds.clone();
                    move |b, _, _| list_bounds.set(b)
                },
                move |_, _, window, _| {
                    let (this, box_bounds, list_bounds) =
                        (this.clone(), box_bounds.clone(), list_bounds.clone());
                    // Pressing anywhere but the box or the list closes the list.
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture
                            && !box_bounds.get().contains(&ev.position)
                            && !list_bounds.get().contains(&ev.position)
                        {
                            this.update(cx, |s, cx| {
                                s.open = false;
                                cx.notify();
                            })
                            .ok();
                        }
                    });
                },
            )
            .absolute()
            .inset_0();
            let target = bounds.get();
            let width = target.size.width;
            let row_h = f32::from(theme::line_normal(font_px));
            let mut list = div()
                .id("select-popup")
                .w(width)
                .max_h(px(POPUP_MAX_ROWS as f32 * row_h + 6.0))
                .overflow_y_scroll()
                .track_scroll(&self.popup_scroll)
                .flex()
                .flex_col()
                .py(px(2.))
                .border_1()
                .border_color(rgb_hex(POPUP_BORDER))
                .bg(rgb_hex(look.background()))
                .font_family(family)
                .text_size(theme::rem(font_rem))
                .line_height(theme::line_height(0.0, font_rem))
                .text_color(text_color);
            for (i, option) in self.options.iter().enumerate() {
                let highlighted = i == self.highlight;
                list = list.child(
                    div()
                        .id(("select-option", i))
                        .px(px(4.))
                        .cursor_default()
                        .when(highlighted, |d| {
                            d.bg(rgb_hex(POPUP_HIGHLIGHT))
                                .text_color(rgb_hex(POPUP_HIGHLIGHT_TEXT))
                        })
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.highlight != i {
                                this.highlight = i;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(i, cx)))
                        .child(option.clone()),
                );
            }
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(target, Anchor::BottomLeft)
                    // The closer sits outside the scrolling list so its bounds stay put.
                    .child(
                        div()
                            .w(width)
                            .relative()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, _| {})
                            .child(closer)
                            .child(list),
                    ),
            )
            .with_priority(POPUP_PRIORITY)
        });
        field.children(popup)
    }
}
