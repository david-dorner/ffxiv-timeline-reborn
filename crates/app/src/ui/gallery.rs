//! The widget gallery: every control and state the screens need, on a few pages.
//!
//! Doubles as a guide to using the foundation. Each component sits next to
//! a note describing what it is.

use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, IntoElement,
    KeyBinding, Render, SharedString, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    color_picker::{ColorPicker, ColorPickerState},
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    menu::{ContextMenuExt as _, PopupMenuItem},
    popover::Popover,
    scroll::ScrollableElement as _,
    select::{Select, SelectEvent, SelectState},
    table::{Column, DataTable, TableDelegate, TableState},
    tooltip::Tooltip,
    v_flex, IndexPath,
};

use super::{
    anim,
    buttons::{ButtonKind, ButtonSize},
    checkbox::{Checkbox, Radio},
    controls::{AppButton, ButtonLook},
    drag::DragBar,
    fields::{
        field_label, is_text_editing, DraftEvent, FieldLook, NumberField, TextField, TimecodeField,
    },
    icons::{self, job_icon, mit_icon, IconName},
    menubar::{Menu, MenuBar, MenuBarIconButton, MenuBarUpdateButton, MenuEntry},
    modal::{form_actions, modal_field, modal_header, popover_header, Modal},
    panels::boss_abilities::select::{SelectField, SelectLook},
    slider::{Slider, SliderChanged},
    text::{letter_spaced_upper, text_shadow},
    theme::{self, rgb_hex},
    toggle::{editor_view_toggle_bar, Segmented, ToolbarToggle},
};

actions!(gallery, [PressF6]);

struct DemoTable;

impl TableDelegate for DemoTable {
    fn columns_count(&self, _: &App) -> usize {
        3
    }
    fn rows_count(&self, _: &App) -> usize {
        4
    }
    fn column(&self, ix: usize, _: &App) -> Column {
        match ix {
            0 => Column::new("time", "Time").width(px(80.)),
            1 => Column::new("name", "Mitigation").width(px(180.)),
            _ => Column::new("dur", "Duration").width(px(100.)),
        }
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let names = ["Rampart", "Reprisal", "Shadowed Vigil", "Divine Veil"];
        match col {
            0 => format!("{}:{:02}", row, row * 15),
            1 => names[row].to_string(),
            _ => format!("{}s", 10 + row * 5),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Demo {
    AddPhase,
    ClearTimeline,
    Help,
    Share,
}

const PAGES: [&str; 3] = ["Buttons", "Fields & choices", "Menus, modals, effects"];

type CloseAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Gallery {
    menu_bar: Entity<MenuBar>,
    text: Entity<TextField>,
    number: Entity<NumberField>,
    dense: Entity<NumberField>,
    time: Entity<TimecodeField>,
    phase_start: Entity<TimecodeField>,
    phase_name: Entity<TextField>,
    plain: Entity<InputState>,
    area: Entity<TextareaState>,
    hex: Entity<TextField>,
    color: Entity<ColorPickerState>,
    select: Entity<SelectState<Vec<&'static str>>>,
    table: Entity<TableState<DemoTable>>,
    drag: Entity<DragBar>,
    compact_field: Entity<TextField>,
    select_regular: Entity<SelectField>,
    select_compact: Entity<SelectField>,
    slider: Entity<Slider>,
    segment: usize,
    radio: usize,
    radio_focus: [FocusHandle; 2],
    checked: bool,
    view: usize,
    page: usize,
    export_open: bool,
    modal: Option<Demo>,
    flash_generation: u64,
    log: SharedString,
    /// The screen root's focus handle: key bindings only reach a screen that has focus.
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app: &mut App = cx;
        // A global shortcut that must stop while a modal is open (`!Modal` context).
        app.bind_keys([KeyBinding::new("f6", PressF6, Some("!Modal"))]);

        let weak = cx.weak_entity();
        let log_to = move |text: &'static str| {
            let weak = weak.clone();
            move |_: &mut Window, cx: &mut App| {
                weak.update(cx, |g, cx| {
                    g.log = format!("menu: {text}").into();
                    cx.notify();
                })
                .ok();
            }
        };
        let menus = vec![
            Menu::new(
                "File",
                vec![
                    MenuEntry::item("Open", log_to("Open")),
                    MenuEntry::item("Save", log_to("Save")),
                    MenuEntry::separator(),
                    MenuEntry::item("Export as image", log_to("Export")).disabled(true),
                    MenuEntry::item("Quit", log_to("Quit")),
                ],
            ),
            Menu::new(
                "Edit",
                vec![
                    MenuEntry::item("Add Phase", log_to("Add Phase")),
                    MenuEntry::item("Add Pre-pull Section", log_to("Add Pre-pull")),
                ],
            ),
            Menu::new("Help", vec![MenuEntry::item("About", log_to("About"))]),
        ];
        let menu_bar = cx.new(|cx| {
            MenuBar::new(menus, cx).right_slot(|_, _| {
                h_flex()
                    .items_center()
                    .child(MenuBarUpdateButton::new("upd", "Update"))
                    .child(
                        MenuBarIconButton::new("gh")
                            .tooltip("GitHub")
                            .icon(IconName::Octocat, px(16.)),
                    )
                    .into_any_element()
            })
        });

        let text =
            cx.new(|cx| TextField::new_text("Fight name 🙂 ünïcode", FieldLook::Form, window, cx));
        let number = cx.new(|cx| {
            NumberField::new_number(
                300_000.0,
                Some(|n| format!("{} HP", *n as i64)),
                FieldLook::Form,
                window,
                cx,
            )
            .validate(|n| (0.0..=1_000_000.0).contains(n))
        });
        let dense = cx.new(|cx| {
            NumberField::new_number(5.0, None, FieldLook::Dense, window, cx)
                .validate(|n| (1.0..=9.0).contains(n))
        });
        let time = cx.new(|cx| TimecodeField::new_timecode(75.0, FieldLook::Ghost, window, cx));
        let phase_start = cx.new(|cx| {
            TimecodeField::new_timecode(90.0, FieldLook::Form, window, cx).bubble_escape()
        });
        let phase_name = cx
            .new(|cx| TextField::new_text("Phase 2", FieldLook::Form, window, cx).bubble_escape());
        let hex = cx.new(|cx| TextField::new_text("#44aa88", FieldLook::Form, window, cx));
        let compact_field =
            cx.new(|cx| TextField::new_text("Compact field", FieldLook::Compact, window, cx));
        let options = ["Tank", "Healer", "Melee DPS"];
        let select_regular = cx.new(|cx| SelectField::new(&options, 0, SelectLook::Regular, cx));
        let select_compact = cx.new(|cx| SelectField::new(&options, 1, SelectLook::Compact, cx));
        let slider =
            cx.new(|cx| Slider::new("gallery-slider", "Icon size", (16.0, 50.0), 30.0, cx));
        let plain = cx.new(|cx| InputState::new(window, cx).placeholder("Raw kit Input"));
        let area = cx.new(|cx| TextareaState::new(window, cx).placeholder("Textarea"));
        let color = cx.new(|cx| {
            ColorPickerState::new(window, cx)
                .default_value(theme::parse_hex_color("#44aa88").unwrap())
        });
        let select = cx.new(|cx| {
            SelectState::new(
                vec!["Tank", "Healer", "Melee DPS", "Ranged DPS"],
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let table = cx.new(|cx| TableState::new(DemoTable, window, cx));
        let drag = cx.new(|_| DragBar::new());

        let subs = vec![
            cx.subscribe(&text, |this, _, ev: &DraftEvent<String>, cx| {
                this.log = format!("text: {ev:?}").into();
                cx.notify();
            }),
            cx.subscribe_in(
                &number,
                window,
                |this, field, ev: &DraftEvent<f64>, window, cx| {
                    this.log = format!("number: {ev:?}").into();
                    if let DraftEvent::Commit(v) = ev {
                        if *v > 1_000_000.0 {
                            field.update(cx, |f, cx| f.reject(window, cx));
                        } else {
                            field.update(cx, |f, cx| f.set_value(*v, window, cx));
                        }
                    }
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &dense,
                window,
                |this, field, ev: &DraftEvent<f64>, window, cx| {
                    this.log = format!("dense: {ev:?}").into();
                    if let DraftEvent::Commit(v) = ev {
                        field.update(cx, |f, cx| f.set_value(v.clamp(1.0, 9.0), window, cx));
                    }
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &time,
                window,
                |this, field, ev: &DraftEvent<f64>, window, cx| {
                    this.log = format!("timecode: {ev:?}").into();
                    if let DraftEvent::Commit(v) = ev {
                        field.update(cx, |f, cx| f.set_value(*v, window, cx));
                    }
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &phase_start,
                window,
                |this, field, ev: &DraftEvent<f64>, window, cx| {
                    this.log = format!("phase start: {ev:?}").into();
                    if let DraftEvent::Commit(v) = ev {
                        field.update(cx, |f, cx| f.set_value(*v, window, cx));
                    }
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &hex,
                window,
                |this, field, ev: &DraftEvent<String>, window, cx| {
                    if let DraftEvent::Commit(v) = ev {
                        match theme::parse_hex_color(v) {
                            Some(c) => {
                                this.log =
                                    format!("hex committed: {}", theme::to_hex_color(c)).into();
                                this.color.update(cx, |s, cx| s.set_value(c, window, cx));
                                let v = v.clone();
                                field.update(cx, |f, cx| f.set_value(v, window, cx));
                            }
                            None => field.update(cx, |f, cx| f.reject(window, cx)),
                        }
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(&slider, |this, _, ev: &SliderChanged, cx| {
                this.log = format!("slider: {}", ev.0).into();
                cx.notify();
            }),
            cx.subscribe(
                &select,
                |this, _, ev: &SelectEvent<Vec<&'static str>>, cx| {
                    this.log = format!(
                        "select: {:?}",
                        match ev {
                            SelectEvent::Confirm(v) => *v,
                        }
                    )
                    .into();
                    cx.notify();
                },
            ),
        ];

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            menu_bar,
            text,
            number,
            dense,
            time,
            phase_start,
            phase_name,
            plain,
            area,
            hex,
            color,
            select,
            table,
            drag,
            compact_field,
            select_regular,
            select_compact,
            slider,
            segment: 0,
            radio: 0,
            radio_focus: [cx.focus_handle(), cx.focus_handle()],
            checked: true,
            view: 0,
            page: 0,
            export_open: false,
            modal: None,
            flash_generation: 0,
            log: "no events yet".into(),
            focus,
            _subs: subs,
        }
    }

    fn section(title: &'static str, source: &'static str) -> gpui::Div {
        v_flex().gap_2().child(
            h_flex()
                .gap_3()
                .items_baseline()
                .child(
                    div()
                        .text_size(theme::fs_xs())
                        .text_color(rgb_hex(theme::TEXT_CAPTION))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title.to_uppercase()),
                )
                .child(
                    div()
                        .text_size(theme::fs_tiny())
                        .text_color(rgb_hex(theme::TEXT_FAINT))
                        .child(source),
                ),
        )
    }

    fn note(text: &'static str) -> gpui::Div {
        div()
            .text_size(theme::fs_tiny())
            .text_color(rgb_hex(theme::TEXT_FAINT))
            .child(text)
    }

    fn open_modal(&mut self, demo: Demo, cx: &mut Context<Self>) {
        self.modal = Some(demo);
        cx.notify();
    }

    // ─── Page 0: buttons ─────────────────────────────────────────────────────

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let export_open = self.export_open;
        let mut kinds = div().flex().flex_wrap().gap_x_4().gap_y_2();
        let samples: [(ButtonKind, &str); 18] = [
            (ButtonKind::Primary(ButtonSize::Regular), "Primary"),
            (ButtonKind::Primary(ButtonSize::Compact), "Primary"),
            (ButtonKind::Secondary(ButtonSize::Regular), "Secondary"),
            (ButtonKind::Secondary(ButtonSize::Compact), "Secondary"),
            (ButtonKind::Danger(ButtonSize::Regular), "Danger"),
            (ButtonKind::Danger(ButtonSize::Compact), "Danger"),
            (ButtonKind::Link(ButtonSize::Regular), "Cancel"),
            (ButtonKind::Link(ButtonSize::Compact), "Reset"),
            (ButtonKind::HeaderLink, "Import"),
            (ButtonKind::DashedAdd, "+ Add placement"),
            (ButtonKind::IconButton(ButtonSize::Regular), "+"),
            (ButtonKind::IconButton(ButtonSize::Compact), "\u{2191}"),
            (ButtonKind::DeleteGlyph, "\u{00d7}"),
            (ButtonKind::WizardCreate, "Create"),
            (ButtonKind::ZoomReadout, "100%"),
            (ButtonKind::ClearTimelineButton, "Clear"),
            (ButtonKind::CloseGlyph, "\u{00d7}"),
            (ButtonKind::SlotVisibility, "Hide"),
        ];
        for (i, (kind, label)) in samples.into_iter().enumerate() {
            let st = kind.style();
            let wide = st.full_width;
            kinds = kinds.child(
                v_flex()
                    .gap_1()
                    .flex_none()
                    .w(px(st.width.map_or(if wide { 260. } else { 300. }, |w| {
                        w * 2.0 + 16.0
                    })))
                    .child(Self::note(st.description))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(AppButton::new(("kind", i), ButtonLook::Kind(kind)).label(label))
                            .child(
                                AppButton::new(("kind-d", i), ButtonLook::Kind(kind))
                                    .label(label)
                                    .disabled(true),
                            ),
                    ),
            );
        }
        v_flex()
            .gap_5()
            .child(
                Self::section(
                    "Toolbar family",
                    "Toolbar, danger toolbar, export, wizard open and wizard add buttons",
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            AppButton::new("open", ButtonLook::Toolbar)
                                .icon(IconName::Open)
                                .label("Open")
                                .tooltip("Open a timeline (Ctrl+O)"),
                        )
                        .child(
                            AppButton::new("save", ButtonLook::Toolbar)
                                .icon(IconName::Save)
                                .label("Save")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.log = "save clicked".into();
                                    cx.notify();
                                })),
                        )
                        .child(
                            AppButton::new("dis", ButtonLook::Toolbar)
                                .label("Disabled")
                                .disabled(true),
                        )
                        .child(
                            AppButton::new("discard", ButtonLook::ToolbarDanger)
                                .icon(IconName::Trash)
                                .label("Discard"),
                        )
                        .child(
                            AppButton::new("export", ButtonLook::Export)
                                .icon(IconName::Export)
                                .label("Export")
                                .chevron(export_open)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_open = !this.export_open;
                                    cx.notify();
                                })),
                        )
                        .child(
                            AppButton::new("surf", ButtonLook::Surface).label("Open timeline..."),
                        )
                        .child(
                            AppButton::new("add", ButtonLook::AddTile).child(icons::icon(
                                IconName::ArrowRight,
                                px(44.),
                                rgb_hex(0xccffee),
                            )),
                        ),
                ),
            )
            .child(
                Self::section("Plain kinds (rest | disabled)", "buttons.rs: ButtonKind")
                    .child(kinds),
            )
            .child(
                Self::section(
                    "Kit buttons (do not use for screens)",
                    "gpui-component Button",
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(Button::new("kit-primary").primary().label("Primary"))
                        .child(Button::new("kit-ghost").ghost().label("Ghost"))
                        .child(Button::new("kit-default").label("Default")),
                ),
            )
    }

    // ─── Page 1: fields and choices ──────────────────────────────────────────

    fn fields(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_5()
            .child(
                Self::section(
                    "Fields (commit on blur / Enter, Escape reverts)",
                    "Form: modal field; Dense: slot HP field; Ghost: grid time field",
                )
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .flex_wrap()
                        .child(div().w(px(240.)).child(self.text.clone()))
                        .child(div().w(px(160.)).child(self.number.clone()))
                        .child(self.dense.clone())
                        .child(self.time.clone())
                        .child(div().w(px(200.)).child(Input::new(&self.plain))),
                )
                .child(
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(
                            div()
                                .w(px(300.))
                                .h(px(70.))
                                .child(Textarea::new(&self.area)),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(ColorPicker::new(&self.color))
                                .child(div().w(px(110.)).child(self.hex.clone())),
                        ),
                ),
            )
            .child(
                Self::section("Checkbox", "Image-export option checkbox").child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(
                            Checkbox::new("cb")
                                .checked(self.checked)
                                .on_change(cx_listener_bool(cx)),
                        )
                        .child(
                            Checkbox::new("cb-off")
                                .checked(false)
                                .on_change(|_, _, _| {}),
                        )
                        .child(Checkbox::new("cb-d1").checked(false).disabled(true))
                        .child(Checkbox::new("cb-d2").checked(true).disabled(true))
                        .child(Checkbox::new("cb-label").checked(true).label(
                            "Include title",
                            rgb_hex(theme::TEXT_LABEL),
                            0.85,
                            0.4,
                        )),
                ),
            )
            .child(self.primitives(window, cx))
            .child(
                Self::section(
                    "Segmented toggles",
                    "Editor view toggle; the selected segment is highlighted",
                )
                .child(self.toggles(cx)),
            )
            .child(
                Self::section("Select, tooltip, popover, context menu", "gpui-component").child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(div().w(px(180.)).child(Select::new(&self.select)))
                        .child(
                            div()
                                .id("tip")
                                .px_2()
                                .py_1()
                                .border_1()
                                .border_color(rgb_hex(theme::BORDER_FIELD))
                                .rounded(px(3.))
                                .child("Hover for tooltip")
                                .tooltip(|window, cx| {
                                    Tooltip::new("Plain tooltip").build(window, cx)
                                }),
                        )
                        .child(
                            Popover::new("pop")
                                .trigger(Button::new("pop-btn").label("Open popover"))
                                .content(|_, _, _| {
                                    v_flex()
                                        .gap_2()
                                        .p_3()
                                        .w(px(220.))
                                        .child("Popover content")
                                        .child(Button::new("pop-in").primary().label("Inner"))
                                }),
                        )
                        .child(
                            div()
                                .id("ctx")
                                .px_3()
                                .py_2()
                                .border_1()
                                .border_dashed()
                                .border_color(rgb_hex(theme::BORDER_STRONG))
                                .child("Right-click me")
                                .context_menu(|menu, _, _| {
                                    menu.item(PopupMenuItem::new("Rename"))
                                        .item(PopupMenuItem::new("Duplicate"))
                                        .item(PopupMenuItem::separator())
                                        .item(PopupMenuItem::new("Delete").danger())
                                }),
                        ),
                ),
            )
            .child(
                Self::section("Scroll area", "default scrollbar").child(
                    v_flex()
                        .id("scroll-demo")
                        .w(px(300.))
                        .h(px(90.))
                        .border_1()
                        .border_color(rgb_hex(theme::BORDER))
                        .bg(rgb_hex(0x161616))
                        .p_2()
                        .overflow_y_scrollbar()
                        .children((1..=30).map(|i| format!("Scrollable row {i}"))),
                ),
            )
    }

    /// The shared controls: segmented control, radios, slider, selects, compact field,
    /// field label and popover header.
    fn primitives(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let segment = |id: &'static str, size: ButtonSize, cx: &mut Context<Self>| {
            Segmented::new(id, ["Top", "Interleaved", "Bottom"], self.segment)
                .size(size)
                .tooltip("Where the row goes")
                .on_select({
                    let weak = cx.weak_entity();
                    move |i, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.segment = i;
                            cx.notify();
                        })
                        .ok();
                    }
                })
        };
        let radio = |i: usize, label: &'static str, cx: &mut Context<Self>| {
            Radio::new(("gallery-radio", i))
                .focus_handle(self.radio_focus[i].clone())
                .selected(self.radio == i)
                .label(label, rgb_hex(theme::TEXT_LABEL), 0.85, 0.4)
                .on_select({
                    let weak = cx.weak_entity();
                    move |_, cx| {
                        weak.update(cx, |this, cx| {
                            this.radio = i;
                            cx.notify();
                        })
                        .ok();
                    }
                })
        };
        Self::section(
            "Shared controls",
            "Segmented, Radio, Slider, SelectLook, FieldLook::Compact, field_label, popover_header",
        )
        .child(
            h_flex()
                .gap_4()
                .items_center()
                .flex_wrap()
                .child(segment("seg-compact", ButtonSize::Compact, cx))
                .child(segment("seg-regular", ButtonSize::Regular, cx))
                .child(radio(0, "Off", cx))
                .child(radio(1, "On", cx))
                .child(Radio::new("gallery-radio-disabled").disabled(true).label(
                    "Disabled",
                    rgb_hex(theme::TEXT_LABEL),
                    0.85,
                    0.4,
                ))
                .child(self.slider.clone())
                .child(
                    AppButton::new(
                        "gallery-slider-reset",
                        ButtonLook::Kind(ButtonKind::Link(ButtonSize::Compact)),
                    )
                    .label("Reset")
                    .on_click({
                        let slider = self.slider.clone();
                        move |_, _, cx| slider.update(cx, |s, cx| s.set_value(30.0, cx))
                    }),
                ),
        )
        .child(
            h_flex()
                .gap_4()
                .items_end()
                .flex_wrap()
                .child(
                    v_flex()
                        .gap_1()
                        .w(px(160.))
                        .child(field_label("Regular select"))
                        .child(self.select_regular.clone()),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .w(px(160.))
                        .child(field_label("Compact select"))
                        .child(self.select_compact.clone()),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .w(px(160.))
                        .child(field_label("Compact field"))
                        .child(self.compact_field.clone()),
                )
                .child(div().w(px(240.)).child(popover_header(
                    window,
                    "gallery-popover-header",
                    "Pick ability",
                    |_, _| {},
                ))),
        )
    }

    fn toggles(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.view;
        let toggle = |i: usize, label: &'static str, cx: &mut Context<Self>| {
            ToolbarToggle::new(("view", i), label)
                .selected(view == i)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.view = i;
                    this.log = format!("view: {label}").into();
                    cx.notify();
                }))
                .into_any_element()
        };
        let items = vec![
            toggle(0, "Planner", cx),
            toggle(1, "Grid", cx),
            toggle(2, "Both", cx),
        ];
        div().w(px(420.)).child(editor_view_toggle_bar(items))
    }

    // ─── Page 2: menus, modals, effects ──────────────────────────────────────

    fn chrome(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let flash = anim::flash("flash-demo", self.flash_generation, window, cx);
        let tile_hover = *window
            .use_keyed_state("reveal-state", cx, |_, _| false)
            .read(cx);
        let hint = anim::remove_hint_opacity("reveal-hint", tile_hover, window, cx);
        let glyph = anim::hover_reveal_opacity("reveal-glyph", tile_hover, window, cx);
        let reveal_state = window.use_keyed_state("reveal-state", cx, |_, _| false);
        let modal_button =
            |id: &'static str, label: &'static str, demo: Demo, cx: &mut Context<Self>| {
                AppButton::new(id, ButtonLook::Toolbar)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_modal(demo, cx)))
            };
        v_flex()
            .gap_5()
            .child(
                Self::section("Modal shell", "Backdrop and dialog; Escape or a backdrop press closes")
                    .child(
                        h_flex()
                            .gap_2()
                            .child(modal_button("m-add", "Add Phase", Demo::AddPhase, cx))
                            .child(modal_button("m-clear", "Clear Timeline", Demo::ClearTimeline, cx))
                            .child(modal_button("m-help", "Help", Demo::Help, cx))
                            .child(modal_button("m-share", "Share (scrolls)", Demo::Share, cx)),
                    )
                    .child(Self::note(
                        "Global shortcut test: F6 logs 'F6 fired' only while no modal is open (key context !Modal).",
                    )),
            )
            .child(
                Self::section("Text effects", "Letter spacing and text shadow").child(
                    h_flex()
                        .gap_6()
                        .items_center()
                        .child(
                            div()
                                .text_size(theme::fs_base())
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(letter_spaced_upper(
                                    window,
                                    "Add Phase",
                                    0.04,
                                    1.0,
                                    gpui::FontWeight::BOLD,
                                )),
                        )
                        .child(
                            div()
                                .text_size(theme::fs_base())
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb_hex(0x211603))
                                .px_2()
                                .bg(rgb_hex(theme::GOLD_TOP))
                                .child(text_shadow("Export", 0.0, 1.0, 0.0, theme::white_a(0.25))),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(theme::white_a(0.85))
                                .px_2()
                                .bg(rgb_hex(theme::ROLE_TANK))
                                .child(text_shadow("+", 0.0, 0.0, 2.0, theme::black_a(0.6))),
                        ),
                ),
            )
            .child(
                Self::section("Flash and hover reveal", "Mitigation bar flash, remove hint, roster slot hover glyph")
                    .child(
                        h_flex()
                            .gap_6()
                            .items_center()
                            .child(
                                AppButton::new("flash-btn", ButtonLook::Toolbar)
                                    .label("Flash bar")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.flash_generation += 1;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(160.))
                                    .h(px(24.))
                                    .rounded(px(3.))
                                    .bg(rgb_hex(theme::ROLE_HEALER))
                                    .when_some(flash, |d, a| {
                                        d.shadow(vec![anim::mit_bar_flash_shadow(a)])
                                    }),
                            )
                            .child(
                                div()
                                    .id("reveal-tile")
                                    .relative()
                                    .w(px(160.))
                                    .h(px(36.))
                                    .rounded(px(4.))
                                    .bg(rgb_hex(theme::ROLE_TANK))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb_hex(theme::TEXT_STRONG))
                                    .child("Hover me")
                                    .child(
                                        div()
                                            .absolute()
                                            .right(theme::rem(0.4))
                                            .top(px(8.))
                                            .opacity(hint)
                                            .child("\u{00d7}"),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(theme::rem(0.4))
                                            .top(px(10.))
                                            .text_size(theme::rem(0.75))
                                            .opacity(glyph)
                                            .child("\u{2630}"),
                                    )
                                    .on_hover(move |hovered, _, cx| {
                                        reveal_state.update(cx, |v, cx| {
                                            if *v != *hovered {
                                                *v = *hovered;
                                                cx.notify();
                                            }
                                        });
                                    }),
                            ),
                    ),
            )
            .child(
                Self::section("Icons", "icons.rs").child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .children(
                            ["war", "pld", "whm", "sch", "unset", "zzz"]
                                .map(|c| job_icon(c, px(32.))),
                        )
                        .children(
                            ["Rampart", "Shadowed Vigil", "pld.sentinel", "nope"]
                                .map(|m| mit_icon(m, px(28.))),
                        )
                        .children(
                            [
                                IconName::Open,
                                IconName::Save,
                                IconName::Export,
                                IconName::Trash,
                                IconName::Gear,
                                IconName::Caution,
                                IconName::Octocat,
                                IconName::Eye,
                                IconName::EyeOff,
                            ]
                            .map(|i| icons::icon(i, px(20.), rgb_hex(theme::TEXT_ICON))),
                        ),
                ),
            )
            .child(Self::section("Drag with window-level capture", "drag.rs").child(self.drag.clone()))
            .child(
                Self::section("Table", "gpui-component DataTable").child(
                    div()
                        .h(px(170.))
                        .w(px(420.))
                        .child(DataTable::new(&self.table).stripe(true)),
                ),
            )
    }

    fn modal(&self, demo: Demo, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let close: CloseAction = Rc::new(move |window, cx| {
            weak.update(cx, |g, cx| {
                g.modal = None;
                // The modal's focused element disappears: give focus back to the screen.
                window.focus(&g.focus, cx);
                cx.notify();
            })
            .ok();
        });
        // A fresh `impl Fn` handle on the shared close action.
        let handler = {
            let close = close.clone();
            move || {
                let close = close.clone();
                move |window: &mut Window, cx: &mut App| close(window, cx)
            }
        };
        let cancel = |id: &'static str, close: CloseAction| {
            AppButton::new(id, ButtonLook::Kind(ButtonKind::LinkButton))
                .label("Cancel")
                .on_click(move |_, window, cx| close(window, cx))
                .into_any_element()
        };
        match demo {
            Demo::AddPhase => Modal::new("modal-add", 400.)
                .title("Add Phase")
                .on_close(handler())
                .child(modal_field(
                    "Start time",
                    div().child(self.phase_start.clone()),
                ))
                .child(modal_field("Name", div().child(self.phase_name.clone())))
                .child(form_actions([
                    cancel("add-cancel", close.clone()),
                    AppButton::new("add-ok", ButtonLook::Kind(ButtonKind::FormPrimary))
                        .label("Add Phase")
                        .on_click({
                            let close = close.clone();
                            move |_, window, cx| close(window, cx)
                        })
                        .into_any_element(),
                    AppButton::new("add-dis", ButtonLook::Kind(ButtonKind::FormPrimary))
                        .label("Disabled")
                        .disabled(true)
                        .into_any_element(),
                ]))
                .into_any_element(),
            Demo::ClearTimeline => Modal::new("modal-clear", 420.)
                .gap_rem(0.6)
                .title("Clear Timeline")
                .on_close(handler())
                .child(
                    div()
                        .text_size(theme::rem(0.85))
                        .text_color(rgb_hex(0xdddddd))
                        .child("This will delete:"),
                )
                .child(
                    v_flex()
                        .gap(theme::rem(0.15))
                        .pl(theme::rem(1.2))
                        .text_size(theme::rem(0.85))
                        .text_color(rgb_hex(0xdddddd))
                        .child("12 boss ability instances (4 types)")
                        .child("20 mitigations")
                        .child("3 phases"),
                )
                .child(
                    div()
                        .text_size(theme::rem(0.78))
                        .text_color(rgb_hex(theme::TEXT_MUTED))
                        .italic()
                        .child("The roster and job defaults are kept."),
                )
                .child(form_actions([
                    cancel("clear-cancel", close.clone()),
                    AppButton::new("clear-ok", ButtonLook::Kind(ButtonKind::DangerConfirm))
                        .label("Clear timeline")
                        .on_click({
                            let close = close.clone();
                            move |_, window, cx| close(window, cx)
                        })
                        .into_any_element(),
                ]))
                .into_any_element(),
            Demo::Help => Modal::new("modal-help", 520.)
                .title_plain("Keyboard shortcuts")
                .on_close(handler())
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_x(theme::rem(1.0))
                        .gap_y(theme::rem(0.4))
                        .children(
                            [
                                ("Ctrl+Z", "Undo"),
                                ("Ctrl+Shift+Z", "Redo"),
                                ("Delete", "Remove selection"),
                            ]
                            .into_iter()
                            .flat_map(|(k, d)| {
                                [
                                    div()
                                        .font_family(theme::FONT_MONO)
                                        .bg(rgb_hex(theme::BG_APP))
                                        .border_1()
                                        .border_color(rgb_hex(theme::BORDER))
                                        .rounded(px(3.))
                                        .px(theme::rem(0.4))
                                        .py(theme::rem(0.1))
                                        .text_size(theme::fs_sm())
                                        .text_color(rgb_hex(theme::TEXT_MENU_HOVER))
                                        .child(k)
                                        .into_any_element(),
                                    div()
                                        .text_size(theme::rem(0.85))
                                        .text_color(rgb_hex(theme::TEXT_LABEL))
                                        .child(d)
                                        .into_any_element(),
                                ]
                            }),
                        ),
                )
                .child(form_actions([AppButton::new(
                    "help-close",
                    ButtonLook::Kind(ButtonKind::HelpPrimary),
                )
                .label("Close")
                .on_click({
                    let close = close.clone();
                    move |_, window, cx| close(window, cx)
                })
                .into_any_element()]))
                .into_any_element(),
            Demo::Share => Modal::new("modal-share", 900.)
                .max_height_fraction(0.5)
                .on_close(handler())
                .child(modal_header(
                    window,
                    "share-x",
                    "Share to Discord",
                    handler(),
                ))
                .children((1..=24).map(|i| {
                    div()
                        .text_size(theme::rem(0.85))
                        .text_color(rgb_hex(theme::TEXT_LABEL))
                        .child(format!("Scrolling modal body line {i}"))
                        .into_any_element()
                }))
                .child(form_actions([AppButton::new(
                    "share-copy",
                    ButtonLook::Kind(ButtonKind::SharePrimary),
                )
                .label("Copy")
                .into_any_element()]))
                .into_any_element(),
        }
    }

    fn page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            0 => self.buttons(cx).into_any_element(),
            1 => self.fields(window, cx).into_any_element(),
            _ => self.chrome(window, cx).into_any_element(),
        }
    }
}

fn cx_listener_bool(cx: &mut Context<Gallery>) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |value, _, cx| {
        weak.update(cx, |g, cx| {
            g.checked = value;
            g.log = format!("checkbox: {value}").into();
            cx.notify();
        })
        .ok();
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(window, cx);
        let modal = self.modal.map(|demo| self.modal(demo, window, cx));
        let pages = editor_view_toggle_bar(PAGES.iter().enumerate().map(|(i, name)| {
            ToolbarToggle::new(("page", i), *name)
                .selected(self.page == i)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = i;
                    cx.notify();
                }))
                .into_any_element()
        }));
        super::app_root()
            .key_context("Gallery")
            .on_action(cx.listener(|this, _: &PressF6, _, cx| {
                this.log = "F6 fired".into();
                cx.notify();
            }))
            // Global shortcuts must not fire while typing: gate on `is_text_editing`.
            // (Event handlers only; `context_stack` panics on the first render frame.)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                // Letters and Enter are typing/commit traffic: keep the last field event visible.
                if ev.keystroke.key.len() == 1 || ev.keystroke.key == "enter" {
                    return;
                }
                this.log = format!(
                    "key '{}' (text editing: {})",
                    ev.keystroke.key,
                    is_text_editing(window)
                )
                .into();
                cx.notify();
            }))
            .child(self.menu_bar.clone())
            .child(pages)
            .child(
                div()
                    .px_4()
                    .py_1()
                    .text_size(theme::fs_xs())
                    .text_color(rgb_hex(theme::TEXT_MUTED))
                    .child(self.log.clone()),
            )
            .child(
                v_flex()
                    .id("page")
                    // A press on the page background takes focus, so it blurs (commits)
                    // a focused field.
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_5()
                    .overflow_y_scrollbar()
                    .child(page),
            )
            .children(modal)
    }
}
