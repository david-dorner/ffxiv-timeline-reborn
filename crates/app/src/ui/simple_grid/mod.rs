//! The Simple Timeline View grid.
//!
//! One row per Boss ability instance (sorted by effect time), the fixed columns (Time,
//! Ability, Type, Damage) and one Slot column per displayed roster slot. Each cell shows the
//! slot's Mit chips by temporal presence (Home chip at the first covered hit, faded Coverage
//! markers at later ones). The data comes from `ffxiv_timeline_core::logic::simple_grid`
//! through [`model::GridModel`]; the drawing is [`table`]. No survival maths here.
//!
//! Entry: `cx.new(|cx| SimpleTimelineGrid::new(window, cx))` (the editor main area when the
//! Simple view is selected). The image export renders the same table without the editing
//! chrome through [`StaticGrid`].
//!
//! The header is an overlay pinned to the scroll viewport that follows the horizontal scroll
//! offset, and the column widths are measured (see [`table::GridMetrics`]).

pub mod add_row;
mod export;
mod layer;
pub mod mit_picker;
pub mod model;
pub mod table;
mod toolbar;

use std::{
    cell::Cell,
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, div, point, prelude::*, px, AnyView, App, Bounds, Context, CursorStyle, DispatchPhase,
    Entity, Focusable, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    ScrollEvent, ScrollHandle, Subscription, Window,
};

use ffxiv_timeline_core::{
    domain::{
        boss_ability_name::AliasDisplay,
        hit_series::{find_hit, flat_hits},
        phases::phase_labels,
        types::TimelineFile,
    },
    logic::{
        canvas::{MITIGATION_FILTER_OPTIONS, TANK_BUSTER_OPTIONS},
        mit_display::{non_group_mit_ids, tank_buster_type_ids},
        simple_grid::{
            commit_effect_time, effect_time_is_valid, reanchor_updates, remove_child_plan,
            sort_rows_tank_buster_first, RemoveChildPlan, SeriesExpansion, HITS_OPTIONS,
            NO_TIMELINE_TEXT,
        },
        simple_grid_columns::{ColumnLayout, FixedColumn},
        view_state::{
            COLUMN_WIDTH_MAX, COLUMN_WIDTH_MIN, SIMPLE_ICON_SIZE_MAX, SIMPLE_ICON_SIZE_MIN,
        },
    },
    prefs::ability_colors::AbilityColorConfig,
    state::timeline_store::{BossInstancePatch, GatedRestackUpdate, SeriesHitPatch},
};

use crate::{
    app::state::{AppState, ViewSettings},
    ui::{
        anim,
        buttons::{ButtonKind, ButtonSize},
        canvas::toolbar::{pair, toolbar_row},
        controls::{AppButton, ButtonLook},
        fields::{DraftEvent, FieldLook, TimecodeField},
        panels::boss_abilities::select::{SelectChanged, SelectField, SelectLook},
        scrollbar::classic_scrollbars,
        shared::observe_state,
        slider::{Slider, SliderChanged},
        theme::{self, rem, rgb_hex},
        toggle::{Segmented, ToolbarToggle},
    },
};
use add_row::SimpleGridAddRow;
use export::ImageExportControls;
use mit_picker::SimpleGridMitPicker;
use model::{phase_position_of, DisplayOptions, GridItem, GridModel, RowFilter};
use table::{
    header_row, Body, GridMetrics, Live, ProbeFn, ProbeKind, ResizeTarget, RowEdge, HEADER_H, PAD_X,
};
use toolbar::readout;

/// Width of the classic scrollbars.
const SCROLLBAR: f32 = theme::SCROLLBAR_WIDTH;

/// Pixels above and below the scroll viewport in which rows are still built.
const ROW_MARGIN: f32 = 300.0;

/// The grid's model, column metrics and row edges: everything that follows from the inputs
/// below and from nothing else, so it is rebuilt only when one of them changes.
struct GridCache {
    timeline: Arc<TimelineFile>,
    hidden: HashSet<String>,
    coverage: bool,
    selected_mit: Option<String>,
    colors: AbilityColorConfig,
    alias_display: AliasDisplay,
    /// The phase the grid is narrowed to (its id), as the view asks for it.
    phase_focus: Option<String>,
    group_mitigation_only: bool,
    hide_tank_busters: bool,
    all_hits: bool,
    expansion: SeriesExpansion,
    columns: ColumnLayout,
    lead_threshold_sec: Option<f64>,
    column_width: f32,
    icon_size: f32,
    model: Rc<GridModel>,
    metrics: GridMetrics,
    edges: Vec<RowEdge>,
    /// Top of every model item below the table's top edge (the header is above the first row).
    tops: Vec<f32>,
}

impl GridCache {
    #[allow(clippy::too_many_arguments)]
    fn fresh(
        &self,
        timeline: &Arc<TimelineFile>,
        view: &ViewSettings,
        selected_mit: Option<&str>,
        colors: &AbilityColorConfig,
        alias_display: AliasDisplay,
        lead_threshold_sec: Option<f64>,
        display: &DisplayOptions,
    ) -> bool {
        self.model_fresh(
            timeline,
            view,
            selected_mit,
            colors,
            alias_display,
            lead_threshold_sec,
            display,
        ) && self.columns == view.simple_columns
            && self.column_width == display.column_width
            && self.icon_size == display.icon_size
    }

    /// Whether the model still matches the inputs. Column widths and the icon size only
    /// change the metrics and edges, so a drag keeps the model.
    #[allow(clippy::too_many_arguments)]
    fn model_fresh(
        &self,
        timeline: &Arc<TimelineFile>,
        view: &ViewSettings,
        selected_mit: Option<&str>,
        colors: &AbilityColorConfig,
        alias_display: AliasDisplay,
        lead_threshold_sec: Option<f64>,
        display: &DisplayOptions,
    ) -> bool {
        Arc::ptr_eq(&self.timeline, timeline)
            && self.hidden == view.lanes.hidden_slot_ids
            && self.coverage == display.show_coverage_markers
            && self.selected_mit.as_deref() == selected_mit
            && self.colors == *colors
            && self.alias_display == alias_display
            && self.phase_focus == view.phase_focus
            && self.group_mitigation_only == view.group_mitigation_only
            && self.hide_tank_busters == view.hide_tank_busters
            && self.all_hits == view.simple_all_hits
            && self.expansion == view.series_expansion
            && self.lead_threshold_sec == lead_threshold_sec
    }

    /// The model item that holds `kind` / `id` (a boss row or the Home chip of a mit).
    fn item_of(&self, kind: ProbeKind, id: &str) -> Option<usize> {
        self.model.items.iter().position(|item| {
            let GridItem::Hit(row) = item else {
                return false;
            };
            match kind {
                ProbeKind::Row => row.instance_id == id,
                ProbeKind::Chip => row.cells.iter().flatten().any(|node| {
                    matches!(node, ffxiv_timeline_core::logic::simple_grid::CellNode::Chip(c)
                        if c.is_home && c.instance_id == id)
                }),
            }
        })
    }
}

/// A Time field and the subscription that commits it.
struct TimeFieldEntry {
    field: Entity<TimecodeField>,
    /// Set when the field rejected its value: it keeps its red paint after losing focus.
    keep: bool,
    /// Set once a render saw the field unfocused: its blur commit has been delivered by the
    /// next one, which drops it.
    blurred: bool,
    _sub: Subscription,
}

/// A header edge being dragged.
#[derive(Clone)]
struct ColDrag {
    target: ResizeTarget,
    /// The pointer's window x and the column's width when the drag began.
    start_x: f32,
    start_w: f32,
}

struct OpenPicker {
    slot_id: String,
    row_index: usize,
    view: AnyView,
}

/// A running flash: the target id and its strength.
type Flash = Option<(String, f32)>;

/// The element the grid is waiting to scroll to the centre of the viewport.
type ScrollTarget = Rc<RefCell<Option<(ProbeKind, String)>>>;

/// A programmatic smooth scroll: ease-in-out from `from` to `to` (scroll offsets, `<= 0`),
/// its duration growing with the square root of the distance.
struct ScrollAnim {
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
    start: Instant,
    duration: Duration,
}

type SharedScrollAnim = Rc<RefCell<Option<ScrollAnim>>>;

/// Moves the running smooth scroll one frame on; returns whether it is still running.
fn advance_scroll(anim: &SharedScrollAnim, scroll: &ScrollHandle) -> bool {
    let mut slot = anim.borrow_mut();
    let Some(running) = slot.as_ref() else {
        return false;
    };
    let t =
        (running.start.elapsed().as_secs_f32() / running.duration.as_secs_f32()).clamp(0.0, 1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    let at = |a: Pixels, b: Pixels| a + (b - a) * eased;
    scroll.set_offset(point(
        at(running.from.x, running.to.x),
        at(running.from.y, running.to.y),
    ));
    if t >= 1.0 {
        *slot = None;
    }
    t < 1.0
}

pub struct SimpleTimelineGrid {
    state: Entity<AppState>,
    add_row: Entity<SimpleGridAddRow>,
    column_slider: Entity<Slider>,
    icon_slider: Entity<Slider>,
    export: Entity<ImageExportControls>,
    /// The phase the grid shows: entry 0 is every phase, entry `i` the `i`th phase.
    phase_select: Entity<SelectField>,
    scroll: ScrollHandle,
    /// Window bounds of the scroll box (viewport plus reserved scrollbars), last paint.
    outer: Rc<Cell<Bounds<Pixels>>>,
    time_fields: HashMap<String, TimeFieldEntry>,
    grid: Option<Rc<GridCache>>,
    /// Fight End for the Time fields' validation.
    fight: Rc<Cell<f64>>,
    picker: Option<OpenPicker>,
    col_drag: Option<ColDrag>,
    /// `boss_selection_serial` the row flash last ran for (`u64::MAX`: never).
    seen_boss_serial: u64,
    row_flash: Option<(String, Instant)>,
    /// `MitJump::generation` already handled.
    seen_mit_jump: u64,
    chip_flash: Option<(String, Instant)>,
    scroll_target: ScrollTarget,
    scroll_anim: SharedScrollAnim,
    /// Whether the scroll target's probe was built this frame.
    probe_built: Rc<Cell<bool>>,
    tips_hidden: Rc<Cell<bool>>,
    _state_sub: Subscription,
    _phase_sub: Subscription,
    _slider_subs: Vec<Subscription>,
}

impl SimpleTimelineGrid {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (state, sub) = observe_state(cx);
        let seen_mit_jump = state.read(cx).mit_jump().map_or(0, |j| j.generation);
        let phase_select = cx.new(|cx| SelectField::new(&[ALL_PHASES], 0, SelectLook::AddRow, cx));
        let phase_sub = cx.subscribe(&phase_select, |this, _, ev: &SelectChanged, cx| {
            let id = ev.0.checked_sub(1).and_then(|i| {
                let app = this.state.read(cx);
                Some(app.timeline()?.phases.get(i)?.id.clone())
            });
            this.state.update(cx, |s, cx| {
                s.update_view(cx, |v| v.phase_focus = id);
            });
        });
        let column_slider = cx.new(|cx| {
            Slider::new(
                "sg-column-width",
                "Column width",
                (COLUMN_WIDTH_MIN, COLUMN_WIDTH_MAX),
                state.read(cx).view().column_width.column_width,
                cx,
            )
        });
        let icon_slider = cx.new(|cx| {
            Slider::new(
                "sg-icon-size",
                "Icon size",
                (SIMPLE_ICON_SIZE_MIN, SIMPLE_ICON_SIZE_MAX),
                state.read(cx).view().simple_icon_size.icon_size,
                cx,
            )
        });
        let slider_subs = vec![
            cx.subscribe(&column_slider, |this, _, ev: &SliderChanged, cx| {
                this.state.update(cx, |s, cx| {
                    s.update_view(cx, |v| v.column_width.set_column_width(ev.0))
                });
            }),
            cx.subscribe(&icon_slider, |this, _, ev: &SliderChanged, cx| {
                this.state.update(cx, |s, cx| {
                    s.update_view(cx, |v| v.simple_icon_size.set_icon_size(ev.0))
                });
            }),
        ];
        Self {
            add_row: cx.new(|cx| SimpleGridAddRow::new(_window, cx)),
            column_slider,
            icon_slider,
            export: cx.new(|_| ImageExportControls::new()),
            phase_select,
            state,
            scroll: ScrollHandle::new(),
            outer: Rc::new(Cell::new(Bounds::default())),
            time_fields: HashMap::new(),
            grid: None,
            fight: Rc::new(Cell::new(f64::INFINITY)),
            picker: None,
            col_drag: None,
            seen_boss_serial: u64::MAX,
            row_flash: None,
            seen_mit_jump,
            chip_flash: None,
            scroll_target: Rc::new(RefCell::new(None)),
            scroll_anim: Rc::new(RefCell::new(None)),
            probe_built: Rc::new(Cell::new(false)),
            tips_hidden: Rc::new(Cell::new(false)),
            _state_sub: sub,
            _phase_sub: phase_sub,
            _slider_subs: slider_subs,
        }
    }

    /// Opens the picker of a cell.
    fn open_picker(
        &mut self,
        slot_id: String,
        row_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.state.read(cx).timeline() else {
            return;
        };
        let Some(slot) = timeline.roster.iter().find(|s| s.id == slot_id).cloned() else {
            return;
        };
        let hits = flat_hits(&timeline.boss_ability_instances);
        let order = sort_rows_tank_buster_first(&hits, &timeline.boss_ability_types);
        let Some(&source) = order.get(row_index) else {
            return;
        };
        let effect_time = hits[source].effect_time;
        let this = cx.entity();
        let view = cx.new(|cx| {
            SimpleGridMitPicker::new(
                slot,
                effect_time,
                move |_, cx| {
                    this.update(cx, |t, cx| {
                        t.picker = None;
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        self.picker = Some(OpenPicker {
            slot_id,
            row_index,
            view: view.into(),
        });
        cx.notify();
    }

    /// Resizes the dragged column for a pointer at window x `x`.
    fn drag_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.col_drag.clone() else {
            return;
        };
        let width = drag.start_w + (x - drag.start_x);
        self.state.update(cx, |s, cx| {
            s.update_view(cx, |v| match drag.target {
                ResizeTarget::Fixed(col) => v.simple_columns.set_width(col, width),
                // A Slot column is its content width plus padding and the rule.
                ResizeTarget::Slot(id) => v
                    .simple_columns
                    .set_slot_width(&id, width - 2.0 * PAD_X - 1.0),
            });
        });
    }

    /// While a header edge is dragged: a layer over the grid that keeps the resize cursor and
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
                            move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                view.update(cx, |this, cx| {
                                    if ev.pressed_button == Some(MouseButton::Left) {
                                        this.drag_to(f32::from(ev.position.x), cx);
                                    } else {
                                        this.col_drag = None;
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
                                        this.col_drag = None;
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

    /// Commits a Time cell: clamp, write, re-sort.
    fn commit_time(
        &mut self,
        id: &str,
        value: f64,
        field: &Entity<TimecodeField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fight = self.fight.get();
        let fight = fight.is_finite().then_some(fight);
        let clamped = commit_effect_time(value, fight);
        let id = id.to_string();
        // A later hit of a series keeps its placement and moves by its own offset.
        let later_hit = self.state.read(cx).timeline().and_then(|t| {
            let r = find_hit(&t.boss_ability_instances, &id)?;
            (r.hit_index > 0).then_some(r.instance.effect_time)
        });
        // A later hit cannot land before its placement: the field reverts instead of
        // silently moving it onto the first hit.
        if later_hit.is_some_and(|start| clamped < start) {
            if let Some(entry) = self.time_fields.get_mut(&id) {
                entry.keep = true;
            }
            field.update(cx, |f, cx| f.reject(window, cx));
            return;
        }
        if let Some(entry) = self.time_fields.get_mut(&id) {
            entry.keep = false;
        }
        self.state.update(cx, |s, cx| {
            s.edit(cx, |store, _| match later_hit {
                Some(start) => store.update_series_hit(
                    &id,
                    SeriesHitPatch {
                        offset_sec: Some(Some(clamped - start)),
                        ..Default::default()
                    },
                ),
                None => store.update_boss_ability_instance(
                    &id,
                    BossInstancePatch {
                        effect_time: Some(clamped),
                        ..Default::default()
                    },
                ),
            })
        });
        field.update(cx, |f, cx| f.set_value(clamped, window, cx));
    }

    /// Drops the Time fields that are neither focused nor holding a rejected value, and those of
    /// rows that are not built (unless one is being edited); refreshes the others.
    /// `rows` is `(instance id, effect time)` of every built row.
    fn sync_time_fields(
        &mut self,
        rows: &[(&str, f64)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let built: HashSet<&str> = rows.iter().map(|(id, _)| *id).collect();
        self.time_fields.retain(|id, entry| {
            let focused = entry
                .field
                .read(cx)
                .input()
                .focus_handle(cx)
                .is_focused(window);
            let was_blurred = entry.blurred;
            entry.blurred = !focused;
            focused || !was_blurred || (entry.keep && built.contains(id.as_str()))
        });
        for &(id, effect_time) in rows {
            if let Some(entry) = self.time_fields.get(id) {
                entry.field.update(cx, |f, cx| {
                    if *f.value() != effect_time {
                        f.set_value(effect_time, window, cx);
                    }
                });
            }
        }
    }

    /// Creates the Time field of `id` and focuses it (a press on the plain time text).
    fn start_time_edit(
        &mut self,
        id: &str,
        effect_time: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = match self.time_fields.remove(id) {
            Some(entry) => entry,
            None => {
                let fight = self.fight.clone();
                let field = cx.new(|cx| {
                    TimecodeField::new_timecode(effect_time, FieldLook::Ghost, window, cx).validate(
                        move |n| {
                            let f = fight.get();
                            effect_time_is_valid(*n, f.is_finite().then_some(f))
                        },
                    )
                });
                let owned = id.to_string();
                let sub = cx.subscribe_in(
                    &field,
                    window,
                    move |this, field, ev: &DraftEvent<f64>, window, cx| {
                        if let DraftEvent::Commit(n) = ev {
                            this.commit_time(&owned, *n, field, window, cx);
                        }
                    },
                );
                TimeFieldEntry {
                    field,
                    keep: false,
                    blurred: false,
                    _sub: sub,
                }
            }
        };
        let handle = entry.field.read(cx).input().focus_handle(cx);
        self.time_fields.insert(id.to_string(), entry);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Jump effects: a selected boss ability scrolls its row to the centre and flashes it; a
    /// mit jump of the Conflicts panel does the same for the Home chip.
    fn handle_jumps(&mut self, cx: &mut Context<Self>) {
        let app = self.state.read(cx);
        let selected_boss = app
            .selected_instance()
            .filter(|s| s.kind == ffxiv_timeline_core::state::timeline_store::SelectedKind::Boss)
            .map(|s| s.id.clone());
        let serial = app.boss_selection_serial();
        let jump = app.mit_jump().cloned();
        match selected_boss {
            Some(id) if serial != self.seen_boss_serial => {
                self.seen_boss_serial = serial;
                self.row_flash = Some((id.clone(), Instant::now()));
                *self.scroll_target.borrow_mut() = Some((ProbeKind::Row, id));
            }
            Some(_) => {}
            None => {
                // The flash ends when the selection changes.
                self.row_flash = None;
                self.seen_boss_serial = u64::MAX;
            }
        }
        if let Some(jump) = jump {
            if jump.generation != self.seen_mit_jump {
                self.seen_mit_jump = jump.generation;
                self.chip_flash = Some((jump.mit_id.clone(), Instant::now()));
                *self.scroll_target.borrow_mut() = Some((ProbeKind::Chip, jump.mit_id));
            }
        }
    }

    /// The probe of `Live`: an invisible element that centres itself in the scroll viewport.
    fn probe(&self) -> ProbeFn {
        let target = self.scroll_target.clone();
        let scroll = self.scroll.clone();
        let anim = self.scroll_anim.clone();
        let built = self.probe_built.clone();
        Rc::new(move |kind, id| {
            let wanted = target
                .borrow()
                .as_ref()
                .is_some_and(|(k, i)| *k == kind && i == id);
            if !wanted {
                return None;
            }
            built.set(true);
            let (target, scroll, anim) = (target.clone(), scroll.clone(), anim.clone());
            Some(
                canvas(
                    move |bounds, window, _| {
                        if target.borrow_mut().take().is_some() {
                            start_centering(&anim, &scroll, bounds);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
                .into_any_element(),
            )
        })
    }

    /// The row flash and chip flash strengths for this frame (and their end).
    fn flash_strengths(&mut self, window: &mut Window) -> (Flash, Flash) {
        let strength = |flash: &mut Option<(String, Instant)>| {
            let (id, start) = flash.as_ref()?;
            let progress = start.elapsed().as_secs_f32() / (theme::FLASH_MS as f32 / 1000.0);
            if progress >= 1.0 {
                *flash = None;
                return None;
            }
            window.request_animation_frame();
            Some((id.clone(), anim::flash_animation().sample(progress)))
        };
        (
            strength(&mut self.row_flash),
            strength(&mut self.chip_flash),
        )
    }
}

/// Starts a smooth scroll that puts `target` (window bounds) at the centre of the viewport of
/// `scroll`, clamped.
fn start_centering(anim: &SharedScrollAnim, scroll: &ScrollHandle, target: Bounds<Pixels>) {
    let viewport = scroll.bounds();
    let from = scroll.offset();
    let max = scroll.max_offset();
    let dx = viewport.center().x - target.center().x;
    let dy = viewport.center().y - target.center().y;
    let to = point(
        (from.x + dx).clamp(-max.x, px(0.0)),
        (from.y + dy).clamp(-max.y, px(0.0)),
    );
    let distance = f32::from(to.x - from.x).hypot(f32::from(to.y - from.y));
    if distance < 0.5 {
        return;
    }
    let secs = (distance.sqrt() / 60.0).clamp(0.1, 0.75);
    *anim.borrow_mut() = Some(ScrollAnim {
        from,
        to,
        start: Instant::now(),
        duration: Duration::from_secs_f32(secs),
    });
}

/// The phase select's entry for the whole fight.
const ALL_PHASES: &str = "All phases";

/// A group of toolbar controls.
fn group() -> gpui::Div {
    div().flex().flex_none().items_center().gap(rem(0.25))
}

impl Render for SimpleTimelineGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::ui::perf::scope("SimpleTimelineGrid");
        let root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden();
        let (timeline, view, selected, colors, alias_display, lead_threshold_sec) = {
            let app = self.state.read(cx);
            let settings = app.app_settings();
            (
                app.timeline(),
                app.view().clone(),
                app.selected_instance().cloned(),
                app.ability_colors().clone(),
                settings.alias_display,
                app.view()
                    .show_lead_time
                    .then_some(settings.lead_time_threshold_sec),
            )
        };
        let Some(timeline) = timeline else {
            return root
                .items_center()
                .justify_center()
                .text_size(rem(0.9))
                .text_color(rgb_hex(theme::TEXT_MUTED))
                .child(NO_TIMELINE_TEXT)
                .into_any_element();
        };
        self.fight.set(timeline.metadata.fight_duration_sec);
        self.handle_jumps(cx);

        let selected_mit = selected
            .as_ref()
            .filter(|s| s.kind == ffxiv_timeline_core::state::timeline_store::SelectedKind::Mit)
            .map(|s| s.id.clone());
        let selected_boss = selected
            .as_ref()
            .filter(|s| s.kind == ffxiv_timeline_core::state::timeline_store::SelectedKind::Boss)
            .map(|s| s.id.clone());
        let display = DisplayOptions {
            column_width: view.column_width.column_width as f32,
            icon_size: view.simple_icon_size.icon_size as f32,
            show_coverage_markers: view.coverage_markers.show_coverage_markers,
            columns: view.simple_columns.clone(),
            row_toggles: true,
        };
        let grid = match self.grid.as_ref() {
            Some(g)
                if g.fresh(
                    &timeline,
                    &view,
                    selected_mit.as_deref(),
                    &colors,
                    alias_display,
                    lead_threshold_sec,
                    &display,
                ) =>
            {
                g.clone()
            }
            _ => {
                let reusable = self.grid.as_ref().filter(|g| {
                    g.model_fresh(
                        &timeline,
                        &view,
                        selected_mit.as_deref(),
                        &colors,
                        alias_display,
                        lead_threshold_sec,
                        &display,
                    )
                });
                let model = match reusable {
                    Some(g) => g.model.clone(),
                    None => {
                        let evaluation = self.state.read(cx).evaluation();
                        let hidden_type_ids = if view.hide_tank_busters {
                            tank_buster_type_ids(&timeline.boss_ability_types)
                        } else {
                            HashSet::new()
                        };
                        let hidden_mit_ids = if view.group_mitigation_only {
                            non_group_mit_ids(&timeline.roster, &timeline.mitigation_instances)
                        } else {
                            HashSet::new()
                        };
                        let model = Rc::new(GridModel::build_filtered(
                            &timeline,
                            &view.lanes.hidden_slot_ids,
                            display.show_coverage_markers,
                            selected_mit.as_deref(),
                            &colors,
                            alias_display,
                            Some(&evaluation),
                            lead_threshold_sec,
                            Some(RowFilter {
                                phase_position: phase_position_of(
                                    &timeline.phases,
                                    view.phase_focus.as_deref(),
                                ),
                                hidden_type_ids: &hidden_type_ids,
                                hidden_mit_ids: &hidden_mit_ids,
                                all_hits: view.simple_all_hits,
                                expansion: &view.series_expansion,
                            }),
                        ));
                        model
                    }
                };
                let metrics = GridMetrics::measure(window, &model, &display);
                let edges = Body {
                    model: &model,
                    display: display.clone(),
                    metrics: metrics.clone(),
                    table_w: 0.0,
                    filler: true,
                    live: None,
                }
                .edges(window);
                let mut top = HEADER_H;
                let tops = edges
                    .iter()
                    .map(|e| {
                        let t = top;
                        top += e.span;
                        t
                    })
                    .collect();
                let grid = Rc::new(GridCache {
                    timeline: timeline.clone(),
                    hidden: view.lanes.hidden_slot_ids.clone(),
                    coverage: display.show_coverage_markers,
                    selected_mit: selected_mit.clone(),
                    colors: colors.clone(),
                    alias_display,
                    phase_focus: view.phase_focus.clone(),
                    group_mitigation_only: view.group_mitigation_only,
                    hide_tank_busters: view.hide_tank_busters,
                    all_hits: view.simple_all_hits,
                    expansion: view.series_expansion.clone(),
                    columns: view.simple_columns.clone(),
                    lead_threshold_sec,
                    column_width: display.column_width,
                    icon_size: display.icon_size,
                    model,
                    metrics,
                    edges,
                    tops,
                });
                self.grid = Some(grid.clone());
                grid
            }
        };
        let model = &grid.model;
        let metrics = grid.metrics.clone();

        // Scroll box geometry from the last paint (classic scrollbars take 15px each when the
        // content overflows).
        let outer = self.outer.get();
        let (avail_w, avail_h) = (f32::from(outer.size.width), f32::from(outer.size.height));
        let min_w = metrics.min_table_width(true);
        let content_h =
            f32::from(self.scroll.max_offset().y) + f32::from(self.scroll.bounds().size.height);
        let mut need_v = content_h > avail_h + 0.5;
        let mut need_h = min_w > avail_w + 0.5;
        if need_v && !need_h {
            need_h = min_w > avail_w - SCROLLBAR + 0.5;
        }
        if need_h && !need_v {
            need_v = content_h > avail_h - SCROLLBAR + 0.5;
        }
        let viewport_w = (avail_w - if need_v { SCROLLBAR } else { 0.0 }).max(0.0);
        let viewport_h = (avail_h - if need_h { SCROLLBAR } else { 0.0 }).max(0.0);
        let table_w = min_w.max(viewport_w);

        if advance_scroll(&self.scroll_anim, &self.scroll) {
            window.request_animation_frame();
        }
        let (row_flash, chip_flash) = self.flash_strengths(window);

        // Only the rows near the viewport become elements (the others are spacers of the same
        // height), plus the rows something is waiting on: the scroll target, the open picker,
        // a running flash.
        let scroll_top = (-f32::from(self.scroll.offset().y)).max(0.0);
        let (lo, hi) = (
            scroll_top - ROW_MARGIN,
            scroll_top + viewport_h + ROW_MARGIN,
        );
        let mut forced: Vec<usize> = Vec::new();
        if let Some((kind, id)) = self.scroll_target.borrow().as_ref() {
            forced.extend(grid.item_of(*kind, id));
        }
        if let Some(picker) = &self.picker {
            forced.extend(model.items.iter().position(
                |item| matches!(item, GridItem::Hit(row) if row.row_index == picker.row_index),
            ));
        }
        if let Some((id, _)) = &row_flash {
            forced.extend(grid.item_of(ProbeKind::Row, id));
        }
        if let Some((id, _)) = &chip_flash {
            forced.extend(grid.item_of(ProbeKind::Chip, id));
        }
        let built: Vec<bool> = (0..model.items.len())
            .map(|i| {
                forced.contains(&i)
                    || (grid.tops[i] + grid.edges[i].span >= lo && grid.tops[i] <= hi)
            })
            .collect();
        let built_rows: Vec<(&str, f64)> = model
            .items
            .iter()
            .zip(&built)
            .filter_map(|(item, built)| match item {
                GridItem::Hit(row) if *built => Some((row.instance_id.as_str(), row.effect_time)),
                _ => None,
            })
            .collect();
        self.sync_time_fields(&built_rows, window, cx);

        // Callbacks of the live rows.
        let state = self.state.clone();
        let this = cx.entity();
        let placement = model.placement.clone();
        self.probe_built.set(false);
        let live = Live {
            on_select_boss: {
                let state = state.clone();
                Rc::new(move |id: String, _, cx| {
                    state.update(cx, |s, cx| s.select_boss_instance(&id, cx));
                })
            },
            on_select_mit: {
                let state = state.clone();
                Rc::new(move |id: String, _, cx| {
                    state.update(cx, |s, cx| s.select_mit_instance(&id, cx));
                })
            },
            on_remove_child: {
                let (state, placement) = (state.clone(), placement.clone());
                Rc::new(move |id: String, _, cx| {
                    let plan = remove_child_plan(placement.as_ref(), &id);
                    state.update(cx, |s, cx| {
                        s.edit(cx, |store, _| match plan {
                            RemoveChildPlan::Plain => store.remove_mitigation_instance(&id),
                            RemoveChildPlan::Restack(updates) => {
                                let updates: Vec<GatedRestackUpdate> =
                                    updates.into_iter().map(Into::into).collect();
                                store.apply_gated_restack(&updates, Some(&id));
                            }
                        });
                    });
                })
            },
            on_reanchor: {
                let (state, placement) = (state.clone(), placement.clone());
                Rc::new(move |effect_time: f64, _, cx| {
                    if placement.is_none() {
                        return;
                    }
                    let updates: Vec<GatedRestackUpdate> =
                        reanchor_updates(placement.as_ref(), effect_time)
                            .into_iter()
                            .map(Into::into)
                            .collect();
                    state.update(cx, |s, cx| {
                        s.edit(cx, |store, _| store.apply_gated_restack(&updates, None));
                    });
                })
            },
            on_toggle_series: {
                let state = state.clone();
                Rc::new(move |first_id: String, _, cx| {
                    state.update(cx, |s, cx| {
                        s.update_view(cx, |v| {
                            let all_hits = v.simple_all_hits;
                            v.series_expansion.toggle(&first_id, all_hits);
                        });
                    });
                })
            },
            on_open_picker: {
                let this = this.clone();
                Rc::new(move |(slot_id, row_index), window, cx| {
                    this.update(cx, |t, cx| t.open_picker(slot_id, row_index, window, cx));
                })
            },
            selected_mit,
            selected_boss,
            on_edit_time: {
                let this = this.clone();
                Rc::new(move |(id, effect_time): (String, f64), window, cx| {
                    this.update(cx, |t, cx| t.start_time_edit(&id, effect_time, window, cx));
                })
            },
            time_fields: self
                .time_fields
                .iter()
                .map(|(id, e)| (id.clone(), e.field.clone()))
                .collect(),
            row_flash,
            chip_flash,
            picker: self
                .picker
                .as_ref()
                .map(|p| (p.slot_id.clone(), p.row_index, p.view.clone())),
            tips_hidden: self.tips_hidden.clone(),
            probe: self.probe(),
        };
        self.tips_hidden.set(self.picker.is_some());

        let body = Body {
            model,
            display: display.clone(),
            metrics: metrics.clone(),
            table_w,
            filler: true,
            live: Some(&live),
        };
        let rows = body.rows_where(window, cx, &grid.edges, |i| built[i]);
        if !self.probe_built.get() {
            // The target is not on screen (hidden slot, deleted row): nothing to scroll to.
            *self.scroll_target.borrow_mut() = None;
        }
        let on_grab: table::GrabFn = {
            let this = this.clone();
            Rc::new(move |target, start_x, start_w, _, cx| {
                this.update(cx, |t, cx| {
                    t.col_drag = Some(ColDrag {
                        target,
                        start_x,
                        start_w,
                    });
                    cx.notify();
                });
            })
        };
        let header = header_row(window, model, &metrics, table_w, true, Some(&on_grab));

        // The header follows the grid's horizontal offset, clamped to the scrollable range: a
        // wheel or tilt step can overshoot it until the next layout clamps the scroll box.
        let header_x = self
            .scroll
            .offset()
            .x
            .clamp(-self.scroll.max_offset().x.max(px(0.0)), px(0.0));
        let content = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(table_w))
            .child(div().flex_none().h(px(HEADER_H)))
            .children(rows);
        let scroll_area = div()
            .id("simple-grid-scroll")
            .absolute()
            .top_0()
            .left_0()
            .w(px(viewport_w))
            .h(px(viewport_h))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .child(content);
        // Pinned to the viewport top and dragged along by the horizontal scroll.
        let sticky_header = div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(viewport_w))
            .h(px(HEADER_H + 1.0))
            .overflow_hidden()
            .child(div().absolute().top_0().left(header_x).child(header));

        let outer_cell = self.outer.clone();
        let scroll_box = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if outer_cell.get() != bounds {
                            outer_cell.set(bounds);
                            let this = this.clone();
                            window.defer(cx, move |_, cx| this.update(cx, |_, cx| cx.notify()));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(scroll_area)
            .child(sticky_header)
            .child(classic_scrollbars(
                "simple-grid-scrollbar",
                &self.scroll,
                need_v,
                need_h,
            ))
            .when(self.col_drag.is_some(), |d| d.child(self.drag_layer(cx)))
            // The wheel also scrolls over the scrollbar tracks (outside the scroll viewport).
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, window, cx| {
                let rel = ev.position - this.outer.get().origin;
                if rel.x <= px(viewport_w) && rel.y <= px(viewport_h) {
                    return;
                }
                let delta = ev.delta.pixel_delta(window.line_height());
                let (offset, max) = (this.scroll.offset(), this.scroll.max_offset());
                this.scroll.set_offset(point(
                    (offset.x + delta.x).clamp(-max.x, px(0.0)),
                    (offset.y + delta.y).clamp(-max.y, px(0.0)),
                ));
                cx.stop_propagation();
                cx.notify();
            }));

        let shown = display.show_coverage_markers;
        // Phase entries read "P1: name" / "I1: name"; a stale focus id counts as All.
        let phases = &timeline.phases;
        let phase_options: Vec<String> = std::iter::once(ALL_PHASES.to_string())
            .chain(
                phase_labels(phases)
                    .iter()
                    .zip(phases)
                    .map(|(l, p)| format!("{}: {}", l.prefix(), p.name)),
            )
            .collect();
        let focused = phase_position_of(phases, view.phase_focus.as_deref()).unwrap_or(0);
        self.phase_select
            .update(cx, |s, cx| s.set_options(&phase_options, focused, cx));
        self.column_slider
            .update(cx, |s, cx| s.set_value(f64::from(display.column_width), cx));
        self.icon_slider
            .update(cx, |s, cx| s.set_value(f64::from(display.icon_size), cx));
        let flag_toggle = |id: &'static str,
                           options: [(bool, &'static str); 2],
                           value: bool,
                           set: fn(&mut ViewSettings, bool)| {
            crate::ui::canvas::toolbar::flag_segmented(&self.state, id, options, value, set)
        };
        let coverage_toggle =
            Segmented::new("sg-coverage", ["Shown", "Hidden"], usize::from(!shown)).on_select({
                let state = self.state.clone();
                move |i, _, cx| {
                    if (i == 0) != shown {
                        state.update(cx, |s, cx| {
                            s.update_view(cx, |v| v.coverage_markers.toggle_coverage_markers());
                        });
                    }
                }
            });
        let toolbar =
            toolbar_row()
                .child(self.add_row.clone())
                .child(pair(
                    "Coverage",
                    group().child(coverage_toggle).into_any_element(),
                ))
                .child(pair(
                    "Columns",
                    group()
                        .child(self.column_slider.clone())
                        .child(readout(format!("{}px", display.column_width as i64)))
                        .into_any_element(),
                ))
                .child(pair(
                    "Icons",
                    group()
                        .child(self.icon_slider.clone())
                        .child(readout(format!("{}px", display.icon_size as i64)))
                        .into_any_element(),
                ))
                .child(pair(
                    "Lead time",
                    flag_toggle(
                        "sg-lead-time",
                        [(true, "Shown"), (false, "Hidden")],
                        view.show_lead_time,
                        |v, on| v.show_lead_time = on,
                    )
                    .into_any_element(),
                ))
                .child(pair(
                    "Hits",
                    flag_toggle(
                        "sg-all-hits",
                        HITS_OPTIONS,
                        view.simple_all_hits,
                        |v, on| {
                            v.simple_all_hits = on;
                            v.series_expansion.clear();
                        },
                    )
                    .into_any_element(),
                ))
                .child(pair(
                    "Show",
                    group()
                        .children(FixedColumn::ALL.into_iter().filter(|c| c.can_hide()).map(
                            |col| {
                                let state = self.state.clone();
                                ToolbarToggle::new(("sg-col-visible", col as usize), col.label())
                                    .selected(!view.simple_columns.is_hidden(col))
                                    .tooltip(format!("Show or hide the {} column", col.label()))
                                    .on_click(move |_, _, cx| {
                                        state.update(cx, |s, cx| {
                                            s.update_view(cx, |v| {
                                                let hidden = v.simple_columns.is_hidden(col);
                                                v.simple_columns.set_hidden(col, !hidden);
                                            });
                                        });
                                    })
                            },
                        ))
                        .when(!view.simple_columns.is_default(), |d| {
                            let state = self.state.clone();
                            d.child(
                                AppButton::new(
                                    "sg-columns-reset",
                                    ButtonLook::Kind(ButtonKind::Secondary(ButtonSize::Compact)),
                                )
                                .label("Reset")
                                .on_click(move |_, _, cx| {
                                    state.update(cx, |s, cx| {
                                        s.update_view(cx, |v| {
                                            v.simple_columns = ColumnLayout::default();
                                        });
                                    });
                                }),
                            )
                        })
                        .into_any_element(),
                ))
                .when(phases.len() >= 2, |d| {
                    d.child(pair("Phase", self.phase_select.clone().into_any_element()))
                })
                .child(pair(
                    "Mitigation",
                    flag_toggle(
                        "sg-mitigation-filter",
                        MITIGATION_FILTER_OPTIONS,
                        view.group_mitigation_only,
                        |v, on| v.group_mitigation_only = on,
                    )
                    .into_any_element(),
                ))
                .child(pair(
                    "Busters",
                    flag_toggle(
                        "sg-tank-buster-filter",
                        TANK_BUSTER_OPTIONS,
                        view.hide_tank_busters,
                        |v, on| v.hide_tank_busters = on,
                    )
                    .into_any_element(),
                ))
                .child(pair("Image", self.export.clone().into_any_element()));

        root.child(toolbar).child(scroll_box).into_any_element()
    }
}

// ─── The image export's render ────────────────────────────────────────────────

/// The grid body without any editing chrome, at its natural size: no toolbar, add overlays,
/// placement slots, filler column or inputs. Build the [`GridModel`] with `selected_mit_id:
/// None` and drop the rows with `empty == true` when "hide empty rows" is on.
pub struct StaticGrid {
    pub model: GridModel,
    pub display: DisplayOptions,
}

impl StaticGrid {
    pub fn new(model: GridModel, display: DisplayOptions) -> Self {
        Self { model, display }
    }
}

impl Render for StaticGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_static_grid(&self.model, &self.display, window, cx)
    }
}

/// The element form of [`StaticGrid`]: `width = min_table_width`, header row then body rows.
pub fn render_static_grid(
    model: &GridModel,
    display: &DisplayOptions,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let metrics = GridMetrics::measure(window, model, display);
    let table_w = metrics.min_table_width(false);
    let body = Body {
        model,
        display: display.clone(),
        metrics: metrics.clone(),
        table_w,
        filler: false,
        live: None,
    };
    let rows = body.rows(window, cx);
    // The header's rule straddles the first row's edge: draw the header last.
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(table_w))
        .bg(rgb_hex(theme::BG_APP))
        .font_family(theme::FONT_FAMILY)
        .text_size(rem(0.8))
        .text_color(rgb_hex(theme::TEXT_TOGGLE))
        .child(div().flex_none().h(px(HEADER_H)))
        .children(rows)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(header_row(window, model, &metrics, table_w, false, None)),
        )
}
