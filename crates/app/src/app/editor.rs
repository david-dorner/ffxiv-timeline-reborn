//! The three-column editor layout (left sidebar, main with the Canvas / Simple toggle,
//! right sidebar) and its selection keyboard shortcuts.
//!
//! Layout: columns of 280px, flexible and 260px by default; the sidebars use the popover
//! background with a 1px border on their inner edge, the left one scrolls (padding
//! `0.75rem 1rem`). Dragging an inner edge resizes a sidebar; the widths are app settings.
//!
//! Keyboard (an app-level keystroke interceptor owned by this view so it only exists
//! while a timeline is open):
//! Ctrl/Cmd+Z undo, Ctrl/Cmd+Y and Ctrl/Cmd+Shift+Z redo, Ctrl/Cmd+C / X / V copy, cut and
//! paste the selected placement, Delete removes it, Escape deselects. All skipped while a
//! text input has the focus and while a popover-mode `TargetPicker` is open; an open modal
//! does not stop them. Ctrl/Cmd+S, Shift+S, O and N run the file operations, also from a
//! text field, but not under a modal. [`SHORTCUTS`] feeds the help modal.

use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Context, CursorStyle, DispatchPhase, Entity,
    IntoElement, KeystrokeEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render,
    ScrollHandle, Subscription, Window, WindowId,
};

use ffxiv_timeline_core::{
    logic::view_state::EditorView,
    prefs::app_settings::{AppSetting, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH},
    state::timeline_store::SelectedKind,
};

use super::{file_ops, state::AppState};
use crate::ui::{
    canvas::TimelineCanvas,
    fields::{is_text_editing_in, run_after_commit},
    panels::{
        boss_abilities::BossAbilityPanel, boss_inspector::BossInspectorPanel,
        conflicts::ConflictsPanel, mit_inspector::MitInspectorPanel, phases::PhasesPanel,
    },
    scrollbar::classic_scrollbars,
    shared::observe_state,
    simple_grid::SimpleTimelineGrid,
    theme::{self, rgb_hex},
    toggle::{editor_view_toggle_bar, Segmented},
};

/// Which sidebar an edge drag resizes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// A sidebar edge drag in progress: the pointer x and the sidebar width at the press.
#[derive(Clone, Copy)]
struct Resize {
    side: Side,
    start_x: f32,
    start_w: f32,
}

/// The width the centre column keeps while a sidebar is dragged wider.
const MIN_MAIN_WIDTH: f32 = 380.0;
/// Width of the grab strip centred on a sidebar's inner edge.
const GRAB_WIDTH: f32 = 6.0;

/// The new width of the sidebar being dragged: `start_w` moved by the pointer travel `dx`
/// (right for the left sidebar, left for the right one), within the setting limits and
/// leaving the centre column `MIN_MAIN_WIDTH` of the `window_w`.
fn dragged_width(side: Side, start_w: f32, dx: f32, window_w: f32, other_w: f32) -> f32 {
    let wanted = match side {
        Side::Left => start_w + dx,
        Side::Right => start_w - dx,
    };
    let (min, max) = (SIDEBAR_MIN_WIDTH as f32, SIDEBAR_MAX_WIDTH as f32);
    wanted
        .min(max.min(window_w - other_w - MIN_MAIN_WIDTH))
        .max(min)
}

pub struct TimelineEditor {
    state: Entity<AppState>,
    phases: Entity<PhasesPanel>,
    boss_abilities: Entity<BossAbilityPanel>,
    /// The left sidebar's scroll position (the Boss panel scrolls a selected row into view).
    sidebar_scroll: ScrollHandle,
    mit_inspector: Entity<MitInspectorPanel>,
    boss_inspector: Entity<BossInspectorPanel>,
    conflicts: Entity<ConflictsPanel>,
    /// Created only while the Canvas view is selected (the other view is dropped when the selection changes).
    canvas: Option<Entity<TimelineCanvas>>,
    /// Created only while the Simple view is selected.
    simple: Option<Entity<SimpleTimelineGrid>>,
    resize: Option<Resize>,
    _subs: Vec<Subscription>,
}

impl TimelineEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        let window_id = window.window_handle().window_id();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            handle_key(window_id, event, window, cx);
        });
        let sidebar_scroll = ScrollHandle::new();
        let boss_abilities = cx.new(|cx| BossAbilityPanel::new(window, cx));
        boss_abilities
            .read(cx)
            .scroll()
            .set_handle(sidebar_scroll.clone());
        Self {
            state,
            phases: cx.new(|cx| PhasesPanel::new(window, cx)),
            boss_abilities,
            sidebar_scroll,
            mit_inspector: cx.new(|cx| MitInspectorPanel::new(window, cx)),
            boss_inspector: cx.new(|cx| BossInspectorPanel::new(window, cx)),
            conflicts: cx.new(|cx| ConflictsPanel::new(window, cx)),
            canvas: None,
            simple: None,
            resize: None,
            _subs: vec![sub, keys],
        }
    }

    /// The Canvas / Simple toggle bar.
    fn view_toggle(&self, view: EditorView) -> AnyElement {
        const VIEWS: [EditorView; 2] = [EditorView::Canvas, EditorView::Simple];
        let state = self.state.clone();
        editor_view_toggle_bar([Segmented::new(
            "view",
            ["Canvas", "Simple"],
            usize::from(view == EditorView::Simple),
        )
        .on_select(move |i, _, cx| {
            state.update(cx, |s, cx| {
                s.update_view(cx, |v| v.editor_view.set_view(VIEWS[i]));
            });
        })
        .into_any_element()])
        .into_any_element()
    }
}

fn sidebar_overflows(handle: &ScrollHandle) -> bool {
    f32::from(handle.max_offset().y).abs() > 0.5
}

impl TimelineEditor {
    /// The left sidebar. The scrollbar track is kept out of the content box, so the right
    /// padding grows by the track width once the content overflows (the scrollbar itself
    /// is drawn as an overlay).
    fn sidebar(&self, width: f32) -> impl IntoElement {
        let overflows = sidebar_overflows(&self.sidebar_scroll);
        // The scroll extent is only known after layout: draw once more when it flips.
        let handle = self.sidebar_scroll.clone();
        let settle = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if sidebar_overflows(&handle) != overflows {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .id("editor-sidebar")
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .border_r_1()
            .border_color(rgb_hex(theme::BORDER))
            .bg(rgb_hex(theme::BG_POPOVER))
            .child(
                div()
                    .id("editor-sidebar-scroll")
                    .flex()
                    .flex_col()
                    .size_full()
                    .pl(theme::rem(1.0))
                    .pr(px(theme::REM
                        + if overflows {
                            theme::SCROLLBAR_WIDTH
                        } else {
                            0.0
                        }))
                    .py(theme::rem(0.75))
                    .overflow_y_scroll()
                    .track_scroll(&self.sidebar_scroll)
                    .child(self.phases.clone())
                    .child(self.boss_abilities.clone()),
            )
            .child(settle)
            .when(overflows, |d| {
                d.child(classic_scrollbars(
                    "editor-sidebar-bar",
                    &self.sidebar_scroll,
                    true,
                    false,
                ))
            })
    }
}

impl TimelineEditor {
    /// The grab strip on a sidebar's inner edge (`width` is that sidebar's width).
    fn grab(&self, side: Side, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let strip = div()
            .id(match side {
                Side::Left => "editor-left-grab",
                Side::Right => "editor-right-grab",
            })
            .absolute()
            .top_0()
            .h_full()
            .w(px(GRAB_WIDTH))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|s| s.bg(rgb_hex(theme::ACCENT).opacity(0.45)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.resize = Some(Resize {
                        side,
                        start_x: f32::from(ev.position.x),
                        start_w: width,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        match side {
            Side::Left => strip.left(px(width - GRAB_WIDTH / 2.0)),
            Side::Right => strip.right(px(width - GRAB_WIDTH / 2.0)),
        }
    }

    /// While an edge is dragged: a layer over the editor that keeps the resize cursor and
    /// follows the pointer until the button is released.
    fn drag_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .size_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event({
                            let view = view.clone();
                            move |ev: &MouseMoveEvent, phase, window, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                view.update(cx, |this, cx| {
                                    if ev.pressed_button == Some(MouseButton::Left) {
                                        this.drag_to(f32::from(ev.position.x), window, cx);
                                    } else {
                                        this.resize = None;
                                        cx.notify();
                                    }
                                });
                            }
                        });
                        window.on_mouse_event({
                            let view = view.clone();
                            move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    view.update(cx, |this, cx| {
                                        this.resize = None;
                                        cx.notify();
                                    });
                                }
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }

    /// Resizes the dragged sidebar for a pointer at window x `x`.
    fn drag_to(&mut self, x: f32, window: &Window, cx: &mut Context<Self>) {
        let Some(r) = self.resize else { return };
        let settings = self.state.read(cx).app_settings();
        let other = match r.side {
            Side::Left => settings.right_sidebar_width,
            Side::Right => settings.left_sidebar_width,
        } as f32;
        let width = dragged_width(
            r.side,
            r.start_w,
            x - r.start_x,
            f32::from(window.viewport_size().width),
            other,
        );
        let option = match r.side {
            Side::Left => AppSetting::LeftSidebarWidth(f64::from(width)),
            Side::Right => AppSetting::RightSidebarWidth(f64::from(width)),
        };
        self.state.update(cx, |s, cx| {
            s.update_app_settings(cx, |store| store.set_option(option));
        });
    }
}

impl Render for TimelineEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("TimelineEditor");
        let view = self.state.read(cx).view().editor_view.view;
        let content: AnyElement = match view {
            EditorView::Canvas => {
                self.simple = None;
                let canvas = self
                    .canvas
                    .get_or_insert_with(|| cx.new(|cx| TimelineCanvas::new(window, cx)))
                    .clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(canvas)
                    .into_any_element()
            }
            EditorView::Simple => {
                self.canvas = None;
                let simple = self
                    .simple
                    .get_or_insert_with(|| cx.new(|cx| SimpleTimelineGrid::new(window, cx)))
                    .clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(simple)
                    .into_any_element()
            }
        };
        let toggle = self.view_toggle(view);
        let settings = self.state.read(cx).app_settings();
        let (left_w, right_w) = (
            settings.left_sidebar_width as f32,
            settings.right_sidebar_width as f32,
        );
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.sidebar(left_w))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(toggle)
                    .child(content),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(right_w))
                    .h_full()
                    .min_h_0()
                    .border_l_1()
                    .border_color(rgb_hex(theme::BORDER))
                    .bg(rgb_hex(theme::BG_POPOVER))
                    .child(self.mit_inspector.clone())
                    .child(self.boss_inspector.clone())
                    .child(self.conflicts.clone()),
            )
            .child(self.grab(Side::Left, left_w, cx))
            .child(self.grab(Side::Right, right_w, cx))
            .when(self.resize.is_some(), |d| d.child(self.drag_layer(cx)))
    }
}

/// What a keystroke does in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Save,
    SaveAs,
    Open,
    New,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    DeleteSelected,
    Deselect,
}

impl KeyAction {
    /// Chords that run a file operation: they also work while a text field has the focus.
    fn is_file_op(self) -> bool {
        matches!(
            self,
            KeyAction::Save | KeyAction::SaveAs | KeyAction::Open | KeyAction::New
        )
    }
}

/// One row of the Keyboard Shortcuts list. `action` ties the row to a binding handled by
/// [`decide_key`]; rows for mouse gestures have none.
pub struct Shortcut {
    /// Only read by the test that keeps this table and the bindings in step.
    #[cfg_attr(not(test), allow(dead_code))]
    pub action: Option<KeyAction>,
    pub group: &'static str,
    pub keys: &'static str,
    pub description: &'static str,
}

const fn bound(
    action: KeyAction,
    group: &'static str,
    keys: &'static str,
    description: &'static str,
) -> Shortcut {
    Shortcut {
        action: Some(action),
        group,
        keys,
        description,
    }
}

const fn gesture(group: &'static str, keys: &'static str, description: &'static str) -> Shortcut {
    Shortcut {
        action: None,
        group,
        keys,
        description,
    }
}

/// Every shortcut, in the order the help modal lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    bound(KeyAction::Save, "File", "Ctrl+S", "Save"),
    bound(KeyAction::SaveAs, "File", "Ctrl+Shift+S", "Save As"),
    bound(KeyAction::Open, "File", "Ctrl+O", "Open a file"),
    bound(KeyAction::New, "File", "Ctrl+N", "New timeline"),
    bound(KeyAction::Undo, "Edit", "Ctrl+Z", "Undo"),
    bound(KeyAction::Redo, "Edit", "Ctrl+Y / Ctrl+Shift+Z", "Redo"),
    bound(
        KeyAction::Copy,
        "Edit",
        "Ctrl+C",
        "Copy the selected placement",
    ),
    bound(
        KeyAction::Cut,
        "Edit",
        "Ctrl+X",
        "Cut the selected placement",
    ),
    bound(
        KeyAction::Paste,
        "Edit",
        "Ctrl+V",
        "Paste, 1 s after the copied placement",
    ),
    bound(
        KeyAction::DeleteSelected,
        "Edit",
        "Delete",
        "Remove the selected placement",
    ),
    bound(
        KeyAction::Deselect,
        "Edit",
        "Esc",
        "Deselect, close a dialog, or revert a text field",
    ),
    gesture(
        "Canvas",
        "Ctrl / Alt + wheel",
        "Zoom the timeline in and out, centered on the cursor.",
    ),
    gesture("Canvas", "Shift + wheel", "Scroll sideways."),
    gesture("Canvas", "Enter / Space", "Activate the focused item."),
];

/// The context a keystroke is judged in.
struct KeyContextFlags {
    /// A text input has the focus.
    editing: bool,
    /// A popover-mode `TargetPicker` is open.
    popover_picker_open: bool,
    /// A modal covers the window.
    modal_open: bool,
    has_selection: bool,
    has_clipboard: bool,
}

/// What a keystroke does in the current context, as a pure decision.
fn decide_key(ks: &gpui::Keystroke, ctx: &KeyContextFlags) -> Option<KeyAction> {
    let key = ks.key.to_lowercase();
    let shift = ks.modifiers.shift;
    // Excludes Alt so AltGr chords are not hijacked.
    if (ks.modifiers.control || ks.modifiers.platform) && !ks.modifiers.alt {
        let chord = match (key.as_str(), shift) {
            ("s", false) => Some(KeyAction::Save),
            ("s", true) => Some(KeyAction::SaveAs),
            ("o", false) => Some(KeyAction::Open),
            ("n", false) => Some(KeyAction::New),
            ("z", false) => Some(KeyAction::Undo),
            ("y", _) | ("z", true) => Some(KeyAction::Redo),
            ("c", false) if ctx.has_selection => Some(KeyAction::Copy),
            ("x", false) if ctx.has_selection => Some(KeyAction::Cut),
            ("v", false) if ctx.has_clipboard => Some(KeyAction::Paste),
            _ => None,
        };
        if let Some(action) = chord {
            // File chords commit a focused field first; the rest leave text editing alone.
            let allowed = if action.is_file_op() {
                !ctx.modal_open
            } else {
                !ctx.editing && !ctx.popover_picker_open
            };
            return allowed.then_some(action);
        }
    }
    if ctx.editing || ctx.popover_picker_open || !ctx.has_selection {
        return None;
    }
    match key.as_str() {
        "delete" => Some(KeyAction::DeleteSelected),
        "escape" => Some(KeyAction::Deselect),
        _ => None,
    }
}

/// The app-level keystroke interceptor.
fn handle_key(window_id: WindowId, event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    if window.window_handle().window_id() != window_id {
        return;
    }
    let state = AppState::get(cx);
    let selected = state.read(cx).selected_instance().cloned();
    let ctx = KeyContextFlags {
        editing: is_text_editing_in(&event.context_stack),
        popover_picker_open: state.read(cx).popover_picker_open(),
        modal_open: state.read(cx).modal_layer_open(),
        has_selection: selected.is_some(),
        has_clipboard: state.read(cx).has_clipboard(),
    };
    let Some(action) = decide_key(&event.keystroke, &ctx) else {
        return;
    };
    if action.is_file_op() {
        // A focused field commits its draft first, then the operation runs.
        let run: fn(&mut Window, &mut App) = match action {
            KeyAction::Save => file_ops::save_timeline,
            KeyAction::SaveAs => file_ops::save_timeline_as,
            KeyAction::Open => file_ops::open_timeline,
            _ => file_ops::new_timeline,
        };
        run_after_commit(window, cx, run);
        cx.stop_propagation();
        return;
    }
    state.update(cx, |s, cx| match action {
        KeyAction::Undo => {
            s.undo(cx);
        }
        KeyAction::Redo => {
            s.redo(cx);
        }
        KeyAction::Copy => {
            s.copy_selected(cx);
        }
        KeyAction::Cut => s.cut_selected(cx),
        KeyAction::Paste => s.paste_clipboard(cx),
        KeyAction::DeleteSelected => {
            if let Some(sel) = selected {
                match sel.kind {
                    SelectedKind::Boss => {
                        s.edit(cx, |store, _| store.remove_boss_ability_instance(&sel.id))
                    }
                    SelectedKind::Mit => {
                        s.edit(cx, |store, _| store.remove_mitigation_instance(&sel.id))
                    }
                }
            }
        }
        KeyAction::Deselect => s.deselect_instance(cx),
        _ => {}
    });
    // Escape and Delete stay with the focused element; the chords are consumed.
    if !matches!(action, KeyAction::DeleteSelected | KeyAction::Deselect) {
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn sidebar_drag_follows_the_pointer_within_limits() {
        // The left sidebar grows with a rightward drag, the right one with a leftward drag.
        assert_eq!(dragged_width(Side::Left, 280.0, 40.0, 1600.0, 260.0), 320.0);
        assert_eq!(
            dragged_width(Side::Right, 260.0, 40.0, 1600.0, 280.0),
            220.0
        );
        assert_eq!(
            dragged_width(Side::Right, 260.0, -60.0, 1600.0, 280.0),
            320.0
        );
        // Never outside the setting limits.
        assert_eq!(
            dragged_width(Side::Left, 280.0, -500.0, 1600.0, 260.0),
            220.0
        );
        assert_eq!(
            dragged_width(Side::Left, 280.0, 900.0, 2400.0, 260.0),
            480.0
        );
        // The centre column keeps its minimum width in a narrow window.
        assert_eq!(
            dragged_width(Side::Left, 280.0, 300.0, 1000.0, 260.0),
            360.0
        );
        assert_eq!(dragged_width(Side::Left, 280.0, 300.0, 700.0, 260.0), 220.0);
    }

    fn ks(key: &str, control: bool, shift: bool, alt: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                shift,
                alt,
                ..Default::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    const FREE: KeyContextFlags = KeyContextFlags {
        editing: false,
        popover_picker_open: false,
        modal_open: false,
        has_selection: true,
        has_clipboard: true,
    };

    #[test]
    fn undo_redo_chords() {
        assert_eq!(
            decide_key(&ks("z", true, false, false), &FREE),
            Some(KeyAction::Undo)
        );
        assert_eq!(
            decide_key(&ks("y", true, false, false), &FREE),
            Some(KeyAction::Redo)
        );
        assert_eq!(
            decide_key(&ks("z", true, true, false), &FREE),
            Some(KeyAction::Redo)
        );
        // AltGr (Ctrl+Alt) is not hijacked; a bare Z is not undo.
        assert_eq!(decide_key(&ks("z", true, false, true), &FREE), None);
        assert_eq!(decide_key(&ks("z", false, false, false), &FREE), None);
    }

    #[test]
    fn the_platform_key_is_a_chord_modifier_like_control() {
        let cmd = |key: &str, shift: bool, alt: bool| Keystroke {
            modifiers: Modifiers {
                platform: true,
                shift,
                alt,
                ..Default::default()
            },
            key: key.to_string(),
            key_char: None,
        };
        assert_eq!(
            decide_key(&cmd("z", false, false), &FREE),
            Some(KeyAction::Undo)
        );
        assert_eq!(
            decide_key(&cmd("y", false, false), &FREE),
            Some(KeyAction::Redo)
        );
        assert_eq!(
            decide_key(&cmd("z", true, false), &FREE),
            Some(KeyAction::Redo)
        );
        assert_eq!(decide_key(&cmd("z", false, true), &FREE), None);
    }

    #[test]
    fn keys_are_matched_case_insensitively_and_redo_ignores_shift_on_y() {
        assert_eq!(
            decide_key(&ks("Z", true, false, false), &FREE),
            Some(KeyAction::Undo)
        );
        assert_eq!(
            decide_key(&ks("Z", true, true, false), &FREE),
            Some(KeyAction::Redo)
        );
        assert_eq!(
            decide_key(&ks("y", true, true, false), &FREE),
            Some(KeyAction::Redo)
        );
        assert_eq!(
            decide_key(&ks("Y", true, false, false), &FREE),
            Some(KeyAction::Redo)
        );
    }

    #[test]
    fn chord_table() {
        use KeyAction::*;
        let table = [
            ("s", false, Some(Save)),
            ("s", true, Some(SaveAs)),
            ("o", false, Some(Open)),
            ("n", false, Some(New)),
            ("c", false, Some(Copy)),
            ("x", false, Some(Cut)),
            ("v", false, Some(Paste)),
            ("o", true, None),
            ("n", true, None),
            ("c", true, None),
            ("x", true, None),
            ("v", true, None),
            ("a", false, None),
        ];
        for (key, shift, expected) in table {
            assert_eq!(
                decide_key(&ks(key, true, shift, false), &FREE),
                expected,
                "ctrl{}+{key}",
                if shift { "+shift" } else { "" }
            );
            // AltGr (Ctrl+Alt) never triggers a chord.
            assert_eq!(decide_key(&ks(key, true, shift, true), &FREE), None);
            // The platform key works like Control.
            let cmd = Keystroke {
                modifiers: Modifiers {
                    platform: true,
                    shift,
                    ..Default::default()
                },
                key: key.to_string(),
                key_char: None,
            };
            assert_eq!(decide_key(&cmd, &FREE), expected);
            // A bare letter is typing, not a chord.
            assert_eq!(decide_key(&ks(key, false, shift, false), &FREE), None);
        }
    }

    #[test]
    fn copy_cut_and_paste_need_a_selection_or_a_clipboard() {
        let nothing = KeyContextFlags {
            has_selection: false,
            has_clipboard: false,
            ..FREE
        };
        for key in ["c", "x", "v"] {
            assert_eq!(decide_key(&ks(key, true, false, false), &nothing), None);
        }
        let only_selection = KeyContextFlags {
            has_clipboard: false,
            ..FREE
        };
        assert_eq!(
            decide_key(&ks("c", true, false, false), &only_selection),
            Some(KeyAction::Copy)
        );
        assert_eq!(
            decide_key(&ks("v", true, false, false), &only_selection),
            None
        );
        let only_clipboard = KeyContextFlags {
            has_selection: false,
            ..FREE
        };
        assert_eq!(
            decide_key(&ks("v", true, false, false), &only_clipboard),
            Some(KeyAction::Paste)
        );
        assert_eq!(
            decide_key(&ks("x", true, false, false), &only_clipboard),
            None
        );
    }

    #[test]
    fn file_chords_work_in_text_fields_but_not_under_a_modal() {
        let editing = KeyContextFlags {
            editing: true,
            ..FREE
        };
        assert_eq!(
            decide_key(&ks("s", true, false, false), &editing),
            Some(KeyAction::Save)
        );
        assert_eq!(
            decide_key(&ks("o", true, false, false), &editing),
            Some(KeyAction::Open)
        );
        for key in ["z", "y", "c", "x", "v"] {
            assert_eq!(decide_key(&ks(key, true, false, false), &editing), None);
        }
        let modal = KeyContextFlags {
            modal_open: true,
            ..FREE
        };
        assert_eq!(decide_key(&ks("s", true, false, false), &modal), None);
        assert_eq!(
            decide_key(&ks("z", true, false, false), &modal),
            Some(KeyAction::Undo)
        );
    }

    #[test]
    fn every_key_action_is_listed_in_the_shortcut_table() {
        use KeyAction::*;
        for action in [
            Save,
            SaveAs,
            Open,
            New,
            Undo,
            Redo,
            Copy,
            Cut,
            Paste,
            DeleteSelected,
            Deselect,
        ] {
            // Exhaustive: adding a variant breaks this match until it is listed too.
            match action {
                Save | SaveAs | Open | New | Undo | Redo | Copy | Cut | Paste | DeleteSelected
                | Deselect => {}
            }
            assert!(
                SHORTCUTS.iter().any(|s| s.action == Some(action)),
                "{action:?} missing from SHORTCUTS"
            );
        }
    }

    #[test]
    fn delete_and_escape_ignore_modifiers() {
        for (control, shift, alt) in [
            (false, true, false),
            (true, false, false),
            (false, false, true),
        ] {
            assert_eq!(
                decide_key(&ks("delete", control, shift, alt), &FREE),
                Some(KeyAction::DeleteSelected)
            );
            assert_eq!(
                decide_key(&ks("escape", control, shift, alt), &FREE),
                Some(KeyAction::Deselect)
            );
        }
    }

    #[test]
    fn undo_works_without_a_selection() {
        let ctx = KeyContextFlags {
            has_selection: false,
            ..FREE
        };
        assert_eq!(
            decide_key(&ks("z", true, false, false), &ctx),
            Some(KeyAction::Undo)
        );
    }

    #[test]
    fn delete_and_escape_need_a_selection() {
        assert_eq!(
            decide_key(&ks("delete", false, false, false), &FREE),
            Some(KeyAction::DeleteSelected)
        );
        assert_eq!(
            decide_key(&ks("escape", false, false, false), &FREE),
            Some(KeyAction::Deselect)
        );
        let none = KeyContextFlags {
            has_selection: false,
            ..FREE
        };
        assert_eq!(decide_key(&ks("delete", false, false, false), &none), None);
        assert_eq!(decide_key(&ks("escape", false, false, false), &none), None);
    }

    #[test]
    fn shortcuts_defer_to_text_inputs_and_popover_pickers() {
        for ctx in [
            KeyContextFlags {
                editing: true,
                ..FREE
            },
            KeyContextFlags {
                popover_picker_open: true,
                ..FREE
            },
        ] {
            assert_eq!(decide_key(&ks("z", true, false, false), &ctx), None);
            assert_eq!(decide_key(&ks("delete", false, false, false), &ctx), None);
            assert_eq!(decide_key(&ks("escape", false, false, false), &ctx), None);
        }
    }
}
