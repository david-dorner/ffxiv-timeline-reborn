//! Per-document data the lanes read every frame: damage marks, charge-row placement, gated
//! children, the gauge sub-lane cells and the resting bar extents.
//!
//! Everything here is a pure function of the document `Arc` (and, for the extents, of the
//! zoom), so it is built once per document and shared by every frame until the `Arc` changes.
//! Scrolling, hovering and dragging therefore never recompute it.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use gpui::{App, Global};

use ffxiv_timeline_core::{
    data::mit_library::{get_mit_by_id, get_shared_recast_partners},
    domain::{
        evaluate_timeline::TimelineEvaluation,
        placement::{resolve_sub_lane_placement, SubLanePlacement, SubLanePlacementArgs},
        types::{MitigationInstance, MitigationType, PlayerSlot, TimelineFile},
    },
    logic::{
        damage_chip::{player_damage_marks, DamageMark},
        gauge_sub_lane::{gauge_lane_content, GaugeLaneContent, GaugeLaneDef},
        mit_display::non_group_mit_ids,
        mit_sub_lane::{card_lane, CardLane},
    },
};

use super::{
    frame::CanvasFrame,
    mit_bar::{self, BarLayout, LayoutInput},
};
use crate::app::state::AppState;

/// The zoom and bar height a resting bar's layout depends on.
#[derive(Clone, Copy, PartialEq)]
struct ExtentKey {
    px_per_sec: u64,
    lane_duration_sec: u64,
    start_sec: u64,
    bar_h: u32,
}

impl ExtentKey {
    fn of(frame: &CanvasFrame, bar_h: f32) -> Self {
        Self {
            px_per_sec: frame.px_per_sec.to_bits(),
            lane_duration_sec: frame.lane_duration_sec.to_bits(),
            start_sec: frame.start_sec.to_bits(),
            bar_h: bar_h.to_bits(),
        }
    }
}

/// The resting layout of every bar of every charge-row of a lane, in row order.
pub type Layouts = Rc<Vec<Vec<Rc<BarLayout>>>>;

/// A card's lane: what the card is and the stretches it is in hand.
pub struct CardHand {
    pub lane: CardLane,
    pub spans: Vec<(f64, f64)>,
}

/// One (slot, mit type) sub-lane.
pub struct Lane {
    /// Set when the lane plays a card of the slot.
    pub card: Option<Rc<CardHand>>,
    pub placement: Rc<SubLanePlacement>,
    /// `placement.rows`, shared with the bars of each row.
    pub rows: Vec<Rc<Vec<MitigationInstance>>>,
    /// The placements gated on each instance of `rows`, in the same order.
    pub children: Vec<Vec<Rc<Vec<MitigationInstance>>>>,
    /// `placement.partner_instances`, shared with the bars.
    pub partner_instances: Rc<Vec<MitigationInstance>>,
    layouts: RefCell<Option<(ExtentKey, Layouts)>>,
}

impl Lane {
    /// The resting layouts of the lane's bars at the zoom of `frame`.
    pub fn layouts(
        &self,
        frame: &CanvasFrame,
        ty: &'static MitigationType,
        timeline: &TimelineFile,
        evaluation: &TimelineEvaluation,
        bar_h: f32,
    ) -> Layouts {
        let key = ExtentKey::of(frame, bar_h);
        if let Some((cached, layouts)) = self.layouts.borrow().as_ref() {
            if *cached == key {
                return layouts.clone();
            }
        }
        let layouts: Layouts = Rc::new(
            self.rows
                .iter()
                .zip(&self.children)
                .map(|(row, children)| {
                    row.iter()
                        .zip(children)
                        .map(|(inst, children)| {
                            Rc::new(mit_bar::rest_layout(&LayoutInput {
                                frame,
                                inst,
                                ty,
                                timeline,
                                evaluation,
                                children,
                                bar_h,
                            }))
                        })
                        .collect()
                })
                .collect(),
        );
        *self.layouts.borrow_mut() = Some((key, layouts.clone()));
        layouts
    }
}

pub struct LaneModel {
    timeline: Arc<TimelineFile>,
    evaluation: Arc<TimelineEvaluation>,
    children_of: HashMap<String, Rc<Vec<MitigationInstance>>>,
    no_children: Rc<Vec<MitigationInstance>>,
    marks: RefCell<HashMap<usize, Rc<Vec<DamageMark>>>>,
    lanes: RefCell<HashMap<(String, String), Rc<Lane>>>,
    /// Gauge sub-lane cells by (roster index, layout id of the lane).
    gauges: RefCell<HashMap<(usize, String), Rc<GaugeLaneContent>>>,
    /// The casts the Group mitigation filter hides, found on first use.
    non_group: std::cell::OnceCell<Rc<HashSet<String>>>,
}

impl LaneModel {
    fn build(timeline: Arc<TimelineFile>, evaluation: Arc<TimelineEvaluation>) -> Self {
        let mut grouped: HashMap<String, Vec<MitigationInstance>> = HashMap::new();
        for m in &timeline.mitigation_instances {
            if let Some(parent) = &m.parent_instance_id {
                grouped.entry(parent.clone()).or_default().push(m.clone());
            }
        }
        Self {
            children_of: grouped.into_iter().map(|(k, v)| (k, Rc::new(v))).collect(),
            no_children: Rc::new(Vec::new()),
            marks: RefCell::new(HashMap::new()),
            lanes: RefCell::new(HashMap::new()),
            gauges: RefCell::new(HashMap::new()),
            non_group: std::cell::OnceCell::new(),
            timeline,
            evaluation,
        }
    }

    /// Ids of the casts that only land on their caster, once per document.
    pub fn non_group_mit_ids(&self) -> Rc<HashSet<String>> {
        self.non_group
            .get_or_init(|| {
                Rc::new(non_group_mit_ids(
                    &self.timeline.roster,
                    &self.timeline.mitigation_instances,
                ))
            })
            .clone()
    }

    /// The model of the current document, built on the first call after the document changed.
    pub fn current(cx: &mut App) -> Option<Rc<LaneModel>> {
        let timeline = AppState::get(cx).read(cx).timeline()?;
        if let Some(model) = cx.default_global::<ModelCache>().0.as_ref() {
            if Arc::ptr_eq(&model.timeline, &timeline) {
                return Some(model.clone());
            }
        }
        let evaluation = AppState::get(cx).read(cx).evaluation();
        let model = Rc::new(LaneModel::build(timeline, evaluation));
        cx.default_global::<ModelCache>().0 = Some(model.clone());
        Some(model)
    }

    pub fn timeline(&self) -> &Arc<TimelineFile> {
        &self.timeline
    }

    pub fn evaluation(&self) -> &Arc<TimelineEvaluation> {
        &self.evaluation
    }

    /// The damage marks of the roster slot at `index`.
    pub fn marks(&self, index: usize) -> Rc<Vec<DamageMark>> {
        if let Some(marks) = self.marks.borrow().get(&index) {
            return marks.clone();
        }
        let marks = Rc::new(player_damage_marks(
            &self.evaluation.damage_by_time,
            index,
            &self.timeline.boss_ability_instances,
            self.timeline.roster.get(index).map(|s| s.id.as_str()),
        ));
        self.marks.borrow_mut().insert(index, marks.clone());
        marks
    }

    /// The placements gated on `parent_id` (the bar's auto-spawned children), in document order.
    pub fn children(&self, parent_id: &str) -> Rc<Vec<MitigationInstance>> {
        self.children_of
            .get(parent_id)
            .unwrap_or(&self.no_children)
            .clone()
    }

    /// The cells and short markers of one gauge sub-lane of the roster slot at `index`.
    pub fn gauge_content(&self, index: usize, lane: &GaugeLaneDef) -> Rc<GaugeLaneContent> {
        let key = (index, lane.layout_id.clone());
        if let Some(content) = self.gauges.borrow().get(&key) {
            return content.clone();
        }
        let content = Rc::new(gauge_lane_content(
            lane,
            index,
            &self.timeline,
            &self.evaluation.gauges,
            &self.evaluation.resolution,
            &|id| get_mit_by_id(id),
        ));
        self.gauges.borrow_mut().insert(key, content.clone());
        content
    }

    /// The placement of one (slot, mit type) sub-lane.
    pub fn lane(&self, slot: &PlayerSlot, ty: &'static MitigationType) -> Rc<Lane> {
        let key = (slot.id.clone(), ty.id.clone());
        if let Some(lane) = self.lanes.borrow().get(&key) {
            return lane.clone();
        }
        let all_mits = &self.timeline.mitigation_instances;
        let instances: Vec<MitigationInstance> = all_mits
            .iter()
            .filter(|m| m.player_slot_id == slot.id && m.type_id == ty.id)
            .cloned()
            .collect();
        let partner_types = get_shared_recast_partners(ty);
        let placement = resolve_sub_lane_placement(&SubLanePlacementArgs {
            mit_type: ty,
            slot_id: &slot.id,
            lane_instances: &instances,
            partner_types: &partner_types,
            all_mits,
            lookup_mit_type: &|id| get_mit_by_id(id),
            mit_states: &self.evaluation.per_instance,
        });
        let card = self
            .timeline
            .roster
            .iter()
            .position(|s| s.id == slot.id)
            .and_then(|index| card_lane(slot, index, ty))
            .map(|lane| {
                let spans =
                    lane.hand_spans(&self.evaluation, self.timeline.metadata.fight_duration_sec);
                Rc::new(CardHand { lane, spans })
            });
        let lane = Rc::new(Lane {
            card,
            rows: placement.rows.iter().map(|r| Rc::new(r.clone())).collect(),
            children: placement
                .rows
                .iter()
                .map(|row| row.iter().map(|m| self.children(&m.id)).collect())
                .collect(),
            partner_instances: Rc::new(placement.partner_instances.clone()),
            placement: Rc::new(placement),
            layouts: RefCell::new(None),
        });
        self.lanes.borrow_mut().insert(key, lane.clone());
        lane
    }
}

#[derive(Default)]
struct ModelCache(Option<Rc<LaneModel>>);
impl Global for ModelCache {}
