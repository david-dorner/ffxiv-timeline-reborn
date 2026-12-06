//! Single in-memory source of truth for the current timeline.
//!
//! Not a global and not reactive: a [`TimelineStore`] is a plain value owned by
//! the caller. The document is an `Arc<TimelineFile>` that is never mutated in
//! place -- every mutation that changes the document installs a NEW `Arc`, so a
//! caller detects change (and caches derived data) with `Arc::ptr_eq`. An
//! action that is a no-op leaves the same `Arc` in place and
//! does not stamp `updated_at`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::data::mit_library::{get_gated_children_of, get_mit_by_id};
use crate::domain::barrier_size::{clamp_mind, clamp_strength};
use crate::domain::coverage::{hit_lands_on, resolve_hit};
use crate::domain::damage::MitTypeLookup;
use crate::domain::evaluate_timeline::{compute_gating_states, resolve_mits};
use crate::domain::hit_series::{
    find_hit, flat_hits, last_hit_offset, resize_series, trim_series_to,
};
use crate::domain::job_hp::{
    clamp_slot_hp, job_has_mind, job_has_strength, resolve_default_hp, resolve_default_mind,
    resolve_default_strength, JobHpDefaults,
};
use crate::domain::phases::{default_phase_name, phase_labels};
use crate::domain::placement::{
    child_zone, first_free_child_time, parent_window_for_child, GATED_CHILD_MIN_GAP_SECONDS,
};
use crate::domain::sanitize_text::{
    normalize_name_for_compare, sanitize_description, sanitize_single_line_name,
};
use crate::domain::tank_buster::hit_series;
use crate::domain::types::{
    child_auto_spawns, effective_type, instance_active_duration_seconds, round_half_up, AmountRule,
    BossAbilityInstance, BossAbilityType, BossInstanceOverrides, BossTimelineFile, DamageType,
    FirstDraw, Job, JobOrUnset, MitAffects, MitigationInstance, MitigationType, MultiHit, Phase,
    PhaseKind, PlayerSlot, Roster, TankBuster, TargetPattern, TimelineFile,
    DEFAULT_HIT_SPACING_SEC, MAX_BASE_DAMAGE, MAX_BOSS_ABILITY_INSTANCES, MAX_BOSS_ABILITY_TYPES,
    MAX_DESC_LEN, MAX_FIGHT_DURATION_SEC, MAX_MITIGATION_INSTANCES, MAX_NAME_LEN, MAX_PHASES,
    MAX_PRE_PULL_SEC,
};
use crate::persistence::serialize::new_timeline as make_new_timeline;
use crate::state::clipboard::ClipboardItem;
use crate::util::{format_number, new_id, now_iso, trim_whitespace, truncate_utf16};

// Plausible FFXIV per-slot HP range -- defined in the pure domain layer so the
// Job HP defaults config and the timeline store share one source. Re-exported
// here for callers of the store.
pub use crate::domain::job_hp::{SLOT_HP_MAX, SLOT_HP_MIN};

// ─── Inputs ─────────────────────────────────────────────────────────────────

/// Fields of a new boss ability type (everything but its id).
#[derive(Clone, Debug, PartialEq)]
pub struct BossTypeInput {
    pub name: String,
    pub base_damage: f64,
    pub damage_type: DamageType,
    pub target_pattern: TargetPattern,
    pub boss_targetable: bool,
    pub description: Option<String>,
    /// Present => a tank buster.
    pub tank_buster: Option<TankBuster>,
    /// Blank = no alias.
    pub alias: Option<String>,
    /// Hit series of a regular ability; ignored for a tank buster and for one hit.
    pub multi_hit: Option<MultiHit>,
}

/// Partial update of a [`BossTypeInput`]. `None` = leave the field unchanged.
/// (No field needs `Option<Option<_>>`; an emptied description is
/// stored as `Some("")`, a blank alias clears it, and a `multi_hit` of one hit
/// clears the series.)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossTypePatch {
    pub name: Option<String>,
    pub base_damage: Option<f64>,
    pub damage_type: Option<DamageType>,
    pub target_pattern: Option<TargetPattern>,
    pub boss_targetable: Option<bool>,
    pub description: Option<String>,
    /// Tank-buster settings; only applies to a type that already is a tank buster.
    pub tank_buster: Option<TankBuster>,
    pub alias: Option<String>,
    /// Only applies to a type that is not a tank buster.
    pub multi_hit: Option<MultiHit>,
}

/// What [`TimelineStore::paste_clipboard_item`] created.
#[derive(Clone, Debug, PartialEq)]
pub struct Pasted {
    pub kind: SelectedKind,
    pub id: String,
    /// Where the copy landed, after clamping to the legal range.
    pub effect_time: f64,
}

/// Fields of a new boss ability instance (everything but its id, observed damage
/// and no-full-heal slots).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossInstanceInput {
    pub type_id: String,
    pub effect_time: f64,
    pub target_slot_ids: Vec<String>,
    pub overrides: BossInstanceOverrides,
    /// Hits this placement lands; `None` = the type's own series. Two or more make
    /// one placement owning a [`HitSeries`](crate::domain::types::HitSeries).
    pub hits: Option<u8>,
    /// Spacing of those hits; `None` = the type's own spacing.
    pub hit_spacing_sec: Option<f64>,
}

/// Partial update of a [`BossInstanceInput`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossInstancePatch {
    pub type_id: Option<String>,
    pub effect_time: Option<f64>,
    pub target_slot_ids: Option<Vec<String>>,
    /// Replaces the whole set of overrides.
    pub overrides: Option<BossInstanceOverrides>,
    /// The placement's label; blank clears it.
    pub label: Option<String>,
}

/// Partial update of the hit series of a placement. `None` = leave unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossSeriesPatch {
    /// `1..=MAX_TANK_BUSTER_HITS`; 1 makes the placement a single hit again.
    pub hits: Option<u8>,
    /// Whole seconds between hits that have no offset of their own.
    pub hit_spacing_sec: Option<f64>,
}

/// Partial update of one hit of a series. `None` = leave unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesHitPatch {
    /// Seconds after the placement's effect time: `Some(None)` returns the hit to
    /// the spacing. Ignored on the first hit.
    pub offset_sec: Option<Option<f64>>,
    /// The hit's label; blank clears it.
    pub label: Option<String>,
    /// Replaces the hit's own overrides (applied over the placement's).
    pub overrides: Option<BossInstanceOverrides>,
    /// The hit's own targets: `Some(None)` returns the hit to the placement's.
    pub target_slot_ids: Option<Option<Vec<String>>>,
}

/// Fields of a new mitigation instance (everything but its id and coverage
/// overrides).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MitInstanceInput {
    pub type_id: String,
    pub player_slot_id: String,
    pub effect_time: f64,
    pub target_slot_ids: Vec<String>,
    pub charge_row: Option<u32>,
    pub parent_instance_id: Option<String>,
    pub held_duration_seconds: Option<f64>,
}

/// Partial update of a [`MitInstanceInput`]. `None` = leave unchanged (see
/// [`BossTypePatch`]).
///
/// The last four fields are per-instance overrides that can also be cleared:
/// `Some(None)` clears, `Some(Some(v))` sets. The store normalises what it
/// stores against the instance's type: a value that does not apply, or that
/// changes nothing, is stored as absent. See
/// [`TimelineStore::update_mitigation_instance`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MitInstancePatch {
    pub type_id: Option<String>,
    pub player_slot_id: Option<String>,
    pub effect_time: Option<f64>,
    pub target_slot_ids: Option<Vec<String>>,
    pub charge_row: Option<u32>,
    pub parent_instance_id: Option<String>,
    pub held_duration_seconds: Option<f64>,
    /// Seconds after `effect_time` at which everything the cast applied stops.
    pub end_after_seconds: Option<Option<f64>>,
    /// Slots an everyone-effect is limited to.
    pub only_slot_ids: Option<Option<Vec<String>>>,
    /// Assume a critical heal.
    pub crit: Option<bool>,
    /// The amount of a type with an amount rule.
    pub amount: Option<Option<u32>>,
}

/// The start time and name of a phase to add.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseInput {
    pub start_time: f64,
    pub name: String,
    pub kind: PhaseKind,
}

/// One entry of the `updates` batch of [`TimelineStore::apply_gated_restack`].
#[derive(Clone, Debug, PartialEq)]
pub struct GatedRestackUpdate {
    pub id: String,
    pub effect_time: f64,
}

// ─── Errors ─────────────────────────────────────────────────────────────────

/// One of the four unbounded collections (boss ability types/instances, mit
/// instances, phases). Caps sit at roughly 5-10x a realistic fight, so a planner
/// never bumps them -- the cap guards against runaway imports and
/// programmatic-loop accidents. See `domain::types` `MAX_*` constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitCollection {
    BossAbilityTypes,
    BossAbilityInstances,
    MitigationInstances,
    Phases,
}

impl LimitCollection {
    /// The collection's name as it appears in error messages (`"boss_ability_types"`, ...).
    pub const fn as_str(self) -> &'static str {
        match self {
            LimitCollection::BossAbilityTypes => "boss_ability_types",
            LimitCollection::BossAbilityInstances => "boss_ability_instances",
            LimitCollection::MitigationInstances => "mitigation_instances",
            LimitCollection::Phases => "phases",
        }
    }
}

/// Failures of store actions: duplicate name, empty name, collection limit
/// exceeded and rejected phase edit. `Display` is the user-facing message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// Boss ability type names are unique within a timeline among tank busters and
    /// among regular abilities (a buster and a regular ability may share one).
    /// Compared case-insensitively after trim so "Replication I" and " replication i "
    /// collide. Carries the clipped (stored-form) name.
    DuplicateName { name: String, tank_buster: bool },
    /// Required name fields (today: boss ability type name) must contain at least
    /// one non-whitespace character. UI surfaces this as a field error; the store
    /// rejects to defend non-UI callers.
    EmptyName,
    LimitExceeded {
        collection: LimitCollection,
        cap: usize,
    },
    /// Raised when an input would break the phases-tile-the-timeline invariant.
    /// Callers (modal, panel) surface the message inline.
    PhaseRejected(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::DuplicateName { name, tank_buster } => {
                let kind = if *tank_buster {
                    "tank buster"
                } else {
                    "boss ability"
                };
                write!(
                    f,
                    "A {kind} named \"{name}\" already exists in this timeline."
                )
            }
            StoreError::EmptyName => f.write_str("Name is required."),
            StoreError::LimitExceeded { collection, cap } => write!(
                f,
                "Cannot add more than {cap} {} to a single timeline.",
                collection.as_str().replace('_', " ")
            ),
            StoreError::PhaseRejected(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for StoreError {}

// ─── Selection ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectedKind {
    Boss,
    Mit,
}

/// At most one instance is selected at a time, across boss and mit kinds.
/// Selecting one clears the other; deselecting clears the field entirely.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedInstance {
    pub kind: SelectedKind,
    pub id: String,
}

// ─── Helpers ────────────────────────────────────────────────────────────────

/// A tank buster never has the raidwide pattern (it lands on tanks only).
fn normalize_tank_buster_pattern(t: &mut BossAbilityType) {
    if t.tank_buster.is_some() && t.target_pattern == TargetPattern::Raidwide {
        t.target_pattern = TargetPattern::Targeted;
    }
}

/// Overrides as stored: damage clamped, and every field that matches `ty` (or does not
/// apply to it -- a raidwide buster, `all_tanks` on a regular ability) dropped.
fn normalize_overrides(o: &BossInstanceOverrides, ty: &BossAbilityType) -> BossInstanceOverrides {
    let is_buster = ty.tank_buster.is_some();
    BossInstanceOverrides {
        base_damage: o
            .base_damage
            .map(clamp_base_damage)
            .filter(|v| *v != ty.base_damage),
        damage_type: o.damage_type.filter(|v| *v != ty.damage_type),
        target_pattern: o
            .target_pattern
            .filter(|v| *v != ty.target_pattern && !(is_buster && *v == TargetPattern::Raidwide)),
        boss_targetable: o.boss_targetable.filter(|v| *v != ty.boss_targetable),
        all_tanks: o
            .all_tanks
            .filter(|v| ty.tank_buster.is_some_and(|tb| tb.all_tanks != *v)),
    }
}

/// A regular ability's series as stored: clamped, and absent for a single hit.
fn normalize_multi_hit(mh: Option<MultiHit>) -> Option<MultiHit> {
    mh.map(MultiHit::clamped).filter(|mh| mh.hits > 1)
}

/// The number in a default phase name (`"Phase 3"`, `"Intermission 1"`), if it is one.
fn is_default_phase_name(name: &str) -> bool {
    ["Phase ", "Intermission "].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    })
}

fn clamp_base_damage(n: f64) -> f64 {
    MAX_BASE_DAMAGE.min(0.0_f64.max(round_half_up(n)))
}

/// Sanitizes to a single line and truncates to `MAX_NAME_LEN` UTF-16 units -- no trim (typing buffer).
fn clip_name(s: &str) -> String {
    let sanitized = sanitize_single_line_name(s);
    truncate_utf16(&sanitized, MAX_NAME_LEN).to_string()
}

/// A trimmed alias; `None` when nothing is left.
fn clip_alias(s: &str) -> Option<String> {
    Some(clip_name_trimmed(s)).filter(|a| !a.is_empty())
}

/// Same as [`clip_name`], then trimmed.
fn clip_name_trimmed(s: &str) -> String {
    let sanitized = sanitize_single_line_name(s);
    trim_whitespace(truncate_utf16(&sanitized, MAX_NAME_LEN)).to_string()
}

/// Sanitizes a description and truncates it to `MAX_DESC_LEN` UTF-16 units.
fn clip_description(s: &str) -> String {
    let sanitized = sanitize_description(s);
    truncate_utf16(&sanitized, MAX_DESC_LEN).to_string()
}

/// Move the item at `from` to `to`, shifting the rest (remove, then insert). A
/// `to` past the end appends. A `from` past the end is left untouched.
/// Gives a tank slot its job's default Strength as a default-derived value; a job
/// with no default leaves the slot with no Strength.
fn seed_strength(slot: &mut PlayerSlot, job: Job, defaults: &JobHpDefaults) {
    slot.strength = resolve_default_strength(job, defaults);
    slot.strength_manual = slot.strength.map(|_| false);
}

fn move_within<T>(items: &mut [T], from: usize, to: usize) {
    if from >= items.len() {
        return;
    }
    let to = to.min(items.len() - 1);
    if from < to {
        items[from..=to].rotate_left(1);
    } else {
        items[to..=from].rotate_right(1);
    }
}

// ─── Store ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct TimelineStore {
    timeline: Option<Arc<TimelineFile>>,
    selected_instance: Option<SelectedInstance>,
}

impl TimelineStore {
    pub fn new() -> TimelineStore {
        TimelineStore::default()
    }

    pub fn timeline(&self) -> Option<&Arc<TimelineFile>> {
        self.timeline.as_ref()
    }

    pub fn selected_instance(&self) -> Option<&SelectedInstance> {
        self.selected_instance.as_ref()
    }

    /// Index of the placement owning the selected boss hit in `tl`, if any.
    fn selected_boss_index(&self, tl: &TimelineFile) -> Option<usize> {
        let sel = self
            .selected_instance
            .as_ref()
            .filter(|s| s.kind == SelectedKind::Boss)?;
        find_hit(&tl.boss_ability_instances, &sel.id).map(|r| r.instance_index)
    }

    /// A private deep copy of the current document to edit; `None` without one.
    fn working_copy(&self) -> Option<TimelineFile> {
        self.timeline.as_deref().cloned()
    }

    /// Stamp `updated_at` on every mutation so auto-save can diff cheaply later,
    /// and install the result as a NEW `Arc`.
    fn install(&mut self, mut next: TimelineFile) {
        next.metadata.updated_at = now_iso();
        self.timeline = Some(Arc::new(next));
    }

    // ── Document lifecycle ──

    /// Replace the document with a fresh one, clearing selection.
    pub fn new_timeline(&mut self, name: &str) {
        self.timeline = Some(Arc::new(make_new_timeline(name)));
        self.selected_instance = None;
    }

    /// Install a loaded document as-is (no `updated_at` stamp), clearing selection.
    /// Takes a `TimelineFile` or an `Arc<TimelineFile>` (undo/redo restore snapshots
    /// through this).
    pub fn load_timeline(&mut self, file: impl Into<Arc<TimelineFile>>) {
        self.timeline = Some(file.into());
        self.selected_instance = None;
    }

    pub fn close_timeline(&mut self) {
        self.timeline = None;
        self.selected_instance = None;
    }

    /// Wipes boss ability types/instances, mitigation instances, and phases.
    /// Preserves roster and metadata (boss_name, fight_duration_sec).
    pub fn clear_timeline(&mut self) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        next.boss_ability_types = Vec::new();
        next.boss_ability_instances = Vec::new();
        next.mitigation_instances = Vec::new();
        next.phases = Vec::new();
        self.install(next);
        self.selected_instance = None;
    }

    /// Boss-timeline import: replaces the destination Timeline's boss types and
    /// instances with the imported payload, wipes mitigation instances (boss-
    /// anchored), bumps boss_name, and extends fight_duration_sec upward only.
    pub fn replace_boss_timeline(&mut self, imported: &BossTimelineFile) -> Result<(), StoreError> {
        // Hard caps on the imported payload -- the deserializer also enforces
        // these, but a call from any other (programmatic)
        // path must hit the same gate. Checked even without a loaded timeline.
        if imported.boss_ability_types.len() > MAX_BOSS_ABILITY_TYPES {
            return Err(StoreError::LimitExceeded {
                collection: LimitCollection::BossAbilityTypes,
                cap: MAX_BOSS_ABILITY_TYPES,
            });
        }
        if imported.boss_ability_instances.len() > MAX_BOSS_ABILITY_INSTANCES {
            return Err(StoreError::LimitExceeded {
                collection: LimitCollection::BossAbilityInstances,
                cap: MAX_BOSS_ABILITY_INSTANCES,
            });
        }
        if imported.phases.len() > MAX_PHASES {
            return Err(StoreError::LimitExceeded {
                collection: LimitCollection::Phases,
                cap: MAX_PHASES,
            });
        }
        let Some(mut next) = self.working_copy() else {
            return Ok(());
        };
        let max_effect = imported
            .boss_ability_instances
            .iter()
            .fold(0.0_f64, |m, i| m.max(i.effect_time + last_hit_offset(i)));
        // Extend upward to fit the import, but never past MAX_FIGHT_DURATION_SEC.
        // Instances/phases past the cap are culled the same way set_fight_duration
        // does -- the cap is the app-wide invariant, not import-exempt.
        let next_duration =
            MAX_FIGHT_DURATION_SEC.min(next.metadata.fight_duration_sec.max(max_effect));
        let surviving_instances: Vec<BossAbilityInstance> = imported
            .boss_ability_instances
            .iter()
            .filter(|i| i.effect_time <= next_duration)
            .cloned()
            .map(|mut i| {
                trim_series_to(&mut i, next_duration);
                i
            })
            .collect();
        let culled_phases: Vec<Phase> = imported
            .phases
            .iter()
            .filter(|p| p.start_time < next_duration)
            .cloned()
            .collect();
        let surviving_phases = if culled_phases.len() >= 2 {
            culled_phases
        } else {
            Vec::new()
        };
        next.metadata.boss_name = imported.boss_name.clone();
        next.metadata.fight_duration_sec = next_duration;
        next.boss_ability_types = imported.boss_ability_types.clone();
        next.boss_ability_instances = surviving_instances;
        next.mitigation_instances = Vec::new();
        next.phases = surviving_phases;
        self.install(next);
        self.selected_instance = None;
        Ok(())
    }

    // ── Metadata ──

    /// Typing buffer for the fight-name input -- accepts raw value (including
    /// whitespace mid-edit). The UI applies the "Untitled Timeline" fallback on
    /// blur. The deserialize path applies the same fallback on import.
    pub fn set_name(&mut self, name: &str) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        next.metadata.name = clip_name(name);
        self.install(next);
    }

    /// Typing buffer for the boss-name input -- see [`Self::set_name`] for the
    /// rule. UI applies the "Boss Name" fallback on blur; deserialize falls back on
    /// import.
    pub fn set_boss_name(&mut self, name: &str) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        next.metadata.boss_name = clip_name(name);
        self.install(next);
    }

    pub fn set_fight_duration(&mut self, sec: f64) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let clamped = MAX_FIGHT_DURATION_SEC.min(1.0_f64.max(round_half_up(sec)));
        next.boss_ability_instances
            .retain(|i| i.effect_time <= clamped);
        for inst in &mut next.boss_ability_instances {
            trim_series_to(inst, clamped);
        }
        // A mit's footprint may legally extend past the timeline end (the buff
        // outlasts the encounter); only drop mits whose effect_time itself is
        // now past the new end.
        next.mitigation_instances
            .retain(|m| m.effect_time <= clamped);
        // Phases must remain strictly inside the timeline (first phase pinned at
        // 0; all others < fight_duration_sec). Dropping to a single survivor
        // collapses the UI back to the empty-phases case.
        next.phases.retain(|p| p.start_time < clamped);
        if next.phases.len() < 2 {
            next.phases = Vec::new();
        }
        next.metadata.fight_duration_sec = clamped;
        let selection_still_valid = match &self.selected_instance {
            None => true,
            Some(sel) => match sel.kind {
                SelectedKind::Boss => find_hit(&next.boss_ability_instances, &sel.id).is_some(),
                SelectedKind::Mit => next.mitigation_instances.iter().any(|m| m.id == sel.id),
            },
        };
        self.install(next);
        if !selection_still_valid {
            self.selected_instance = None;
        }
    }

    /// Pre-pull section size (Start = -sec). Clamped to `[0, MAX_PRE_PULL_SEC]`;
    /// shrinking culls mits left of the new Start, mirroring `set_fight_duration`.
    pub fn set_pre_pull_duration(&mut self, sec: f64) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let clamped = MAX_PRE_PULL_SEC.min(0.0_f64.max(round_half_up(sec)));
        // Mits left of the new Start are culled -- the symmetric rule to
        // set_fight_duration's cull past the right edge. Boss instances and phases
        // never sit pre-pull, so only mits are affected. A surviving gated child
        // whose parent was culled goes with it (children may sit later than a
        // pre-pull parent, so the time filter alone can't catch them).
        next.mitigation_instances
            .retain(|m| m.effect_time >= -clamped);
        let survivor_ids: HashSet<String> = next
            .mitigation_instances
            .iter()
            .map(|m| m.id.clone())
            .collect();
        next.mitigation_instances.retain(|m| {
            m.parent_instance_id
                .as_ref()
                .is_none_or(|p| survivor_ids.contains(p))
        });
        next.metadata.pre_pull_duration_sec = Some(clamped);
        let selection_still_valid = match &self.selected_instance {
            None => true,
            Some(sel) => {
                sel.kind == SelectedKind::Boss
                    || next.mitigation_instances.iter().any(|m| m.id == sel.id)
            }
        };
        self.install(next);
        if !selection_still_valid {
            self.selected_instance = None;
        }
    }

    // ── Roster ──

    /// A job change orphans the slot's mits (cascaded out), re-seeds its HP
    /// (for a healer its Mind, for a tank its Strength when the job has a default)
    /// from the job defaults and clears its first draw. No-op (same `Arc`, no stamp) when the slot index
    /// is out of range or the job is unchanged. The selection is left alone even if
    /// the selected mit was cascaded out. The picker UI confirms with the user
    /// before invoking this when the drop count is nonzero.
    pub fn set_slot_job(&mut self, slot_idx: usize, job: JobOrUnset, defaults: &JobHpDefaults) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let Some(existing) = tl.roster.get(slot_idx) else {
            return;
        };
        if existing.job == job {
            return;
        }
        let existing_id = existing.id.clone();
        let mut next = tl.clone();
        // Re-seed HP from the Job HP default and clear the hand-tuned flag -- a
        // job change is the one reset point. An `unset` slot carries no HP
        // (data-model invariant), so drop both fields.
        let slot = &mut next.roster[slot_idx];
        slot.job = job;
        slot.hp = None;
        slot.hp_manual = None;
        slot.mind = None;
        slot.mind_manual = None;
        slot.strength = None;
        slot.strength_manual = None;
        slot.first_draw = None;
        if let JobOrUnset::Job(j) = job {
            slot.hp = Some(resolve_default_hp(j, defaults));
            slot.hp_manual = Some(false);
            if job_has_mind(j) {
                slot.mind = Some(resolve_default_mind(j, defaults));
                slot.mind_manual = Some(false);
            }
            if job_has_strength(j) {
                seed_strength(slot, j, defaults);
            }
        }
        // A job change orphans the slot's mits -- the mit library is keyed by
        // job, so existing entries would no longer surface in any sub-lane.
        // Cascade them out (mirrors set_fight_duration's instance cascade).
        next.mitigation_instances
            .retain(|m| m.player_slot_id != existing_id);
        self.install(next);
    }

    /// Empty/whitespace-only label clears the field (back to the job-code
    /// fallback). `None` clears it too. An out-of-range slot index still stamps
    /// `updated_at` (the roster is mapped unconditionally).
    pub fn set_slot_label(&mut self, slot_idx: usize, label: Option<&str>) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let final_label = label
            .map(clip_name_trimmed)
            .filter(|trimmed| !trimmed.is_empty());
        if let Some(slot) = next.roster.get_mut(slot_idx) {
            slot.name_label = final_label;
        }
        self.install(next);
    }

    /// Sets the Mind of a healer slot: `Some(v)` stores `clamp_mind(v)` as a
    /// hand-typed value (sticky, `mind_manual`); `None` (or a non-finite value)
    /// reverts the slot to its job's default Mind (default-derived). No-op (same
    /// `Arc`, no stamp) when the slot index is out of range or the slot's job is
    /// not a healer.
    pub fn set_slot_mind(&mut self, slot_idx: usize, mind: Option<f64>, defaults: &JobHpDefaults) {
        let healer = self
            .timeline
            .as_deref()
            .and_then(|tl| tl.roster.get(slot_idx))
            .and_then(|slot| slot.job.job())
            .filter(|j| job_has_mind(*j));
        let Some(job) = healer else {
            return;
        };
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let slot = &mut next.roster[slot_idx];
        match mind.filter(|m| m.is_finite()) {
            Some(value) => {
                slot.mind = Some(clamp_mind(value));
                slot.mind_manual = Some(true);
            }
            None => {
                slot.mind = Some(resolve_default_mind(job, defaults));
                slot.mind_manual = Some(false);
            }
        }
        self.install(next);
    }

    /// Sets the Strength of a tank slot: `Some(v)` stores `clamp_strength(v)` as a
    /// hand-typed value (sticky, `strength_manual`); `None` (or a non-finite value)
    /// reverts the slot to its job's default Strength (default-derived), which is
    /// no Strength when the job has no default. No-op (same `Arc`, no stamp) when
    /// the slot index is out of range or the slot's job is not a tank.
    pub fn set_slot_strength(
        &mut self,
        slot_idx: usize,
        strength: Option<f64>,
        defaults: &JobHpDefaults,
    ) {
        let tank = self
            .timeline
            .as_deref()
            .and_then(|tl| tl.roster.get(slot_idx))
            .and_then(|slot| slot.job.job())
            .filter(|j| job_has_strength(*j));
        let Some(job) = tank else {
            return;
        };
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let slot = &mut next.roster[slot_idx];
        match strength.filter(|s| s.is_finite()) {
            Some(value) => {
                slot.strength = Some(clamp_strength(value));
                slot.strength_manual = Some(true);
            }
            None => seed_strength(slot, job, defaults),
        }
        self.install(next);
    }

    /// Sets which draw an Astrologian slot makes first: `Some(Umbral)` or `None`
    /// (Astral, the default). No-op (same `Arc`, no stamp) when the slot index is
    /// out of range, the slot's job is not Astrologian, or the value is unchanged.
    pub fn set_slot_first_draw(&mut self, slot_idx: usize, first_draw: Option<FirstDraw>) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let Some(slot) = tl.roster.get(slot_idx) else {
            return;
        };
        if slot.job != JobOrUnset::Job(Job::AST) || slot.first_draw == first_draw {
            return;
        }
        let mut next = tl.clone();
        next.roster[slot_idx].first_draw = first_draw;
        self.install(next);
    }

    /// `None` is the reset gesture: clearing the input reverts a job-holding slot
    /// to its Job HP default (default-derived); an `unset` slot drops HP entirely.
    /// `Some(hp)` is a hand-typed value, clamped inside the plausible FFXIV range
    /// and marked sticky (`hp_manual`) -- also on an `unset` slot. An
    /// out-of-range slot index still stamps `updated_at`.
    pub fn set_slot_hp(&mut self, slot_idx: usize, hp: Option<f64>, defaults: &JobHpDefaults) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        if let Some(slot) = next.roster.get_mut(slot_idx) {
            slot.hp = None;
            slot.hp_manual = None;
            match hp {
                None => {
                    if let JobOrUnset::Job(j) = slot.job {
                        slot.hp = Some(resolve_default_hp(j, defaults));
                        slot.hp_manual = Some(false);
                    }
                }
                Some(value) => {
                    // The UI surfaces the live-validation signal but the store
                    // is the last line of defense.
                    slot.hp = Some(clamp_slot_hp(value));
                    slot.hp_manual = Some(true);
                }
            }
        }
        self.install(next);
    }

    /// Move the slot at `from_idx` to `to_idx`, shifting the rest. A document
    /// mutation: permutes the persisted roster AND every boss instance's
    /// position-keyed `observed_damage[].damage_per_player` in lockstep. No mit
    /// cascade (mits bind by slot ID), no confirmation, selection untouched.
    /// Out-of-range or no-op indices are ignored (same `Arc`, no stamp).
    pub fn reorder_slot(&mut self, from_idx: usize, to_idx: usize) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let n = tl.roster.len(); // 8
        if from_idx == to_idx || from_idx >= n || to_idx >= n {
            return;
        }
        let mut next = tl.clone();
        move_within(&mut next.roster, from_idx, to_idx);
        // Keep position-keyed observed damage aligned with the new order.
        for inst in &mut next.boss_ability_instances {
            for entry in &mut inst.observed_damage {
                move_within(&mut entry.damage_per_player, from_idx, to_idx);
            }
        }
        self.install(next);
    }

    /// Re-seed every default-derived, job-holding slot from the current job
    /// defaults: HP for every job, Mind for the healers, Strength for the tanks, each
    /// on its own flag. Skips hand-tuned (`hp_manual` / `mind_manual` /
    /// `strength_manual`) values and `unset` slots; a batch that
    /// never routes through `set_slot_job` (so it cannot wipe mits).
    pub fn apply_job_defaults_to_roster(&mut self, defaults: &JobHpDefaults) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        for slot in &mut next.roster {
            // Skip hand-tuned and unset slots; re-seed only default-derived ones.
            let JobOrUnset::Job(job) = slot.job else {
                continue;
            };
            if slot.hp_manual != Some(true) {
                slot.hp = Some(resolve_default_hp(job, defaults));
                slot.hp_manual = Some(false);
            }
            if job_has_mind(job) && !slot.mind_is_manual() {
                slot.mind = Some(resolve_default_mind(job, defaults));
                slot.mind_manual = Some(false);
            }
            if job_has_strength(job) && !slot.strength_is_manual() {
                seed_strength(slot, job, defaults);
            }
        }
        self.install(next);
    }

    // ── Boss ability types ──

    /// Returns the new type's id. With no loaded timeline nothing is added but an
    /// id is still returned. Validation order: empty name,
    /// type cap, duplicate name.
    pub fn add_boss_ability_type(&mut self, input: BossTypeInput) -> Result<String, StoreError> {
        let id = new_id();
        let clipped_name = clip_name_trimmed(&input.name);
        if clipped_name.is_empty() {
            return Err(StoreError::EmptyName);
        }
        if let Some(tl) = self.timeline.as_deref() {
            if tl.boss_ability_types.len() >= MAX_BOSS_ABILITY_TYPES {
                return Err(StoreError::LimitExceeded {
                    collection: LimitCollection::BossAbilityTypes,
                    cap: MAX_BOSS_ABILITY_TYPES,
                });
            }
            let target = normalize_name_for_compare(&clipped_name);
            let is_buster = input.tank_buster.is_some();
            if tl.boss_ability_types.iter().any(|t| {
                t.tank_buster.is_some() == is_buster
                    && normalize_name_for_compare(&t.name) == target
            }) {
                return Err(StoreError::DuplicateName {
                    name: clipped_name,
                    tank_buster: is_buster,
                });
            }
        }
        let Some(mut next) = self.working_copy() else {
            return Ok(id);
        };
        next.boss_ability_types.push(BossAbilityType {
            id: id.clone(),
            name: clipped_name,
            base_damage: clamp_base_damage(input.base_damage),
            damage_type: input.damage_type,
            target_pattern: input.target_pattern,
            boss_targetable: input.boss_targetable,
            description: input.description.as_deref().map(clip_description),
            tank_buster: input.tank_buster.map(TankBuster::clamped),
            alias: input.alias.as_deref().and_then(clip_alias),
            multi_hit: if input.tank_buster.is_some() {
                None
            } else {
                normalize_multi_hit(input.multi_hit)
            },
        });
        if let Some(t) = next.boss_ability_types.last_mut() {
            normalize_tank_buster_pattern(t);
        }
        self.install(next);
        Ok(id)
    }

    /// Patch a type (unknown id still stamps `updated_at`). A rejected
    /// name (empty / duplicate of ANOTHER type) leaves the store untouched.
    pub fn update_boss_ability_type(
        &mut self,
        id: &str,
        patch: BossTypePatch,
    ) -> Result<(), StoreError> {
        let Some(tl) = self.timeline.as_deref() else {
            return Ok(());
        };
        let clipped_name = patch.name.as_deref().map(clip_name_trimmed);
        if let Some(name) = &clipped_name {
            if name.is_empty() {
                return Err(StoreError::EmptyName);
            }
            let target = normalize_name_for_compare(name);
            // A type's kind never changes, so its own kind scopes the comparison.
            let is_buster = tl
                .boss_ability_types
                .iter()
                .find(|t| t.id == id)
                .is_some_and(|t| t.tank_buster.is_some());
            if tl.boss_ability_types.iter().any(|t| {
                t.id != id
                    && t.tank_buster.is_some() == is_buster
                    && normalize_name_for_compare(&t.name) == target
            }) {
                return Err(StoreError::DuplicateName {
                    name: name.clone(),
                    tank_buster: is_buster,
                });
            }
        }
        let mut next = tl.clone();
        for t in next.boss_ability_types.iter_mut().filter(|t| t.id == id) {
            if let Some(name) = &clipped_name {
                t.name = name.clone();
            }
            if let Some(base_damage) = patch.base_damage {
                t.base_damage = clamp_base_damage(base_damage);
            }
            if let Some(damage_type) = patch.damage_type {
                t.damage_type = damage_type;
            }
            if let Some(target_pattern) = patch.target_pattern {
                t.target_pattern = target_pattern;
            }
            if let Some(boss_targetable) = patch.boss_targetable {
                t.boss_targetable = boss_targetable;
            }
            if let Some(description) = &patch.description {
                t.description = Some(clip_description(description));
            }
            if let (Some(tank_buster), Some(_)) = (patch.tank_buster, t.tank_buster) {
                t.tank_buster = Some(tank_buster.clamped());
            }
            if let Some(alias) = &patch.alias {
                t.alias = clip_alias(alias);
            }
            if let (Some(multi_hit), None) = (patch.multi_hit, t.tank_buster) {
                t.multi_hit = normalize_multi_hit(Some(multi_hit));
            }
            normalize_tank_buster_pattern(t);
        }
        self.install(next);
        Ok(())
    }

    /// Move the boss ability type at `from` to `to`, shifting the rest. The array order
    /// is the custom order shown by the pickers. Out-of-range or no-op indices are
    /// ignored (same `Arc`, no stamp).
    pub fn reorder_boss_ability_type(&mut self, from: usize, to: usize) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let n = tl.boss_ability_types.len();
        if from == to || from >= n || to >= n {
            return;
        }
        let mut next = tl.clone();
        move_within(&mut next.boss_ability_types, from, to);
        self.install(next);
    }

    /// Cascade: removing a type also removes its instances. Clears the selection
    /// when it pointed at one of them. Mits are untouched.
    pub fn remove_boss_ability_type(&mut self, id: &str) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let clear_selection = self
            .selected_boss_index(&next)
            .is_some_and(|ix| next.boss_ability_instances[ix].type_id == id);
        next.boss_ability_types.retain(|t| t.id != id);
        next.boss_ability_instances.retain(|i| i.type_id != id);
        self.install(next);
        if clear_selection {
            self.selected_instance = None;
        }
    }

    // ── Boss ability instances ──

    /// Returns the new instance's id. With no loaded timeline nothing is added but
    /// an id is still returned. `type_id` is not checked. A type of several hits (or an
    /// input that asks for them) adds one placement owning that many hits,
    /// `hit_spacing_sec` apart (see [`HitSeries`](crate::domain::types::HitSeries));
    /// hits past the fight's End are left out. The returned id is the placement's,
    /// which is also its first hit's.
    pub fn add_boss_ability_instance(
        &mut self,
        input: BossInstanceInput,
    ) -> Result<String, StoreError> {
        let id = new_id();
        if let Some(tl) = self.timeline.as_deref() {
            if tl.boss_ability_instances.len() >= MAX_BOSS_ABILITY_INSTANCES {
                return Err(StoreError::LimitExceeded {
                    collection: LimitCollection::BossAbilityInstances,
                    cap: MAX_BOSS_ABILITY_INSTANCES,
                });
            }
        }
        let Some(mut next) = self.working_copy() else {
            return Ok(id);
        };
        let ty = next
            .boss_ability_types
            .iter()
            .find(|t| t.id == input.type_id);
        let overrides = match ty {
            Some(ty) => normalize_overrides(&input.overrides, ty),
            None => input.overrides.clone(),
        };
        let (type_hits, type_spacing) = ty
            .and_then(hit_series)
            .unwrap_or((1, DEFAULT_HIT_SPACING_SEC));
        let series = MultiHit {
            hits: input.hits.unwrap_or(type_hits),
            hit_spacing_sec: input.hit_spacing_sec.unwrap_or(type_spacing),
        }
        .clamped();
        let mut placement = BossAbilityInstance {
            id: id.clone(),
            type_id: input.type_id,
            effect_time: input.effect_time,
            target_slot_ids: input.target_slot_ids,
            overrides,
            ..Default::default()
        };
        resize_series(
            &mut placement,
            series.hits,
            series.hit_spacing_sec,
            next.metadata.fight_duration_sec,
            new_id,
        );
        next.boss_ability_instances.push(placement);
        self.install(next);
        Ok(id)
    }

    /// Patch a placement, found by its id or the id of any of its hits (unknown id
    /// still stamps `updated_at`). The store does not clamp `effect_time` of a single
    /// hit; the UI does. A multi-hit placement moves as a whole and is kept so its
    /// last hit lands by the fight's End.
    pub fn update_boss_ability_instance(&mut self, id: &str, patch: BossInstancePatch) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let types = next.boss_ability_types.clone();
        let end = next.metadata.fight_duration_sec;
        let index = find_hit(&next.boss_ability_instances, id).map(|r| r.instance_index);
        if let Some(i) = index.and_then(|ix| next.boss_ability_instances.get_mut(ix)) {
            if let Some(type_id) = &patch.type_id {
                i.type_id = type_id.clone();
            }
            if let Some(effect_time) = patch.effect_time {
                i.effect_time = if i.series.is_some() {
                    effect_time.min(end - last_hit_offset(i)).max(0.0)
                } else {
                    effect_time
                };
            }
            if let Some(label) = &patch.label {
                i.label = clip_alias(label);
            }
            if let Some(target_slot_ids) = &patch.target_slot_ids {
                i.target_slot_ids = target_slot_ids.clone();
            }
            if let Some(overrides) = &patch.overrides {
                i.overrides = overrides.clone();
            }
            if !i.overrides.is_empty() {
                if let Some(ty) = types.iter().find(|t| t.id == i.type_id) {
                    i.overrides = normalize_overrides(&i.overrides, ty);
                }
            }
        }
        self.install(next);
    }

    /// Removes a placement, found by its id or the id of any of its hits: a
    /// multi-hit placement goes with all its hits (unknown id still stamps
    /// `updated_at`).
    pub fn remove_boss_ability_instance(&mut self, id: &str) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let index = find_hit(&next.boss_ability_instances, id).map(|r| r.instance_index);
        let clear_selection = index.is_some() && self.selected_boss_index(&next) == index;
        if let Some(ix) = index {
            next.boss_ability_instances.remove(ix);
        }
        self.install(next);
        if clear_selection {
            self.selected_instance = None;
        }
    }

    /// Changes the hit count and/or spacing of a placement (found by its id or a
    /// hit's id). Growing adds hits at the spacing, never past the fight's End;
    /// shrinking drops the last hits; one hit makes the placement plain again. A
    /// spacing change keeps the hits that have an offset of their own where they are.
    pub fn update_boss_series(&mut self, id: &str, patch: BossSeriesPatch) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let end = next.metadata.fight_duration_sec;
        let Some(ix) = find_hit(&next.boss_ability_instances, id).map(|r| r.instance_index) else {
            return;
        };
        let type_spacing = next
            .boss_ability_types
            .iter()
            .find(|t| t.id == next.boss_ability_instances[ix].type_id)
            .and_then(hit_series)
            .map_or(DEFAULT_HIT_SPACING_SEC, |(_, spacing)| spacing);
        let inst = &mut next.boss_ability_instances[ix];
        let spacing = patch
            .hit_spacing_sec
            .map(|s| MultiHit {
                hits: 1,
                hit_spacing_sec: s,
            })
            .map(|mh| mh.clamped().hit_spacing_sec);
        if let (Some(spacing), Some(series)) = (spacing, inst.series.as_mut()) {
            series.hit_spacing_sec = spacing;
        }
        if let Some(hits) = patch.hits {
            resize_series(inst, hits, spacing.unwrap_or(type_spacing), end, new_id);
        }
        trim_series_to(inst, end);
        self.install(next);
    }

    /// Patches one hit of a multi-hit placement, found by the hit's id (the
    /// placement's own id is its first hit). An offset is clamped so the hit lands
    /// between the placement's effect time and the fight's End. Overrides that
    /// match what the placement already gives the hit are dropped, and so are
    /// targets equal to the placement's. A plain placement or unknown id is a
    /// no-op (same `Arc`, no stamp).
    pub fn update_series_hit(&mut self, hit_id: &str, patch: SeriesHitPatch) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let Some(r) = find_hit(&tl.boss_ability_instances, hit_id) else {
            return;
        };
        if r.instance.series.is_none() {
            return;
        }
        let (ix, h) = (r.instance_index, r.hit_index);
        let mut next = tl.clone();
        let end = next.metadata.fight_duration_sec;
        let placement_type = next
            .boss_ability_types
            .iter()
            .find(|t| t.id == next.boss_ability_instances[ix].type_id)
            .map(|ty| effective_type(&next.boss_ability_instances[ix], ty).into_owned());
        let inst = &mut next.boss_ability_instances[ix];
        let effect_time = inst.effect_time;
        let placement_targets = inst.target_slot_ids.clone();
        let Some(hit) = inst.series.as_mut().and_then(|s| s.hits.get_mut(h)) else {
            return;
        };
        if let (Some(offset), true) = (patch.offset_sec, h > 0) {
            hit.offset_sec = offset
                .filter(|o| o.is_finite())
                .map(|o| o.min(end - effect_time).max(0.0));
        }
        if let Some(label) = &patch.label {
            hit.label = clip_alias(label);
        }
        if let Some(overrides) = &patch.overrides {
            hit.overrides = match &placement_type {
                Some(ty) => normalize_overrides(overrides, ty),
                None => overrides.clone(),
            };
        }
        if let Some(targets) = &patch.target_slot_ids {
            hit.target_slot_ids = targets.clone().filter(|t| *t != placement_targets);
        }
        self.install(next);
    }

    // ── Selection ──

    pub fn select_boss_instance(&mut self, id: &str) {
        self.selected_instance = Some(SelectedInstance {
            kind: SelectedKind::Boss,
            id: id.to_string(),
        });
    }

    pub fn select_mit_instance(&mut self, id: &str) {
        self.selected_instance = Some(SelectedInstance {
            kind: SelectedKind::Mit,
            id: id.to_string(),
        });
    }

    pub fn deselect_instance(&mut self) {
        self.selected_instance = None;
    }

    // ── Full heal flag ──

    /// Full heal flag. Per (boss-hit effect_time x player slot): flip whether the
    /// slot is topped to full HP before the chip at that time, or carries its HP
    /// forward from the previous chip. Writes the negative-sense flag to every boss
    /// instance that lands a hit on the slot at that time, so a multi-instance
    /// bucket stays consistent under the engine's OR-merge. A (time, slot) with no
    /// hitting instance is a no-op (same `Arc`, no stamp).
    pub fn toggle_chip_no_full_heal(&mut self, effect_time: f64, slot_id: &str) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let hitting = instances_hitting_slot(tl, effect_time, slot_id);
        if hitting.is_empty() {
            return;
        }
        // Merged state = any hitting instance already flags the slot (OR-merge).
        let merged = hitting
            .iter()
            .any(|i| i.no_full_heal_slot_ids.iter().any(|s| s == slot_id));
        let hitting_ids: HashSet<String> = hitting.iter().map(|i| i.id.clone()).collect();
        let mut next = tl.clone();
        apply_chip_flag(&mut next, &hitting_ids, slot_id, !merged);
        self.install(next);
    }

    // ── Mitigation instances ──

    /// The UI gates placement (hover ghost hides over occupied space) and clamps
    /// drag against neighbors, so the store trusts callers to supply a legal
    /// effect_time. When the placed type has gated children in the library, this
    /// action also auto-spawns them (one-shot; never re-runs). With no loaded
    /// timeline nothing is added but an id is still returned.
    pub fn add_mitigation_instance(
        &mut self,
        input: MitInstanceInput,
    ) -> Result<String, StoreError> {
        let id = new_id();
        // Check against the cap including the child auto-spawn cost so a parent
        // placement that would push us past the limit fails up-front instead of
        // landing the parent alone.
        if let Some(tl) = self.timeline.as_deref() {
            let child_count: usize = match get_mit_by_id(&input.type_id) {
                Some(parent_type) => get_gated_children_of(&parent_type.id)
                    .iter()
                    .filter(|c| spawns_with_parent(c))
                    .map(|c| c.max_charges.max(1) as usize)
                    .sum(),
                None => 0,
            };
            if tl.mitigation_instances.len() + 1 + child_count > MAX_MITIGATION_INSTANCES {
                return Err(StoreError::LimitExceeded {
                    collection: LimitCollection::MitigationInstances,
                    cap: MAX_MITIGATION_INSTANCES,
                });
            }
        }
        let Some(mut next) = self.working_copy() else {
            return Ok(id);
        };
        let parent = MitigationInstance {
            id: id.clone(),
            type_id: input.type_id,
            player_slot_id: input.player_slot_id,
            effect_time: input.effect_time,
            target_slot_ids: input.target_slot_ids,
            charge_row: input.charge_row.map(f64::from),
            coverage_overrides: Vec::new(),
            parent_instance_id: input.parent_instance_id,
            held_duration_seconds: input.held_duration_seconds,
            end_after_seconds: None,
            only_slot_ids: None,
            crit: false,
            amount: None,
        };
        let children = match get_mit_by_id(&parent.type_id) {
            Some(parent_type) => auto_spawn_children(
                &parent,
                parent_type,
                get_gated_children_of(&parent.type_id),
                &next,
            ),
            None => Vec::new(),
        };
        next.mitigation_instances.push(parent);
        next.mitigation_instances.extend(children);
        self.install(next);
        Ok(id)
    }

    /// When a parent's effect_time changes, all attached children move by the same
    /// delta -- they are offset-glued. Other patches do not cascade; in particular
    /// a child that a parent's new early end leaves outside its window stays where
    /// it is (the engine flags it). Unknown id still stamps `updated_at`.
    ///
    /// The override fields are normalised against the instance's type, for each
    /// field the patch sets and for all of them when the patch changes the type:
    ///   * `end_after_seconds`: only on a type with a fixed, non-zero length; a
    ///     value that is not positive, or that is at or past the resolved end of
    ///     the window (natural, or extended by a later cast), clears the field;
    ///   * `only_slot_ids`: only on a type that reaches every slot or spreads a
    ///     pool to every slot; ids that are not roster slots and repeats are
    ///     dropped, and an empty list, or one naming every slot, clears the field;
    ///   * `crit`: only on a type whose barrier has a crit rule;
    ///   * `amount`: only on a type with an amount rule; clamped to its range and
    ///     rounded down to a step.
    pub fn update_mitigation_instance(&mut self, id: &str, patch: MitInstancePatch) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let existing_time = next
            .mitigation_instances
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.effect_time);
        let delta = match (existing_time, patch.effect_time) {
            (Some(existing), Some(new_time)) if new_time != existing => new_time - existing,
            _ => 0.0,
        };
        for m in &mut next.mitigation_instances {
            if m.id == id {
                if let Some(type_id) = &patch.type_id {
                    m.type_id = type_id.clone();
                }
                if let Some(player_slot_id) = &patch.player_slot_id {
                    m.player_slot_id = player_slot_id.clone();
                }
                if let Some(effect_time) = patch.effect_time {
                    m.effect_time = effect_time;
                }
                if let Some(target_slot_ids) = &patch.target_slot_ids {
                    m.target_slot_ids = target_slot_ids.clone();
                }
                if let Some(charge_row) = patch.charge_row {
                    m.charge_row = Some(f64::from(charge_row));
                }
                if let Some(parent_instance_id) = &patch.parent_instance_id {
                    m.parent_instance_id = Some(parent_instance_id.clone());
                }
                if let Some(held) = patch.held_duration_seconds {
                    m.held_duration_seconds = Some(held);
                }
                if let Some(end_after) = patch.end_after_seconds {
                    m.end_after_seconds = end_after;
                }
                if let Some(only_slot_ids) = &patch.only_slot_ids {
                    m.only_slot_ids = only_slot_ids.clone();
                }
                if let Some(crit) = patch.crit {
                    m.crit = crit;
                }
                if let Some(amount) = patch.amount {
                    m.amount = amount;
                }
            } else if delta != 0.0 && m.parent_instance_id.as_deref() == Some(id) {
                m.effect_time += delta;
            }
        }
        let retyped = patch.type_id.is_some();
        normalise_overrides(
            &mut next,
            id,
            OverrideScope {
                end_after: retyped || patch.end_after_seconds.is_some(),
                only_slots: retyped || patch.only_slot_ids.is_some(),
                crit: retyped || patch.crit.is_some(),
                amount: retyped || patch.amount.is_some(),
            },
            &|type_id| get_mit_by_id(type_id),
        );
        self.install(next);
    }

    /// Removing a parent cascades to every instance with `parent_instance_id == id`.
    /// No tombstone -- pure removal. Clears the selection when it was one of them.
    pub fn remove_mitigation_instance(&mut self, id: &str) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        let mut cascaded_ids: HashSet<String> = HashSet::new();
        cascaded_ids.insert(id.to_string());
        for m in &next.mitigation_instances {
            if m.parent_instance_id.as_deref() == Some(id) {
                cascaded_ids.insert(m.id.clone());
            }
        }
        next.mitigation_instances
            .retain(|m| !cascaded_ids.contains(&m.id));
        let clear_selection = self
            .selected_instance
            .as_ref()
            .is_some_and(|sel| sel.kind == SelectedKind::Mit && cascaded_ids.contains(&sel.id));
        self.install(next);
        if clear_selection {
            self.selected_instance = None;
        }
    }

    /// Adds a copy of `item` at `effect_time`, clamped to where its kind may sit (boss
    /// placements 0..=End, mitigations -pre-pull..=End), and selects it. The copy keeps
    /// every field the source was edited to; a multi-hit boss copy keeps all its hits
    /// (under fresh ids) and is placed so its last hit lands by the End,
    /// a mitigation copy spawns its gated children like any new cast, and a copied
    /// child is pasted as a plain cast. `Ok(None)` when nothing was pasted: no
    /// timeline, or the item's type or slot is not part of it.
    pub fn paste_clipboard_item(
        &mut self,
        item: &ClipboardItem,
        effect_time: f64,
    ) -> Result<Option<Pasted>, StoreError> {
        let Some(tl) = self.timeline.as_deref() else {
            return Ok(None);
        };
        let end = tl.metadata.fight_duration_sec;
        let pre_pull = tl.metadata.pre_pull_duration_sec.unwrap_or(0.0).max(0.0);
        match item {
            ClipboardItem::Boss(src) => {
                if !tl.boss_ability_types.iter().any(|t| t.id == src.type_id) {
                    return Ok(None);
                }
                let effect_time = effect_time.clamp(0.0, (end - last_hit_offset(src)).max(0.0));
                let id = self.add_boss_ability_instance(BossInstanceInput {
                    type_id: src.type_id.clone(),
                    effect_time,
                    target_slot_ids: src.target_slot_ids.clone(),
                    overrides: src.overrides.clone(),
                    hits: Some(1),
                    hit_spacing_sec: None,
                })?;
                if let Some(mut next) = self.working_copy() {
                    if let Some(inst) = next.boss_ability_instances.iter_mut().find(|i| i.id == id)
                    {
                        inst.no_full_heal_slot_ids = src.no_full_heal_slot_ids.clone();
                        inst.observed_damage = src.observed_damage.clone();
                        inst.label = src.label.clone();
                        // A multi-hit copy keeps all its hits, under fresh ids.
                        inst.series = src.series.clone().map(|mut series| {
                            for (i, hit) in series.hits.iter_mut().enumerate() {
                                hit.id = if i == 0 { id.clone() } else { new_id() };
                            }
                            series
                        });
                        trim_series_to(inst, end);
                    }
                    self.install(next);
                }
                self.select_boss_instance(&id);
                Ok(Some(Pasted {
                    kind: SelectedKind::Boss,
                    id,
                    effect_time,
                }))
            }
            ClipboardItem::Mit(src) => {
                if get_mit_by_id(&src.type_id).is_none()
                    || !tl.roster.iter().any(|s| s.id == src.player_slot_id)
                {
                    return Ok(None);
                }
                let effect_time = effect_time.clamp(-pre_pull, end);
                let id = self.add_mitigation_instance(MitInstanceInput {
                    type_id: src.type_id.clone(),
                    player_slot_id: src.player_slot_id.clone(),
                    effect_time,
                    target_slot_ids: src.target_slot_ids.clone(),
                    charge_row: None,
                    parent_instance_id: None,
                    held_duration_seconds: src.held_duration_seconds,
                })?;
                if let Some(mut next) = self.working_copy() {
                    if let Some(inst) = next.mitigation_instances.iter_mut().find(|m| m.id == id) {
                        inst.charge_row = src.charge_row;
                        inst.coverage_overrides = src.coverage_overrides.clone();
                        inst.end_after_seconds = src.end_after_seconds;
                        inst.only_slot_ids = src.only_slot_ids.clone();
                        inst.crit = src.crit;
                        inst.amount = src.amount;
                    }
                    self.install(next);
                }
                self.select_mit_instance(&id);
                Ok(Some(Pasted {
                    kind: SelectedKind::Mit,
                    id,
                    effect_time,
                }))
            }
        }
    }

    /// Apply a precomputed batch of effect_time changes (optionally deleting one
    /// instance) with NO parent->child cascade -- the inverse of
    /// `update_mitigation_instance`'s gluing. The Simple view's gated-child
    /// re-anchor/remove uses this to move the parent and its co-located children
    /// together as one recomputed stack. Canvas paths never
    /// call it. See `logic::simple_grid_placement`.
    pub fn apply_gated_restack(&mut self, updates: &[GatedRestackUpdate], remove_id: Option<&str>) {
        let Some(mut next) = self.working_copy() else {
            return;
        };
        // A later duplicate id wins.
        let by_id: HashMap<&str, f64> = updates
            .iter()
            .map(|u| (u.id.as_str(), u.effect_time))
            .collect();
        next.mitigation_instances
            .retain(|m| remove_id != Some(m.id.as_str()));
        for m in &mut next.mitigation_instances {
            if let Some(&et) = by_id.get(m.id.as_str()) {
                m.effect_time = et;
            }
        }
        let clear_selection = match (remove_id, &self.selected_instance) {
            (Some(rid), Some(sel)) => sel.kind == SelectedKind::Mit && sel.id == rid,
            _ => false,
        };
        self.install(next);
        if clear_selection {
            self.selected_instance = None;
        }
    }

    // ── Phases ──
    // The first ever add_phase materializes an
    // implicit Phase 1 at start_time 0 so the tile-the-fight invariant holds.

    /// Add a phase. With no loaded timeline: `Ok(())`, nothing happens. Validation
    /// order: cap, start-time range, duplicate boundary.
    pub fn add_phase(&mut self, input: PhaseInput) -> Result<(), StoreError> {
        let Some(tl) = self.timeline.as_deref() else {
            return Ok(());
        };
        // First add seeds an implicit Phase 1 -- so the effective post-add count is
        // (2 when there are none yet, otherwise current + 1).
        let projected_count = if tl.phases.is_empty() {
            2
        } else {
            tl.phases.len() + 1
        };
        if projected_count > MAX_PHASES {
            return Err(StoreError::LimitExceeded {
                collection: LimitCollection::Phases,
                cap: MAX_PHASES,
            });
        }
        let start = round_half_up(input.start_time);
        let duration = tl.metadata.fight_duration_sec;
        if !start.is_finite() || start <= 0.0 || start >= duration {
            return Err(StoreError::PhaseRejected(format!(
                "Start time must be between 0 and {} seconds (exclusive).",
                format_number(duration - 1.0)
            )));
        }
        if tl.phases.iter().any(|p| p.start_time == start) {
            return Err(StoreError::PhaseRejected(
                "A phase already starts at that time.".to_string(),
            ));
        }
        let mut next = tl.clone();
        let trimmed_name = clip_name_trimmed(&input.name);
        let incoming_id = new_id();
        if next.phases.is_empty() {
            next.phases.push(Phase {
                id: new_id(),
                start_time: 0.0,
                name: default_phase_name(PhaseKind::Phase, 1),
                kind: PhaseKind::Phase,
            });
        }
        next.phases.push(Phase {
            id: incoming_id.clone(),
            start_time: start,
            name: trimmed_name.clone(),
            kind: input.kind,
        });
        next.phases.sort_by(|a, b| {
            a.start_time
                .partial_cmp(&b.start_time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if trimmed_name.is_empty() {
            // Fallback name: the new phase's number among phases of its own kind.
            let labels = phase_labels(&next.phases);
            for (p, label) in next.phases.iter_mut().zip(labels) {
                if p.id == incoming_id {
                    p.name = default_phase_name(p.kind, label.number);
                }
            }
        }
        self.install(next);
        Ok(())
    }

    /// Rename a phase; an empty/whitespace name falls back to the default name for
    /// its kind and its number among phases of that kind.
    /// Unknown id: no-op (same `Arc`, no stamp).
    pub fn rename_phase(&mut self, id: &str, name: &str) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let trimmed = clip_name_trimmed(name);
        let Some(idx) = tl.phases.iter().position(|p| p.id == id) else {
            return;
        };
        let final_name = if trimmed.is_empty() {
            let label = phase_labels(&tl.phases)[idx];
            default_phase_name(label.kind, label.number)
        } else {
            trimmed
        };
        let mut next = tl.clone();
        for p in next.phases.iter_mut().filter(|p| p.id == id) {
            p.name = final_name.clone();
        }
        self.install(next);
    }

    /// Switch a phase between a phase and an intermission. A name that is still a
    /// default one follows the new kind. The first phase must stay a phase (rejected);
    /// unknown id or no change: `Ok(())`, no-op.
    pub fn set_phase_kind(&mut self, id: &str, kind: PhaseKind) -> Result<(), StoreError> {
        let Some(tl) = self.timeline.as_deref() else {
            return Ok(());
        };
        let Some(idx) = tl.phases.iter().position(|p| p.id == id) else {
            return Ok(());
        };
        if tl.phases[idx].kind == kind {
            return Ok(());
        }
        if idx == 0 {
            return Err(StoreError::PhaseRejected(
                "The first phase cannot be an intermission.".to_string(),
            ));
        }
        let mut next = tl.clone();
        next.phases[idx].kind = kind;
        if is_default_phase_name(&next.phases[idx].name) {
            let label = phase_labels(&next.phases)[idx];
            next.phases[idx].name = default_phase_name(kind, label.number);
        }
        self.install(next);
        Ok(())
    }

    /// Move a phase boundary strictly between its neighbours. No timeline or
    /// unknown id: `Ok(())`, no-op. The first phase is pinned and rejected.
    pub fn set_phase_start_time(&mut self, id: &str, start_time: f64) -> Result<(), StoreError> {
        let Some(tl) = self.timeline.as_deref() else {
            return Ok(());
        };
        let Some(idx) = tl.phases.iter().position(|p| p.id == id) else {
            return Ok(());
        };
        if idx == 0 {
            return Err(StoreError::PhaseRejected(
                "The first phase is pinned to 0:00 and cannot be moved.".to_string(),
            ));
        }
        let start = round_half_up(start_time);
        let prev = tl.phases.get(idx - 1).map_or(0.0, |p| p.start_time);
        let next_start = tl
            .phases
            .get(idx + 1)
            .map_or(tl.metadata.fight_duration_sec, |p| p.start_time);
        if !start.is_finite() || start <= prev || start >= next_start {
            return Err(StoreError::PhaseRejected(format!(
                "Start time must be strictly between {} and {} seconds.",
                format_number(prev),
                format_number(next_start)
            )));
        }
        let mut next = tl.clone();
        for p in next.phases.iter_mut().filter(|p| p.id == id) {
            p.start_time = start;
        }
        self.install(next);
        Ok(())
    }

    /// Delete a phase and merge its range into the previous. Unknown id or the
    /// first phase (nothing to merge it into): no-op. Going from 2 phases to 1
    /// collapses to the empty-phases UI (there is no such thing as a single
    /// user-added phase covering the whole fight).
    pub fn delete_phase(&mut self, id: &str) {
        let Some(tl) = self.timeline.as_deref() else {
            return;
        };
        let Some(idx) = tl.phases.iter().position(|p| p.id == id) else {
            return;
        };
        if idx == 0 {
            return;
        }
        let mut next = tl.clone();
        next.phases.retain(|p| p.id != id);
        if next.phases.len() < 2 {
            next.phases = Vec::new();
        }
        self.install(next);
    }
}

/// Boss instances at `effect_time` that actually land a hit on `slot_id` -- the
/// set whose no_full_heal_slot_ids the chip-toggle writes to. A chip exists for
/// (time, slot) only when at least one such instance hits, so a toggle on a
/// non-hitting (time, slot) is a no-op. Reuses the engine's coverage resolution
/// (raidwide hits everyone; targeted/stack only listed slots).
fn instances_hitting_slot(
    tl: &TimelineFile,
    effect_time: f64,
    slot_id: &str,
) -> Vec<BossAbilityInstance> {
    let Some(slot_idx) = tl.roster.iter().position(|sl| sl.id == slot_id) else {
        return Vec::new();
    };
    // A later duplicate id wins.
    let type_by_id: HashMap<&str, &BossAbilityType> = tl
        .boss_ability_types
        .iter()
        .map(|t| (t.id.as_str(), t))
        .collect();
    flat_hits(&tl.boss_ability_instances)
        .iter()
        .filter(|inst| {
            if inst.effect_time != effect_time {
                return false;
            }
            let Some(ty) = type_by_id.get(inst.type_id.as_str()) else {
                return false;
            };
            hit_lands_on(&resolve_hit(inst, ty, &tl.roster), slot_idx, &tl.roster)
        })
        .cloned()
        .collect()
}

/// Write `value` for `slot_id` into every hit in `hitting_ids` (add when true,
/// remove when false): a plain placement's own list, or the hit's list in a series.
/// Other hits are untouched.
fn apply_chip_flag(
    tl: &mut TimelineFile,
    hitting_ids: &HashSet<String>,
    slot_id: &str,
    value: bool,
) {
    let set = |list: &mut Vec<String>| {
        let has = list.iter().any(|s| s == slot_id);
        if value && !has {
            list.push(slot_id.to_string());
        } else if !value && has {
            list.retain(|s| s != slot_id);
        }
    };
    for inst in &mut tl.boss_ability_instances {
        match inst.series.as_mut() {
            Some(series) => {
                for hit in &mut series.hits {
                    if hitting_ids.contains(&hit.id) {
                        set(&mut hit.no_full_heal_slot_ids);
                    }
                }
            }
            None if hitting_ids.contains(&inst.id) => set(&mut inst.no_full_heal_slot_ids),
            None => {}
        }
    }
}

/// Which override fields of an instance [`normalise_overrides`] looks at.
#[derive(Clone, Copy)]
struct OverrideScope {
    end_after: bool,
    only_slots: bool,
    crit: bool,
    amount: bool,
}

/// Normalise the chosen override fields of instance `id` against its type (see
/// [`TimelineStore::update_mitigation_instance`] for the rules). An instance whose
/// type the library does not know keeps none of them.
fn normalise_overrides(
    tl: &mut TimelineFile,
    id: &str,
    scope: OverrideScope,
    lookup_mit_type: MitTypeLookup<'_>,
) {
    let Some(idx) = tl.mitigation_instances.iter().position(|m| m.id == id) else {
        return;
    };
    let ty = lookup_mit_type(&tl.mitigation_instances[idx].type_id);
    if scope.end_after {
        let normalised = tl.mitigation_instances[idx]
            .end_after_seconds
            .zip(ty)
            .and_then(|(value, ty)| clamp_end_after(tl, idx, ty, value, lookup_mit_type));
        tl.mitigation_instances[idx].end_after_seconds = normalised;
    }
    if scope.only_slots {
        let ids = tl.mitigation_instances[idx].only_slot_ids.take();
        tl.mitigation_instances[idx].only_slot_ids =
            ty.and_then(|ty| normalise_only_slots(ty, &tl.roster, ids));
    }
    let inst = &mut tl.mitigation_instances[idx];
    if scope.crit {
        let has_rule = ty.is_some_and(|t| t.barrier.as_ref().is_some_and(|b| b.crit.is_some()));
        inst.crit = inst.crit && has_rule;
    }
    if scope.amount {
        inst.amount = ty
            .and_then(|t| t.amount)
            .zip(inst.amount)
            .map(|(rule, value)| clamp_amount(rule, value));
    }
}

/// The early end `value` (seconds after the cast) of instance `idx`, or `None`
/// when it does not apply: the type is held or has no length, the value is not
/// positive, or it reaches the end the window has without it. That end is the
/// natural one, or the one a later cast of the slot moved it to; the cast
/// resolution is run on the list with the instance's own early end taken out,
/// so a value past the end it has now is judged against the end it would have.
fn clamp_end_after(
    tl: &TimelineFile,
    idx: usize,
    ty: &MitigationType,
    value: f64,
    lookup_mit_type: MitTypeLookup<'_>,
) -> Option<f64> {
    if ty.min_duration_seconds.is_some()
        || ty.duration_seconds <= 0.0
        || !value.is_finite()
        || value <= 0.0
    {
        return None;
    }
    let mut mits = tl.mitigation_instances.clone();
    mits[idx].end_after_seconds = None;
    let inst = &mits[idx];
    let resolved = resolve_mits(&mits, &tl.roster, lookup_mit_type);
    let end = match resolved.resolution.get(&inst.id) {
        Some(cast) => cast.end_without_follow_up,
        None => inst.effect_time + instance_active_duration_seconds(ty, Some(inst)),
    };
    (inst.effect_time + value < end).then_some(value)
}

/// `only_slot_ids` as stored: only for a type that reaches every slot or spreads
/// a pool to every slot, without ids that are not roster slots and without
/// repeats. A list that is empty, or names every slot, limits nothing and is dropped.
fn normalise_only_slots(
    ty: &MitigationType,
    roster: &Roster,
    ids: Option<Vec<String>>,
) -> Option<Vec<String>> {
    let ids = ids?;
    if ty.affects != MitAffects::Party && ty.spreads_pool.is_none() {
        return None;
    }
    let mut kept: Vec<String> = Vec::new();
    for id in ids {
        if roster.iter().any(|slot| slot.id == id) && !kept.contains(&id) {
            kept.push(id);
        }
    }
    (!kept.is_empty() && kept.len() < roster.len()).then_some(kept)
}

/// `value` inside the rule's range, rounded down to a step counted from its minimum.
fn clamp_amount(rule: AmountRule, value: u32) -> u32 {
    let step = rule.step.max(1);
    let value = value.clamp(rule.min, rule.max.max(rule.min));
    rule.min + (value - rule.min) / step * step
}

/// Default positions for a child's N charges, anchored 2s after the parent's
/// cast and stepped by the 2s gap of the SCH GCD floor. For N=1: `[parent+2]`.
/// For N=2: `[parent+2, parent+4]`. The 2s offset separates the child icon from
/// its parent on the canvas and lands the child on the parent's hit row in the
/// Simple view. Exported for the inspector's re-add affordance.
pub fn default_child_positions(parent_effect_time: f64, charges: u32) -> Vec<f64> {
    (0..charges)
        .map(|i| parent_effect_time + 2.0 * f64::from(i + 1))
        .collect()
}

/// Whether placing the parent creates this gated child with it: it needs no target
/// and is not one the planner always adds by hand.
fn spawns_with_parent(child: &MitigationType) -> bool {
    child_auto_spawns(child) && !child.manual_child
}

/// Where a child's N charges are created: at the type's own offset after the
/// parent's cast when it has one (stepped by the charge gap), else
/// [`default_child_positions`].
pub fn child_spawn_positions(parent_effect_time: f64, child_type: &MitigationType) -> Vec<f64> {
    match child_type.child_default_offset_seconds {
        Some(offset) => (0..child_type.max_charges)
            .map(|i| parent_effect_time + offset + GATED_CHILD_MIN_GAP_SECONDS * f64::from(i))
            .collect(),
        None => default_child_positions(parent_effect_time, child_type.max_charges),
    }
}

/// Build the child MitigationInstance records to materialize alongside a newly-
/// placed parent. PCT special case: when a gated child also `consumes` its
/// parent, run the gating pass with the new parent inserted; if the parent would
/// already be absorbed before the default child position, skip that child.
/// SCH special case: a multi-charge child whose charges overwrite each other
/// (Consolation) spawns one charge per boss hit inside the parent's active zone
/// `[parent+2, parent+exec_zone]`, capped at max_charges -- extra charges over empty
/// stretches serve no purpose, and zero hits means no children at all.
/// Children that need a target ([`child_auto_spawns`]) are skipped: they are added
/// by hand, since a spawned one would have no target. So are children marked
/// `manual_child`. A child with `child_default_offset_seconds` is created at that
/// offset after the parent ([`child_spawn_positions`]).
fn auto_spawn_children(
    parent: &MitigationInstance,
    parent_type: &MitigationType,
    gated_children: Vec<&MitigationType>,
    timeline: &TimelineFile,
) -> Vec<MitigationInstance> {
    let gated_children: Vec<&MitigationType> = gated_children
        .into_iter()
        .filter(|ct| spawns_with_parent(ct))
        .collect();
    if gated_children.is_empty() {
        return Vec::new();
    }
    // Only need to compute parent absorbed_at if any child has `consumes`.
    let mut parent_absorbed_at: Option<f64> = None;
    if gated_children
        .iter()
        .any(|ct| ct.consumes.as_deref() == Some(parent.type_id.as_str()))
    {
        // The same gating pass the survival evaluation runs, but over the committed
        // mits plus the not-yet-committed parent -- we only need the parent pool's
        // absorbed_at to decide whether its consuming child is worth spawning.
        let mut mits = timeline.mitigation_instances.clone();
        mits.push(parent.clone());
        let states = compute_gating_states(
            &mits,
            &timeline.boss_ability_instances,
            &timeline.boss_ability_types,
            &timeline.roster,
            &|id| get_mit_by_id(id),
        );
        parent_absorbed_at = states.get(&parent.id).and_then(|s| s.absorbed_at);
    }
    let mut children: Vec<MitigationInstance> = Vec::new();
    for child_type in gated_children {
        let exec_zone = child_type
            .execution_zone_seconds
            .unwrap_or(parent_type.duration_seconds);
        // The parent is new: its window is still the natural one.
        let latest = child_zone(
            parent,
            parent_type,
            child_type,
            &parent_window_for_child(parent, parent_type, None),
        )
        .max_sec;
        // Default positions, moved off the seconds the parent's other children took.
        let mut taken: Vec<f64> = children.iter().map(|c| c.effect_time).collect();
        let mut positions: Vec<f64> = Vec::new();
        for t in child_spawn_positions(parent.effect_time, child_type) {
            let time = first_free_child_time(t, &taken, latest);
            taken.push(time);
            positions.push(time);
        }
        if child_type.consumes.as_deref() == Some(parent.type_id.as_str()) {
            if let (Some(absorbed_at), Some(first)) = (parent_absorbed_at, positions.first()) {
                if absorbed_at < *first {
                    continue;
                }
            }
        }
        // Multi-charge overwriting children: cap the spawn count to the boss hits in
        // the active zone (two Consolations overwrite, so one per hit is the most
        // that helps); zero hits -> no children. Single-charge children are unaffected.
        let mut charges_to_spawn = child_type.max_charges;
        if child_type.max_charges > 1 {
            let zone_start = parent.effect_time + 2.0;
            let zone_end = parent.effect_time + exec_zone;
            let hits_in_zone = flat_hits(&timeline.boss_ability_instances)
                .iter()
                .filter(|b| b.effect_time >= zone_start && b.effect_time <= zone_end)
                .count();
            charges_to_spawn = child_type
                .max_charges
                .min(u32::try_from(hits_in_zone).unwrap_or(u32::MAX));
        }
        for i in 0..charges_to_spawn {
            let Some(&effect_time) = positions.get(i as usize) else {
                continue;
            };
            children.push(MitigationInstance {
                id: new_id(),
                type_id: child_type.id.clone(),
                player_slot_id: parent.player_slot_id.clone(),
                effect_time,
                target_slot_ids: Vec::new(),
                charge_row: Some(f64::from(i)),
                coverage_overrides: Vec::new(),
                parent_instance_id: Some(parent.id.clone()),
                held_duration_seconds: None,
                end_after_seconds: None,
                only_slot_ids: None,
                crit: false,
                amount: None,
            });
        }
    }
    children
}

#[cfg(test)]
mod tests;
