//! Draft-commit text fields on top of the kit `Input`.
//!
//! The kit input edits live (every keystroke changes its value). The app's
//! fields (number, timecode and plain text inputs) instead keep a *draft* and
//! commit it on blur / Enter, revert on Escape, and paint red while the draft is
//! complete but out of range. [`DraftField`] adds exactly that behaviour; the
//! editing itself (caret, selection, IME, clipboard, undo) is the kit's
//! [`InputState`].
//!
//! - [`TextField`]     plain string
//! - [`NumberField`]   `parse_numeric_input` (`12,345`, `300k`, `1.5k`)
//! - [`TimecodeField`] `parse_timecode` / `seconds_to_timecode` (`1:30`, `90`, `-0:15`)

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, App, Context, Entity, EventEmitter, Focusable as _, Hsla, IntoElement,
    KeyContext, KeyDownEvent, Render, Subscription, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};

use ffxiv_timeline_core::{
    logic::{
        parse_number::parse_numeric_input,
        timeline_constants::{parse_timecode, seconds_to_timecode},
    },
    util::{format_number, utf16_len},
};

use super::{
    canvas::palette::CanvasPalette,
    focus,
    theme::{self, rgb_hex, rgba_hex},
};

// ─── Look ────────────────────────────────────────────────────────────────────

/// The visual style of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldLook {
    /// Regular form input (modals, wizard, forms): 28px high, `#1a1a1a` fill, `#444`
    /// border, 3px radius, 0.85rem text. `Wizard` is an alias of it.
    Form,
    /// Compact input (sidebars, inline rows, inspectors): 24px high, 0.8rem text,
    /// otherwise like `Form`. `TypeField`, `InstanceTimecode` and `PhaseStart` are
    /// aliases of it that only differ in width.
    Compact,
    /// Roster slot HP input: dark translucent fill, 3.5rem wide, centred bold 0.7rem.
    Dense,
    /// Simple-grid time input: transparent until hover (`#444`) / focus (`#666`).
    Ghost,
    /// Setup wizard fight name: `#1a1a1a` fill, `#444` border, 4px
    /// radius, `0.4rem 0.6rem`, 1rem text, default focus ring.
    Wizard,
    /// Fight name in the app header: transparent, 1.15rem bold; hover and focus show
    /// a `#444` border and a `rgba(255,255,255,.04)` fill (no focus ring).
    FightName,
    /// Phase row name: transparent until hover / focus (`#1a1a1a` fill, `#444` border), 0.8rem,
    /// default focus ring.
    PhaseName,
    /// Phase row start: `#1a1a1a` fill, `#444` border, 0.8rem, right aligned, fills its
    /// grid cell; read-only dims it.
    PhaseStart,
    /// Boss type name: transparent until hover / focus (`#555` border, `#1a1a1a`
    /// fill, no focus ring), 0.9rem semibold, fills its row.
    TypeName,
    /// Boss type fields: `#1a1a1a` fill, `#3a3a3a` border, 0.8rem, fills its row.
    TypeField,
    /// Boss instance timecode: `#141414` fill, `#3a3a3a` border, 0.8rem, 64px wide,
    /// `#e44` border when invalid.
    InstanceTimecode,
    /// Canvas boss lane Start / End: transparent until
    /// hover / focus (no focus ring; border and fill from `CanvasPalette`, set with
    /// [`DraftField::set_hover_colors`] and [`DraftField::set_text_color`]), 3.5rem wide,
    /// centred 0.9rem semibold tabular numbers, `#e44` border and `#ff8a8a` text when invalid.
    BossLength,
}

/// How a field paints keyboard focus.
#[derive(Clone, Copy)]
enum FocusStyle {
    /// The default focus ring, drawn whenever a text control is focused.
    Ring,
    /// A solid outline of the given width and colour at the given offset.
    Outline {
        width: f32,
        colour: theme::Token,
        offset: f32,
    },
    /// No ring; the border colour and background change instead.
    Border,
}

struct LookValues {
    focus: FocusStyle,
    bg: Hsla,
    bg_hover: Hsla,
    bg_focus: Hsla,
    border: Hsla,
    border_hover: Hsla,
    border_focus: Hsla,
    text: Hsla,
    text_focus: Hsla,
    invalid_border: Hsla,
    invalid_text: Hsla,
    pad_x: f32,
    pad_y: f32,
    font: f32,
    width: Option<f32>,
    centered: bool,
    /// Font weight when the look sets one.
    weight: Option<f32>,
    radius: f32,
}

/// Per-look layout facts that do not fit [`LookValues`].
struct Extras {
    /// Fills the available width.
    fill: bool,
    /// Right-aligned text.
    align_right: bool,
    /// Fixed line height in px where the normal line height of the field's font differs
    /// from Segoe UI's (the HP input uses Arial: 12px line at 11.2px).
    line_px: Option<f32>,
    /// Text and border colours while read-only.
    readonly: Option<(Hsla, Hsla)>,
    /// While blurred, a long value is cut with an ellipsis (the input itself clips hard).
    ellipsis: bool,
}

impl FieldLook {
    fn extras(self) -> Extras {
        let plain = Extras {
            fill: false,
            align_right: false,
            line_px: None,
            readonly: None,
            ellipsis: false,
        };
        match self {
            FieldLook::Dense => Extras {
                line_px: Some(12.0),
                ..plain
            },
            FieldLook::PhaseStart => Extras {
                fill: true,
                readonly: Some((
                    rgb_hex(theme::TEXT_ON_DISABLED),
                    rgb_hex(theme::FIELD_READONLY_BORDER),
                )),
                ..plain
            },
            FieldLook::TypeName => Extras {
                fill: true,
                ellipsis: true,
                ..plain
            },
            FieldLook::PhaseName | FieldLook::TypeField => Extras {
                fill: true,
                ..plain
            },
            _ => plain,
        }
    }

    /// The look whose paint this one shares.
    fn canonical(self) -> FieldLook {
        match self {
            FieldLook::Wizard => FieldLook::Form,
            FieldLook::TypeField | FieldLook::InstanceTimecode | FieldLook::PhaseStart => {
                FieldLook::Compact
            }
            other => other,
        }
    }

    /// Fixed height in px of the form and compact families.
    fn height(self) -> Option<f32> {
        match self.canonical() {
            FieldLook::Form => Some(theme::CONTROL_HEIGHT_REGULAR),
            FieldLook::Compact => Some(theme::CONTROL_HEIGHT_COMPACT),
            _ => None,
        }
    }

    fn values(self) -> LookValues {
        let mut v = self.canonical().base_values();
        v.width = match self {
            FieldLook::InstanceTimecode => Some(64.0),
            _ => v.width,
        };
        // These fields never paint an invalid state.
        if matches!(self, FieldLook::TypeField) {
            v.invalid_border = v.border;
            v.invalid_text = v.text;
        }
        v
    }

    fn base_values(self) -> LookValues {
        match self {
            FieldLook::Form => LookValues {
                focus: FocusStyle::Ring,
                bg: rgb_hex(theme::BG_FIELD),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: rgb_hex(theme::BORDER_FIELD),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_FIELD),
                text: rgb_hex(theme::TEXT),
                text_focus: rgb_hex(theme::TEXT),
                invalid_border: rgb_hex(theme::DANGER_BORDER),
                invalid_text: rgb_hex(theme::DANGER_TEXT),
                pad_x: 0.5,
                pad_y: 0.0,
                font: 0.85,
                width: None,
                centered: false,
                weight: None,
                radius: theme::RADIUS_SM,
            },
            FieldLook::Compact => LookValues {
                focus: FocusStyle::Ring,
                bg: rgb_hex(theme::BG_FIELD),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: rgb_hex(theme::BORDER_FIELD),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_FIELD),
                text: rgb_hex(theme::TEXT),
                text_focus: rgb_hex(theme::TEXT),
                invalid_border: rgb_hex(theme::DANGER_BORDER),
                invalid_text: rgb_hex(theme::DANGER_TEXT),
                pad_x: 0.4,
                pad_y: 0.0,
                font: 0.8,
                width: None,
                centered: false,
                weight: None,
                radius: theme::RADIUS_SM,
            },
            FieldLook::Dense => LookValues {
                focus: FocusStyle::Outline {
                    width: 2.0,
                    colour: theme::SELECTION,
                    offset: 1.0,
                },
                bg: rgba_hex(theme::DENSE_FIELD_BG),
                bg_hover: rgba_hex(theme::DENSE_FIELD_BG),
                bg_focus: rgba_hex(theme::DENSE_FIELD_BG),
                border: rgba_hex(theme::DENSE_FIELD_BORDER),
                border_hover: rgba_hex(theme::DENSE_FIELD_BORDER),
                border_focus: rgba_hex(theme::DENSE_FIELD_BORDER),
                text: rgb_hex(theme::TEXT_ON_ROLE),
                text_focus: rgb_hex(theme::TEXT_ON_ROLE),
                invalid_border: rgb_hex(theme::DANGER),
                invalid_text: rgb_hex(theme::DANGER_TEXT_SOFT),
                pad_x: 0.2,
                pad_y: 0.15,
                font: 0.7,
                width: Some(3.5 * theme::REM),
                centered: true,
                weight: Some(600.0),
                radius: theme::RADIUS_SM,
            },
            FieldLook::Ghost => LookValues {
                focus: FocusStyle::Border,
                bg: Hsla::transparent_black(),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: Hsla::transparent_black(),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_EMPHASIS),
                text: rgb_hex(theme::TEXT_ICON),
                text_focus: rgb_hex(theme::TEXT_BRIGHT),
                invalid_border: rgb_hex(theme::DANGER_QUIET_BORDER),
                invalid_text: rgb_hex(theme::DANGER_QUIET_TEXT),
                pad_x: 0.25,
                pad_y: 0.1,
                // The simple grid's 0.8rem, not the 1rem page size.
                font: 0.8,
                width: Some(4.5 * theme::REM),
                centered: false,
                weight: None,
                radius: theme::RADIUS_SM,
            },
            FieldLook::PhaseName => LookValues {
                focus: FocusStyle::Ring,
                bg: Hsla::transparent_black(),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: Hsla::transparent_black(),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_FIELD),
                text: rgb_hex(theme::TEXT),
                text_focus: rgb_hex(theme::TEXT),
                invalid_border: rgb_hex(theme::DANGER_BORDER),
                invalid_text: rgb_hex(theme::DANGER_TEXT),
                pad_x: 0.3,
                pad_y: 0.2,
                font: 0.8,
                width: None,
                centered: false,
                weight: None,
                radius: theme::RADIUS_SM,
            },
            FieldLook::TypeName => LookValues {
                focus: FocusStyle::Border,
                bg: Hsla::transparent_black(),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: Hsla::transparent_black(),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_EMPHASIS),
                text: rgb_hex(theme::TEXT_TYPE_NAME),
                text_focus: rgb_hex(theme::TEXT_TYPE_NAME),
                invalid_border: rgb_hex(theme::DANGER_BORDER),
                invalid_text: rgb_hex(theme::DANGER_TEXT),
                pad_x: 0.3,
                pad_y: 0.2,
                font: 0.9,
                width: None,
                centered: false,
                weight: Some(600.0),
                radius: theme::RADIUS_SM,
            },
            // The panel's number inputs have no invalid style: no red paint.
            FieldLook::FightName => LookValues {
                focus: FocusStyle::Border,
                bg: Hsla::transparent_black(),
                bg_hover: rgb_hex(theme::BG_FIELD),
                bg_focus: rgb_hex(theme::BG_FIELD),
                border: Hsla::transparent_black(),
                border_hover: rgb_hex(theme::BORDER_FIELD),
                border_focus: rgb_hex(theme::BORDER_EMPHASIS),
                text: rgb_hex(theme::TEXT),
                text_focus: rgb_hex(theme::TEXT),
                invalid_border: rgb_hex(theme::DANGER_BORDER),
                invalid_text: rgb_hex(theme::DANGER_TEXT),
                pad_x: 0.3,
                pad_y: 0.1,
                font: 1.15,
                width: None,
                centered: false,
                weight: Some(700.0),
                radius: theme::RADIUS_SM,
            },
            FieldLook::BossLength => {
                let dark = CanvasPalette::of(theme::is_light());
                LookValues {
                    focus: FocusStyle::Border,
                    bg: Hsla::transparent_black(),
                    bg_hover: dark.boss_field_bg,
                    bg_focus: dark.boss_field_bg,
                    border: Hsla::transparent_black(),
                    border_hover: dark.boss_field_border,
                    border_focus: dark.boss_field_border,
                    text: dark.boss_label_text,
                    text_focus: dark.boss_label_text,
                    invalid_border: rgb_hex(theme::DANGER_DENSE),
                    invalid_text: rgb_hex(theme::DANGER_TEXT_BOSS),
                    pad_x: 0.25,
                    pad_y: 0.1,
                    font: 0.9,
                    width: Some(56.0),
                    centered: true,
                    weight: Some(600.0),
                    radius: theme::RADIUS_SM,
                }
            }
            alias => alias.canonical().base_values(),
        }
    }
}

// ─── The draft field ─────────────────────────────────────────────────────────

/// Emitted by [`DraftField`].
#[derive(Clone, Debug, PartialEq)]
pub enum DraftEvent<T> {
    /// The draft parsed to a value different from the current one (blur / Enter).
    Commit(T),
    /// The draft was emptied and `on_clear` is enabled.
    Clear,
}

type Parse<T> = fn(&str) -> Option<T>;
type Format<T> = fn(&T) -> String;
type Validator<T> = Rc<dyn Fn(&T) -> bool>;

/// A draft-commit field over the kit input. See the module docs.
pub struct DraftField<T: Clone + PartialEq + 'static> {
    input: Entity<InputState>,
    value: T,
    parse: Parse<T>,
    /// Text shown while blurred (a formatted display, or the draft text itself).
    display: Format<T>,
    /// Text shown while focused (the raw value); selected on focus.
    raw: Format<T>,
    validate: Option<Validator<T>>,
    invalid: bool,
    allow_clear: bool,
    read_only: bool,
    /// Width in px that replaces the look's (a field that must fit a narrower slot).
    width_override: Option<f32>,
    /// Text colour set by the owner (the ability-colour name fields).
    text_override: Option<Hsla>,
    /// Hover / focus border and fill that replace the look's (an appearance-dependent rule).
    hover_override: Option<(Hsla, Hsla)>,
    bubble_escape: bool,
    /// Escape does nothing (plain inputs without an Escape handler).
    ignore_escape: bool,
    look: FieldLook,
    /// Guards `set_value` calls made by the field itself (no re-entrant events).
    syncing: bool,
    _subs: Vec<Subscription>,
}

impl<T: Clone + PartialEq + 'static> EventEmitter<DraftEvent<T>> for DraftField<T> {}

impl<T: Clone + PartialEq + 'static> DraftField<T> {
    fn build(
        value: T,
        parse: Parse<T>,
        display: Format<T>,
        raw: Format<T>,
        look: FieldLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = display(&value);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let subs = vec![cx.subscribe_in(&input, window, Self::on_input_event)];
        Self {
            input,
            value,
            parse,
            display,
            raw,
            validate: None,
            invalid: false,
            allow_clear: false,
            read_only: false,
            width_override: None,
            text_override: None,
            hover_override: None,
            bubble_escape: false,
            ignore_escape: false,
            look,
            syncing: false,
            _subs: subs,
        }
    }

    /// Live red paint while the draft is complete but fails `validate`
    /// (parse-failure intermediates stay silent). Does not gate the commit.
    pub fn validate(mut self, f: impl Fn(&T) -> bool + 'static) -> Self {
        self.validate = Some(Rc::new(f));
        self
    }

    /// Fix the field's width to `px` instead of the look's.
    pub fn width(mut self, px: f32) -> Self {
        self.width_override = Some(px);
        self
    }

    /// Emit [`DraftEvent::Clear`] instead of reverting when blurred empty.
    pub fn on_clear(mut self) -> Self {
        self.allow_clear = true;
        self
    }

    /// Let Escape reach the parent after reverting the draft (a field inside a modal:
    /// Escape also closes the modal).
    pub fn bubble_escape(mut self) -> Self {
        self.bubble_escape = true;
        self
    }

    /// Escape neither reverts nor blurs and reaches the parent untouched (the wizard
    /// name input).
    pub fn ignore_escape(mut self) -> Self {
        self.ignore_escape = true;
        self
    }

    /// Maximum length: typing and pasting stop at `max` UTF-16 code units (an emoji
    /// is 2). A paste that would overflow is refused whole; text that is already
    /// longer stays.
    pub fn max_length(self, max: usize, cx: &mut Context<Self>) -> Self {
        limit_length(&self.input, max, cx);
        self
    }

    /// Toggles read-only mode; the parent sets it between renders.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only != read_only {
            self.read_only = read_only;
            cx.notify();
        }
    }

    /// An inline text colour that wins over the look's (not over the invalid paint).
    pub fn set_text_color(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.text_override != color {
            self.text_override = color;
            cx.notify();
        }
    }

    /// Replace the look's hover / focus border and fill (the boss lane's light appearance).
    pub fn set_hover_colors(&mut self, border: Hsla, bg: Hsla, cx: &mut Context<Self>) {
        if self.hover_override != Some((border, bg)) {
            self.hover_override = Some((border, bg));
            cx.notify();
        }
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    /// The kit input entity (focus it with `field.read(cx).input().focus_handle(cx)`).
    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// External value change: resync the draft, clear red.
    pub fn set_value(&mut self, value: T, window: &mut Window, cx: &mut Context<Self>) {
        self.value = value;
        self.invalid = false;
        self.show(&(self.display)(&self.value.clone()), window, cx);
        cx.notify();
    }

    /// The parent rejected a commit: paint red, revert the draft.
    pub fn reject(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalid = true;
        let text = (self.display)(&self.value.clone());
        self.show(&text, window, cx);
        cx.notify();
    }

    fn show(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        let text = text.to_string();
        self.input.update(cx, |s, cx| s.set_value(text, window, cx));
        self.syncing = false;
    }

    fn on_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        match event {
            InputEvent::Change => {
                if self.syncing {
                    return;
                }
                let draft = input.read(cx).value();
                self.invalid = match (&self.validate, (self.parse)(&draft)) {
                    (Some(validate), Some(parsed)) => !validate(&parsed),
                    _ => false,
                };
                cx.notify();
            }
            InputEvent::PressEnter { .. } => window.blur(cx),
            InputEvent::Focus => {
                // Fields with a formatted display show the raw value while focused
                // and select it so typing replaces it.
                let raw = (self.raw)(&self.value.clone());
                if raw != (self.display)(&self.value.clone()) {
                    self.show(&raw, window, cx);
                }
                self.input.update(cx, |s, cx| s.select_all(window, cx));
                cx.notify();
            }
            InputEvent::Blur => self.commit(window, cx),
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.input.read(cx).value().to_string();
        let revert = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let text = (this.display)(&this.value.clone());
            this.show(&text, window, cx);
        };
        if self.allow_clear && draft.trim().is_empty() {
            self.invalid = false;
            cx.emit(DraftEvent::Clear);
            revert(self, window, cx);
            cx.notify();
            return;
        }
        match (self.parse)(&draft) {
            None => {
                self.invalid = false;
                revert(self, window, cx);
            }
            Some(parsed) if parsed == self.value => {
                self.invalid = false;
                revert(self, window, cx);
            }
            Some(parsed) => {
                // The parent decides: it calls `set_value` (accepted, possibly
                // clamped) or `reject`. Until then show the old value.
                self.invalid = false;
                cx.emit(DraftEvent::Commit(parsed));
                if self.invalid {
                    return;
                }
                revert(self, window, cx);
            }
        }
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalid = false;
        let text = (self.display)(&self.value.clone());
        self.show(&text, window, cx);
        window.blur(cx);
        cx.notify();
    }
}

impl<T: Clone + PartialEq + 'static> Render for DraftField<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut v = self.look.values();
        if let Some((border, bg)) = self.hover_override {
            v.border_hover = border;
            v.border_focus = border;
            v.bg_hover = bg;
            v.bg_focus = bg;
        }
        let focused = self.input.focus_handle(cx).is_focused(window);
        let x = self.look.extras();
        // Looks whose focus values equal their rest values paint no difference here.
        let ghost_focus = focused;
        let (border, text) = if self.invalid {
            (v.invalid_border, v.invalid_text)
        } else if ghost_focus {
            (v.border_focus, self.text_override.unwrap_or(v.text_focus))
        } else if self.read_only && x.readonly.is_some() {
            x.readonly
                .map_or((v.border, v.text), |(text, border)| (border, text))
        } else {
            (v.border, self.text_override.unwrap_or(v.text))
        };
        let input = Input::new(&self.input)
            .appearance(false)
            .text_color(text)
            .text_size(theme::rem(v.font))
            .line_height(match x.line_px {
                Some(px_height) => px(px_height).into(),
                None => theme::line_height(0.0, v.font),
            })
            .when(v.centered, |i| i.text_center())
            .when(x.align_right, |i| i.text_right())
            .when_some(v.weight, |i, w| i.font_weight(gpui::FontWeight(w)))
            .disabled(false)
            .readonly(self.read_only)
            .p_0()
            .h_auto();
        // Blurred, an ellipsised label gives the field its size and look while the input
        // lies invisible on top of it, still taking the click that focuses it.
        let label = (x.ellipsis && !focused).then(|| {
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(text)
                .text_size(theme::rem(v.font))
                .line_height(theme::line_height(0.0, v.font))
                .when_some(v.weight, |d, w| d.font_weight(gpui::FontWeight(w)))
                .child(gpui::SharedString::from((self.display)(
                    &self.value.clone(),
                )))
        });
        let overlaid = label.is_some();
        let radius = v.radius;
        let bubble_escape = self.bubble_escape;
        div()
            .id("draft-field")
            .relative()
            .flex()
            .items_center()
            .rounded(px(radius))
            .border_1()
            .border_color(border)
            .bg(if ghost_focus { v.bg_focus } else { v.bg })
            .px(theme::rem(v.pad_x))
            .py(theme::rem(v.pad_y))
            .when_some(self.look.height(), |d, h| d.h(px(h)))
            .when_some(self.width_override.or(v.width), |d, w| d.w(px(w)))
            .when(x.fill, |d| d.w_full())
            .when(!focused && !self.invalid && !self.read_only, |d| {
                d.hover(|s| s.border_color(v.border_hover).bg(v.bg_hover))
            })
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && !this.ignore_escape {
                    this.escape(window, cx);
                    if !bubble_escape {
                        cx.stop_propagation();
                    }
                }
            }))
            // A press outside blurs the field, so the draft commits through the blur
            // path before the pressed button's click reads the value (no Enter needed).
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.input.focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
            }))
            .children(label)
            .child(if x.ellipsis {
                div()
                    .when(overlaid, |d| d.absolute().inset_0().opacity(0.))
                    .when(!overlaid, |d| d.w_full().min_w_0())
                    .child(input)
                    .into_any_element()
            } else {
                input.into_any_element()
            })
            .when(focused, |d| match v.focus {
                FocusStyle::Ring => d.child(focus::focus_ring(radius)),
                FocusStyle::Outline {
                    width,
                    colour,
                    offset,
                } => d.child(focus::offset_outline(
                    width,
                    rgb_hex(colour),
                    offset,
                    radius,
                )),
                FocusStyle::Border => d,
            })
    }
}

// ─── Concrete fields ─────────────────────────────────────────────────────────

/// Plain string field: commits any changed text on blur / Enter.
pub type TextField = DraftField<String>;
/// Number field (parsed by `parse_numeric_input`).
pub type NumberField = DraftField<f64>;
/// Timecode field (parsed by `parse_timecode`).
pub type TimecodeField = DraftField<f64>;

impl TextField {
    pub fn new_text(
        value: impl Into<String>,
        look: FieldLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(
            value.into(),
            |s| Some(s.to_string()),
            |s| s.clone(),
            |s| s.clone(),
            look,
            window,
            cx,
        )
    }
}

impl NumberField {
    /// `display` formats the blurred text; `None` shows the raw
    /// value always (damage-input style).
    pub fn new_number(
        value: f64,
        display: Option<fn(&f64) -> String>,
        look: FieldLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let raw: Format<f64> = |n| format_number(*n);
        Self::build(
            value,
            parse_numeric_input,
            display.unwrap_or(raw),
            raw,
            look,
            window,
            cx,
        )
    }

    /// An optional number: the value 0 stands for "none" and shows as a blank field, so
    /// emptying the field (with `on_clear`) reads as no value rather than a revert.
    pub fn new_optional_number(
        value: f64,
        look: FieldLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fmt: Format<f64> = |n| {
            if *n == 0.0 {
                String::new()
            } else {
                format_number(*n)
            }
        };
        Self::build(value, parse_numeric_input, fmt, fmt, look, window, cx)
    }

    pub fn new_timecode(
        value: f64,
        look: FieldLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fmt: Format<f64> = |n| seconds_to_timecode(*n);
        Self::build(value, parse_timecode, fmt, fmt, look, window, cx)
    }
}

/// Maximum length on a single-line kit input: edits whose result is longer than `max`
/// UTF-16 code units are refused (the kit only validates single-line inputs, so a
/// multi-line text area has to clamp from its `Change` handler).
pub fn limit_length(input: &Entity<InputState>, max: usize, cx: &mut App) {
    input.update(cx, |state, cx| {
        state.set_validator(move |text, _| utf16_len(text) <= max, cx)
    });
}

/// Whether the keyboard focus is inside any kit text input (single line,
/// textarea, number input, our draft fields). Use it to gate global shortcuts
/// (Delete, Ctrl+Z, arrow nudging) so they never fire while typing.
///
/// Call it from event handlers only: `Window::context_stack` panics while the
/// very first frame is being rendered.
pub fn is_text_editing(window: &Window) -> bool {
    is_text_editing_in(&window.context_stack())
}

/// The Ctrl+Shift+Z redo chord for text inputs. The kit binds Ctrl+Z / Ctrl+Y on
/// non-macOS platforms (Cmd+Shift+Z on macOS), so without this a field redoes only with
/// Ctrl+Y while the timeline-wide redo accepts both.
fn input_key_bindings() -> Vec<gpui::KeyBinding> {
    if cfg!(target_os = "macos") {
        return Vec::new();
    }
    vec![gpui::KeyBinding::new(
        "ctrl-shift-z",
        gpui_component::input::Redo,
        Some("Input"),
    )]
}

/// Registers [`input_key_bindings`]. Call it once after `gpui_component::init`.
pub fn bind_input_keys(cx: &mut App) {
    cx.bind_keys(input_key_bindings());
}

/// [`is_text_editing`] for a key-context stack you already have (the `context_stack` of
/// the `KeystrokeEvent` an interceptor receives).
pub fn is_text_editing_in(stack: &[KeyContext]) -> bool {
    stack.iter().any(|c| {
        c.contains("Input")
                || c.contains("Textarea")
                || c.contains("Editor")
                // The boss panel's select field.
                || c.contains("SelectField")
    })
}

/// Runs `action` after the focused text field has committed its draft. Blurring the
/// field only schedules the commit (the focus change is processed while the next frame
/// is drawn), so with a field focused the action waits for the frame after that one.
/// Anything that reads the edited value (save, close, export) goes through here.
pub fn run_after_commit(
    window: &mut Window,
    cx: &mut App,
    action: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    if is_text_editing(window) {
        window.blur(cx);
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| action(window, cx))
        });
    } else {
        window.defer(cx, action);
    }
}

/// The caption of a form control: sentence case, 0.78rem, above the control.
pub fn field_label(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .text_size(theme::rem(0.78))
        .line_height(theme::line_height(0.0, 0.78))
        .text_color(rgb_hex(theme::TEXT_LABEL))
        .child(text.into())
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use gpui::{Keymap, Keystroke};

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn ctrl_shift_z_redoes_inside_an_input_only() {
        let keymap = Keymap::new(input_key_bindings());
        let chord = [Keystroke::parse("ctrl-shift-z").unwrap()];
        let input = [KeyContext::parse("Input").unwrap()];
        let (found, _) = keymap.bindings_for_input(&chord, &input);
        assert_eq!(found.len(), 1);
        assert!(found[0].action().partial_eq(&gpui_component::input::Redo));
        let (outside, _) = keymap.bindings_for_input(&chord, &[]);
        assert!(outside.is_empty());
    }
}
