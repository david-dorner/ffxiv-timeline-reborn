//! The selectable text buttons of the editor (view switch, row-size presets...).
//!
//! 24px high, `0 0.55rem` padding, 0.72rem text, 3px radius, `#2a2a2a` fill,
//! `#444` border, `#ddd` text; hover `#353535` / `#555`; selected `#353535`
//! fill, `#888` border, `#fff` text and a 1px white inset ring (it wins over hover).
//! No transition. Focus is the default focus ring.

use std::rc::Rc;

use gpui::{
    div, point, prelude::*, px, AnyElement, App, BoxShadow, ClickEvent, ElementId, IntoElement,
    ParentElement, RenderOnce, SharedString, Window,
};
use gpui_component::tooltip::Tooltip;

use super::{
    buttons::ButtonSize,
    focus::{focus_ring_shadows, focus_ring_style},
    theme::{self, rgb_hex},
};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One toolbar toggle button.
#[derive(IntoElement)]
pub struct ToolbarToggle {
    id: ElementId,
    label: SharedString,
    selected: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl ToolbarToggle {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            tooltip: None,
            on_click: None,
        }
    }

    /// Whether the toggle is selected.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// A hover tooltip.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

fn selected_shadow() -> BoxShadow {
    // A 1px white inset ring.
    BoxShadow {
        color: rgb_hex(theme::TEXT_STRONG),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        // Painted under the 1px border, so the visible ring is the 1px inside it.
        spread_radius: px(2.),
        inset: true,
    }
}

impl RenderOnce for ToolbarToggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let selected = self.selected;
        let mut focus_shadows = focus_ring_shadows();
        if selected {
            focus_shadows.insert(0, selected_shadow());
        }
        let mut el = div()
            .id(self.id)
            .track_focus(&focus.clone().tab_stop(true))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(theme::TOGGLE_HEIGHT))
            .px(theme::rem(0.55))
            .rounded(px(theme::RADIUS_SM))
            .border_1()
            .text_size(theme::fs_xs())
            .line_height(theme::line_height(0.0, 0.72))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(rgb_hex(theme::BG_BUTTON_HOVER))
                    .border_color(rgb_hex(theme::TOGGLE_SELECTED_BORDER))
                    .text_color(rgb_hex(theme::TEXT_STRONG))
                    .shadow(vec![selected_shadow()])
            })
            .when(!selected, |d| {
                d.bg(rgb_hex(theme::BG_BUTTON))
                    .border_color(rgb_hex(theme::BORDER_FIELD))
                    .text_color(rgb_hex(theme::TEXT_TOGGLE))
                    .hover(|s| {
                        s.bg(rgb_hex(theme::BG_BUTTON_HOVER))
                            .border_color(rgb_hex(theme::BORDER_STRONG))
                    })
            })
            .focus_visible(move |s| focus_ring_style(s, focus_shadows))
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

/// The editor view-toggle bar that holds the toggles (`0.4rem 0.75rem` padding,
/// `0.25rem` gap, `#1c1c1c` fill, 1px `#333` bottom border).
pub fn editor_view_toggle_bar(children: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::rem(0.25))
        .px(theme::rem(0.75))
        .py(theme::rem(0.4))
        .bg(rgb_hex(theme::BG_POPOVER))
        .border_b_1()
        .border_color(rgb_hex(theme::BORDER))
        .children(children)
}

/// A segmented control: every option is visible and the selected one is filled.
///
/// Use it for every setting with a fixed set of values (`Shown | Hidden`, `All | Group
/// only`, `First | All`, `Top | Interleaved | Bottom`) instead of a button that flips and
/// looks "unselected" for the default. Sizes: [`ButtonSize::Compact`] is 24px high with
/// 0.72rem text, [`ButtonSize::Regular`] 28px with 0.85rem. Colours are those of the
/// selected [`ToolbarToggle`]: `#353535` fill, `#888` border, white text, 1px inset ring.
/// [`ToolbarToggle`] itself is for independent multi-select chips.
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: Vec<SharedString>,
    selected: usize,
    size: ButtonSize,
    tooltip: Option<SharedString>,
    on_select: Option<SelectHandler>,
}

type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

impl Segmented {
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
    ) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(Into::into).collect(),
            selected,
            size: ButtonSize::Compact,
            tooltip: None,
            on_select: None,
        }
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// A hover tooltip on every segment.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Called with the index of the clicked option (also for the selected one).
    pub fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let last = self.options.len().saturating_sub(1);
        let selected = self.selected;
        let size = self.size;
        let mut row = div().id(self.id.clone()).flex().flex_none().items_center();
        for (i, label) in self.options.into_iter().enumerate() {
            let is_selected = i == selected;
            let seg_id = SharedString::from(format!("{}-seg-{i}", self.id));
            let focus = window
                .use_keyed_state((ElementId::from(seg_id.clone()), "focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone();
            let mut focus_shadows = focus_ring_shadows();
            if is_selected {
                focus_shadows.insert(0, selected_shadow());
            }
            // Neighbouring segments share one border line: a segment draws its left
            // line when it is first or selected, its right line when it is last or the
            // next one is not selected.
            let left = i == 0 || is_selected;
            let right = i == last || i + 1 != selected;
            let mut seg = div()
                .id(seg_id)
                .track_focus(&focus.tab_stop(true))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(px(size.height()))
                .px(theme::rem(0.55))
                .border_t_1()
                .border_b_1()
                .when(left, |d| d.border_l_1())
                .when(right, |d| d.border_r_1())
                .when(i == 0, |d| d.rounded_l(px(theme::RADIUS_SM)))
                .when(i == last, |d| d.rounded_r(px(theme::RADIUS_SM)))
                .text_size(theme::rem(size.font()))
                .line_height(theme::line_height(0.0, size.font()))
                .whitespace_nowrap()
                .cursor_pointer()
                .when(is_selected, |d| {
                    d.bg(rgb_hex(theme::BG_BUTTON_HOVER))
                        .border_color(rgb_hex(theme::TOGGLE_SELECTED_BORDER))
                        .text_color(rgb_hex(theme::TEXT_STRONG))
                        .shadow(vec![selected_shadow()])
                })
                .when(!is_selected, |d| {
                    d.bg(rgb_hex(theme::BG_BUTTON))
                        .border_color(rgb_hex(theme::BORDER_FIELD))
                        .text_color(rgb_hex(theme::TEXT_TOGGLE))
                        .hover(|s| {
                            s.bg(rgb_hex(theme::BG_BUTTON_HOVER))
                                .border_color(rgb_hex(theme::BORDER_STRONG))
                        })
                })
                .focus_visible(move |s| focus_ring_style(s, focus_shadows))
                .child(label);
            if let Some(f) = self.on_select.clone() {
                seg = seg.on_click(move |_, w, cx| f(i, w, cx));
            }
            if let Some(text) = self.tooltip.clone() {
                seg = seg.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx));
            }
            row = row.child(seg);
        }
        row
    }
}
