//! The top menu bar and its buttons.
//!
//! A File/Edit/Help-style top bar built from plain data ([`Menu`], [`MenuEntry`]) with
//! callbacks. Behaviour: click a label to open, click it again to close, hovering
//! another label while one is open switches to it, an item click runs its callback and
//! closes, Escape closes (and focuses the label that was open), any mouse press outside
//! the bar and its panel closes. Keyboard: ArrowDown/Up move
//! through the enabled items, ArrowLeft/Right switch menus, Enter activates the
//! highlighted item.
//!
//! Geometry: triggers are padded `0.35rem 0.75rem` at 0.8rem with line height 1.2
//! (27.56px with the 1px bottom border), the panel hangs directly under the label,
//! `min-width: 200px`, `#222` with a 1px `#3a3a3a` border (no top border),
//! `0 4px 10px rgba(0,0,0,.4)` shadow and `0.25rem 0` padding; items are
//! `0.4rem 1rem` at 0.8rem; hover/keyboard highlight `#2f3f4a` / `#cfe6ff`; disabled
//! `#555` with a not-allowed cursor. The separator is a 2px light line (top `#9a9a9a`,
//! bottom `#eeeeee`) with `0.25rem 0.5rem` margins.
//!
//! The bar is painted `deferred` at priority [`MENU_BAR_PRIORITY`] (200), above
//! [`super::modal::Modal`] backdrops (priority 100).

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, deferred, div, point, prelude::*, px, AnyElement, App, Bounds, ClickEvent, Context,
    ElementId, FocusHandle, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement, Pixels,
    Render, RenderOnce, SharedString, Window,
};
use gpui_component::tooltip::Tooltip;

use super::{
    focus::{focus_ring_shadows, focus_ring_style},
    icons::{icon_inherit, IconName},
    snap::snap_stack,
    theme::{self, rgb_hex},
    toggle::Segmented,
};

/// Draw priority of the menu bar, above modal backdrops.
pub const MENU_BAR_PRIORITY: usize = 200;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;
type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One row of a menu panel.
#[derive(Clone)]
pub enum MenuEntry {
    /// A clickable item.
    Item {
        label: SharedString,
        disabled: bool,
        /// Right-aligned key hint, such as "Ctrl+S".
        shortcut: Option<SharedString>,
        on_click: Action,
    },
    /// A separator line.
    Separator,
    /// A labelled row of toggles of which one is selected. Picking one runs its
    /// callback and leaves the menu open.
    Choice {
        label: SharedString,
        options: Vec<MenuChoice>,
    },
}

/// One toggle of a [`MenuEntry::Choice`] row.
#[derive(Clone)]
pub struct MenuChoice {
    label: SharedString,
    selected: bool,
    on_click: Action,
}

impl MenuChoice {
    pub fn new(
        label: impl Into<SharedString>,
        selected: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            selected,
            on_click: Rc::new(on_click),
        }
    }
}

impl MenuEntry {
    pub fn item(
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        MenuEntry::Item {
            label: label.into(),
            disabled: false,
            shortcut: None,
            on_click: Rc::new(on_click),
        }
    }

    pub fn separator() -> Self {
        MenuEntry::Separator
    }

    pub fn choice(label: impl Into<SharedString>, options: Vec<MenuChoice>) -> Self {
        MenuEntry::Choice {
            label: label.into(),
            options,
        }
    }

    /// Disables the item (no effect on separators).
    pub fn disabled(mut self, value: bool) -> Self {
        if let MenuEntry::Item { disabled, .. } = &mut self {
            *disabled = value;
        }
        self
    }

    /// Shows a key hint on the right of the item (no effect on other entries).
    pub fn shortcut(mut self, hint: impl Into<SharedString>) -> Self {
        if let MenuEntry::Item { shortcut, .. } = &mut self {
            *shortcut = Some(hint.into());
        }
        self
    }

    fn enabled(&self) -> bool {
        matches!(
            self,
            MenuEntry::Item {
                disabled: false,
                ..
            }
        )
    }
}

/// A menu: its label and entries.
#[derive(Clone)]
pub struct Menu {
    pub label: SharedString,
    pub items: Vec<MenuEntry>,
}

impl Menu {
    pub fn new(label: impl Into<SharedString>, items: Vec<MenuEntry>) -> Self {
        Self {
            label: label.into(),
            items,
        }
    }
}

type RightSlot = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// The menu bar view. Create it with `cx.new(|cx| MenuBar::new(menus, cx))` and place
/// the entity at the top of the window; replace the menus with [`MenuBar::set_menus`]
/// when enabled/disabled flags change.
pub struct MenuBar {
    menus: Vec<Menu>,
    right: Option<RightSlot>,
    open: Option<usize>,
    highlight: Option<usize>,
    focus: FocusHandle,
    triggers: Vec<FocusHandle>,
    bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    panel_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl MenuBar {
    pub fn new(menus: Vec<Menu>, cx: &mut Context<Self>) -> Self {
        let triggers = menus.iter().map(|_| cx.focus_handle()).collect();
        Self {
            menus,
            right: None,
            open: None,
            highlight: None,
            focus: cx.focus_handle(),
            triggers,
            bar_bounds: Rc::default(),
            panel_bounds: Rc::default(),
        }
    }

    /// Content after the menu labels (icon buttons, the update pill).
    pub fn right_slot(
        mut self,
        build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.right = Some(Rc::new(build));
        self
    }

    pub fn set_menus(&mut self, menus: Vec<Menu>, cx: &mut Context<Self>) {
        while self.triggers.len() < menus.len() {
            self.triggers.push(cx.focus_handle());
        }
        self.triggers.truncate(menus.len());
        if self.open.is_some_and(|i| i >= menus.len()) {
            self.open = None;
        }
        self.menus = menus;
        cx.notify();
    }

    fn first_enabled(&self, menu: usize) -> Option<usize> {
        self.menus
            .get(menu)?
            .items
            .iter()
            .position(MenuEntry::enabled)
    }

    fn open_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(idx);
        self.highlight = None;
        // Key events (Escape, arrows) need a focused element inside the bar.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            self.highlight = None;
            cx.notify();
        }
    }

    fn step_item(&mut self, delta: isize) {
        let Some(menu) = self.open else { return };
        let enabled: Vec<usize> = self.menus[menu]
            .items
            .iter()
            .enumerate()
            .filter(|(_, e)| e.enabled())
            .map(|(i, _)| i)
            .collect();
        if enabled.is_empty() {
            return;
        }
        let here = self
            .highlight
            .and_then(|h| enabled.iter().position(|i| *i == h));
        let next = match here {
            Some(p) => (p as isize + delta).rem_euclid(enabled.len() as isize) as usize,
            None if delta > 0 => 0,
            None => enabled.len() - 1,
        };
        self.highlight = Some(enabled[next]);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        match self.open {
            Some(menu) => {
                match key {
                    "escape" => {
                        self.close(cx);
                        if let Some(h) = self.triggers.get(menu) {
                            window.focus(h, cx);
                        }
                    }
                    "down" => self.step_item(1),
                    "up" => self.step_item(-1),
                    "left" | "right" if !self.menus.is_empty() => {
                        let n = self.menus.len() as isize;
                        let next = (menu as isize + if key == "right" { 1 } else { -1 })
                            .rem_euclid(n) as usize;
                        self.open = Some(next);
                        self.highlight = self.first_enabled(next);
                    }
                    "enter" => {
                        if let Some(MenuEntry::Item { on_click, .. }) = self
                            .highlight
                            .and_then(|h| self.menus[menu].items.get(h))
                            .filter(|e| e.enabled())
                            .cloned()
                        {
                            on_click(window, cx);
                            self.close(cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }
            None => {
                // A focused label: ArrowDown opens its menu on the first enabled item,
                // ArrowRight/Left move focus to the neighbouring label.
                let Some(idx) = self.triggers.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                let n = self.triggers.len() as isize;
                match key {
                    "down" => {
                        self.open_at(idx, window, cx);
                        self.highlight = self.first_enabled(idx);
                    }
                    "right" => window.focus(
                        &self.triggers[(idx as isize + 1).rem_euclid(n) as usize],
                        cx,
                    ),
                    "left" => window.focus(
                        &self.triggers[(idx as isize - 1).rem_euclid(n) as usize],
                        cx,
                    ),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }
        }
    }
}

/// Item height: `0.4rem` padding around a 1.2 line of 0.8rem text (28.125px).
const ITEM_HEIGHT: f32 = 28.125;
/// Separator block: the 2px line plus its `0.25rem` margins.
const SEPARATOR_BLOCK: f32 = 10.0;
/// Choice row: the 24px toggles with 5px above and below.
const CHOICE_HEIGHT: f32 = 34.0;

fn separator(block: f32) -> impl IntoElement {
    // A 2px line (light top, lighter bottom) with margin `0.25rem 0.5rem`.
    div()
        .flex_none()
        .mx(theme::rem(0.5))
        .h(px(block))
        .pt(theme::rem(0.25))
        .flex()
        .flex_col()
        .child(div().flex_none().h(px(1.)).bg(rgb_hex(SEPARATOR_TOP)))
        .child(div().flex_none().h(px(1.)).bg(rgb_hex(SEPARATOR_BOTTOM)))
}

/// The two 1px lines of a menu separator.
const SEPARATOR_TOP: theme::Token = theme::tok(0x9a9a9a, 0xc9cdd4);
const SEPARATOR_BOTTOM: theme::Token = theme::tok(0xeeeeee, 0xffffff);

/// A [`MenuEntry::Choice`] row: the label, then the toggles pushed to the right edge.
fn choice_row(
    menu: usize,
    row: usize,
    height: f32,
    label: &SharedString,
    options: &[MenuChoice],
) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(theme::rem(1.0))
        .h(px(height))
        .px(theme::rem(1.0))
        .text_size(theme::fs_sm())
        .line_height(gpui::relative(1.2))
        .whitespace_nowrap()
        .text_color(rgb_hex(theme::TEXT))
        .child(label.clone())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::rem(0.25))
                .child({
                    let handlers: Vec<_> = options.iter().map(|o| o.on_click.clone()).collect();
                    Segmented::new(
                        ("menu-bar-choice", menu * 100 + row),
                        options.iter().map(|o| o.label.clone()),
                        options
                            .iter()
                            .position(|o| o.selected)
                            .unwrap_or(usize::MAX),
                    )
                    .on_select(move |i, window, cx| handlers[i](window, cx))
                }),
        )
}

impl Render for MenuBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("MenuBar");
        let open = self.open;
        let highlight = self.highlight;
        let this = cx.entity();

        let mut menus = div().flex().flex_row();
        for (idx, menu) in self.menus.iter().enumerate() {
            let is_open = open == Some(idx);
            let handle = self.triggers[idx].clone();
            let trigger = div()
                .id(("menu-bar-trigger", idx))
                .track_focus(&handle.clone().tab_stop(true))
                .px(theme::rem(0.75))
                .py(theme::rem(0.35))
                .text_size(theme::fs_sm())
                .line_height(gpui::relative(1.2))
                .text_color(rgb_hex(theme::TEXT_TOGGLE))
                .whitespace_nowrap()
                .cursor_pointer()
                .when(is_open, |d| d.bg(rgb_hex(theme::BG_BUTTON)))
                .when(!is_open, |d| d.hover(|s| s.bg(rgb_hex(theme::BG_BUTTON))))
                // Keyboard focus: a 1px accent ring inside the border box.
                .focus_visible(|s| s.shadow(vec![inset_ring()]))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if this.open == Some(idx) {
                        this.close(cx);
                    } else {
                        this.open_at(idx, window, cx);
                    }
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    if *hovered && this.open.is_some() && this.open != Some(idx) {
                        this.open_at(idx, window, cx);
                    }
                }))
                .child(menu.label.clone());

            let mut cell = div().relative().flex().flex_col().child(trigger);
            if is_open {
                let panel_bounds = self.panel_bounds.clone();
                let mut panel = div()
                    .id(("menu-bar-panel", idx))
                    .occlude()
                    .absolute()
                    .top_full()
                    .left_0()
                    .min_w(px(200.))
                    .flex()
                    .flex_col()
                    .py(theme::rem(0.25))
                    .bg(rgb_hex(theme::BG_PANEL))
                    .border_1()
                    .border_t_0()
                    .border_color(rgb_hex(theme::BORDER_SUBTLE))
                    .shadow(vec![gpui::BoxShadow {
                        color: theme::shadow_a(0.4),
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(10.),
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
                // Row heights are fractional; whole-pixel heights keep the stack's edges
                // where the exact layout puts them (GPUI would round each row up front).
                let rows = snap_stack(
                    &menu
                        .items
                        .iter()
                        .map(|entry| match entry {
                            MenuEntry::Separator => SEPARATOR_BLOCK,
                            MenuEntry::Choice { .. } => CHOICE_HEIGHT,
                            MenuEntry::Item { .. } => ITEM_HEIGHT,
                        })
                        .collect::<Vec<_>>(),
                    0.0,
                );
                for (i, entry) in menu.items.iter().enumerate() {
                    match entry {
                        MenuEntry::Separator => panel = panel.child(separator(rows[i].height)),
                        MenuEntry::Choice { label, options } => {
                            panel = panel.child(choice_row(idx, i, rows[i].height, label, options))
                        }
                        MenuEntry::Item {
                            label,
                            disabled,
                            shortcut,
                            on_click,
                        } => {
                            let on_click = on_click.clone();
                            let disabled = *disabled;
                            let highlighted = highlight == Some(i) && !disabled;
                            let this = this.clone();
                            panel = panel.child(
                                div()
                                    .id(("menu-bar-item", idx * 1000 + i))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .h(px(rows[i].height))
                                    .px(theme::rem(1.0))
                                    .text_size(theme::fs_sm())
                                    .line_height(gpui::relative(1.2))
                                    .whitespace_nowrap()
                                    .text_color(rgb_hex(if disabled {
                                        theme::TEXT_DISABLED
                                    } else {
                                        theme::TEXT
                                    }))
                                    .when(disabled, |d| d.cursor_not_allowed())
                                    .when(!disabled, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgb_hex(theme::BG_MENU_HOVER))
                                                    .text_color(rgb_hex(theme::TEXT_MENU_HOVER))
                                            })
                                            .when(highlighted, |d| {
                                                d.bg(rgb_hex(theme::BG_MENU_HOVER))
                                                    .text_color(rgb_hex(theme::TEXT_MENU_HOVER))
                                            })
                                            .on_click(move |_, window, cx| {
                                                // Run the item, then close the menu.
                                                on_click(window, cx);
                                                this.update(cx, |bar, cx| bar.close(cx));
                                            })
                                    })
                                    .child(label.clone())
                                    .when_some(shortcut.clone(), |d, hint| {
                                        d.child(
                                            div()
                                                .flex_1()
                                                .min_w(theme::rem(2.0))
                                                .into_any_element(),
                                        )
                                        .child(div().opacity(0.6).child(hint))
                                    }),
                            );
                        }
                    }
                }
                cell = cell.child(panel);
            }
            menus = menus.child(cell);
        }

        let bar_bounds = self.bar_bounds.clone();
        let panel_bounds = self.panel_bounds.clone();
        let outside = {
            let this = this.clone();
            canvas(
                {
                    let bar_bounds = bar_bounds.clone();
                    move |bounds, _, _| bar_bounds.set(bounds)
                },
                move |_, _, window, _| {
                    let (bar, panel, this) =
                        (bar_bounds.clone(), panel_bounds.clone(), this.clone());
                    // Close on a press anywhere but the bar and its panel.
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Capture
                            && !bar.get().contains(&ev.position)
                            && !panel.get().contains(&ev.position)
                        {
                            this.update(cx, |bar, cx| bar.close(cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        };

        let right = self.right.clone().map(|f| {
            div()
                .flex()
                .items_center()
                .pl(theme::rem(0.5))
                .child(f(window, cx))
        });

        deferred(
            div()
                .id("menu-bar")
                .relative()
                .track_focus(&self.focus)
                .flex()
                .flex_row()
                .items_stretch()
                .flex_none()
                .w_full()
                .bg(rgb_hex(theme::BG_APP))
                .border_b_1()
                .border_color(rgb_hex(theme::INSPECTOR_RULE))
                .text_size(theme::fs_base())
                .on_key_down(
                    cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)),
                )
                .child(outside)
                .child(menus)
                .children(right),
        )
        .with_priority(MENU_BAR_PRIORITY)
    }
}

fn inset_ring() -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: rgb_hex(theme::ACCENT_FOCUS),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: true,
    }
}

/// Icon button of the menu bar: transparent, `#bbb` glyph, `0.25rem 0.5rem` padding,
/// 3px radius; hover `#2a2a2a` / `#fff`; focus outline 1px `#5a8` inside.
#[derive(IntoElement)]
pub struct MenuBarIconButton {
    id: ElementId,
    child: Option<AnyElement>,
    icon: Option<(IconName, Pixels)>,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl MenuBarIconButton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            child: None,
            icon: None,
            tooltip: None,
            on_click: None,
        }
    }

    /// The glyph, tinted `#bbb` and `#fff` on hover (an `icon_inherit` SVG child would
    /// paint nothing: gpui SVGs do not inherit the text colour).
    pub fn icon(mut self, name: IconName, size: Pixels) -> Self {
        self.icon = Some((name, size));
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for MenuBarIconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let group: SharedString = format!("menu-icon-button-{}", self.id).into();
        let mut el = div()
            .id(self.id)
            .group(group.clone())
            .track_focus(&focus.clone().tab_stop(true))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .px(theme::rem(0.5))
            .py(theme::rem(0.25))
            .rounded(px(theme::RADIUS_SM))
            .line_height(gpui::relative(0.0001))
            .text_color(rgb_hex(theme::TEXT_ICON))
            .cursor_pointer()
            .hover(|s| {
                s.bg(rgb_hex(theme::BG_BUTTON_HOVER))
                    .text_color(rgb_hex(theme::TEXT_STRONG))
            })
            .focus_visible(|s| focus_ring_style(s, focus_ring_shadows()))
            .when_some(self.icon, |d, (name, size)| {
                d.child(
                    icon_inherit(name, size)
                        .text_color(rgb_hex(theme::TEXT_ICON))
                        .group_hover(group, |s| s.text_color(rgb_hex(theme::TEXT_STRONG))),
                )
            })
            .children(self.child);
        if let Some(f) = self.on_click {
            el = el.on_click(move |e, w, cx| f(e, w, cx));
        }
        if let Some(text) = self.tooltip {
            el = el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx));
        }
        el
    }
}

/// Update button of the menu bar: the quiet accent pill (`#9fe0c4` on transparent, 1px `#4a8`
/// border, 3px radius, `0.1rem 0.6rem`, 0.75rem, line-height 1.4, right margin
/// `0.35rem`); hover `#232a27` / `#bff0d9`.
#[derive(IntoElement)]
pub struct MenuBarUpdateButton {
    id: ElementId,
    label: SharedString,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl MenuBarUpdateButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            tooltip: None,
            on_click: None,
        }
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for MenuBarUpdateButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let mut el = div()
            .id(self.id)
            .track_focus(&focus.clone().tab_stop(true))
            .flex_none()
            .self_center()
            .mr(theme::rem(0.35))
            .px(theme::rem(0.6))
            .py(theme::rem(0.1))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .border_color(rgb_hex(theme::ACCENT))
            .text_size(theme::rem(0.75))
            .line_height(gpui::relative(1.4))
            .text_color(rgb_hex(theme::ACCENT_TEXT))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|s| {
                s.bg(rgb_hex(theme::ACCENT_HOVER_BG))
                    .text_color(rgb_hex(theme::ACCENT_TEXT_HOVER))
            })
            .focus_visible(|s| focus_ring_style(s, focus_ring_shadows()))
            .child(self.label);
        if let Some(f) = self.on_click {
            el = el.on_click(move |e, w, cx| f(e, w, cx));
        }
        if let Some(text) = self.tooltip {
            el = el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx));
        }
        el
    }
}
