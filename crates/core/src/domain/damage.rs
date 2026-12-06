//! Per-player damage math.
//!
//! Two layers:
//!   1. Per-hit % mitigation. Mits stack multiplicatively. Tanks also take a
//!      flat 20% all-source reduction (Tank Mastery) at this step.
//!   2. Time-ordered, stateful barrier (shield) pool. Each `MitigationInstance`
//!      whose type carries a `barrier` seeds a per-recipient pool at its
//!      effect_time, sized from the recipient's max HP. Every pool carries a
//!      status; pools of different statuses stack additively, and the status
//!      decides whether a new pool replaces an old one or is not applied (see
//!      `seed_barrier`). Post-% damage drains pools by status priority, then
//!      oldest-applied-first, before hitting HP.
//!
//! Per-hit HP isolation: every hit is computed against the player's full max HP
//! (no carry-over between hits). Shields ARE stateful -- a partially-drained
//! shield from an earlier hit is what a later hit sees. A pool ends when a hit
//! consumes it, when its duration expires, when another cast replaces or removes
//! it; each end is recorded as a [`PoolOutcome`].
//!
//! What a cast's barrier is comes from its resolved cast: the form it took, a
//! critical heal (a larger pool and, on a single target, a second pool of the
//! same size), a prime's healing factor, or no barrier at all. A cast can also
//! end the caster's pools of some statuses or copy one pool to the other slots.
//!
//! Order of events at one time t: pools that expired before t are dropped, as are
//! the pools of an instance whose early end is at or before t; casts at t take
//! effect in input order (each: cross-type consume, pool removal, its own pools,
//! spreading), hits at t drain in input order, and shields of renewing barriers
//! that broke at t come back after the last hit at t.
//!
//! Lethality is contextual and final only on the damage chips: the walk judges
//! every hit against full HP, [`fold_damage_by_time`] against the HP the player
//! carries, with the death-trigger windows applied.
//!
//! Roster max HP is sourced from `slot.hp`, falling back to `PLAYER_MAX_HP`. Mits carrying
//! `max_hp_buff_pct` scale the effective cap during their active window; stacking
//! is multiplicative. A `max_hp_pct` barrier seeded during a buff window is sized
//! off the buffed cap and stays at that size after the buff falls off (pool
//! locked at seed-time).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::barrier_size::{
    barrier_is_critical, elapsed_scale_value, potency_hp, resolved_barrier, slot_mind,
    slot_strength, tank_potency_hp, HealMods, CRIT_HEAL_MULTIPLIER, MIND_DEFAULT,
};
use super::cast_resolution::{resolve_casts, CastResolution, ResolvedCast, WindowEndCause};
use super::coverage::{hit_lands_on, mit_covers_until, per_person_share, resolve_hit};
use super::hit_series::{flat_hits, hit_order};
use super::mit_windows::{precompute_mit_windows, InstanceWindow, MitWindows};
use super::types::{
    derive_role, instance_active_duration_seconds, instance_reaches, mit_percent_for,
    non_stacking_group, resolve_boss_ability, round_half_up, Barrier, BarrierBasis, BarrierKind,
    BarrierStatus, BossAbilityInstance, BossAbilityType, EffectKind, EffectStart, HitTrigger,
    MitAffects, MitPerType, MitigationInstance, MitigationType, Role, Roster,
};

/// Drain priority of a barrier without an explicit status: after every listed one.
const DEFAULT_STATUS_PRIORITY: u8 = 100;

/// Injected mit-library lookup (the domain never imports the library itself).
/// Pass e.g. `&|id| get_mit_by_id(id)`.
pub type MitTypeLookup<'a> = &'a dyn Fn(&str) -> Option<&'a MitigationType>;

/// Fallback per-player max HP when a slot has no `hp` set.
pub const PLAYER_MAX_HP: f64 = 100_000.0;

/// Tank Mastery: tanks take 80% of post-% damage. Applied at the % mit step,
/// multiplicative with mit_per_type. Not a barrier -- sits on top of every hit a
/// tank takes.
const TANK_MASTERY_MULTIPLIER: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerPlayerHitResult {
    /// Damage that landed on HP this hit (after % mits and barriers).
    pub damage_taken_to_hp: f64,
    /// The player's current HP immediately after this hit. Per-instance walk:
    /// `max_hp - damage`. After the Carried HP fold in
    /// [`aggregate_damage_by_time`]: the carried exit HP (enter - damage), which
    /// only differs from the walk value on chips the user marked no-Full-heal.
    pub hp_after: f64,
    /// The HP the player holds *entering* this chip. Per-instance walk = the
    /// effective cap (full heal). After the fold: the Carried HP for a marked
    /// chip, else the cap. Drives the contextual Lethal test
    /// (damage >= hp_before).
    pub hp_before: f64,
    /// Total barrier HP remaining across all of this player's active pools
    /// immediately after this hit.
    pub active_shields_after: f64,
    /// The recipient's effective max HP at this hit's effect_time -- base
    /// `slot.hp` (or `PLAYER_MAX_HP`) scaled by any active `max_hp_buff_pct` mits
    /// (multiplicative stacking). Drives the lethality threshold and the chip HP
    /// fill on the UI side; readers must NOT recompute their own cap.
    pub max_hp: f64,
    /// The hit kills the player. Per-instance walk: `damage >= hp_before`
    /// against full HP. After the fold in [`fold_damage_by_time`]: against the
    /// entering HP, and `false` where a death-trigger window keeps the player
    /// alive. Surfaces that show lethality read the folded chips.
    pub lethal: bool,
}

/// Per-roster-slot results of one hit (index = slot index in the roster).
/// `None` means "this player wasn't targeted by this hit."
pub type PlayerResults = [Option<PerPlayerHitResult>; 8];

/// Per-mit-instance state produced by the damage walk. Optional out-parameter on
/// [`compute_damage_timeline`] -- callers that want CD-reduce-on-absorb display
/// or absorbed-state-aware conflict detection populate the map; callers that
/// just need per-hit damage can ignore it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MitInstanceState {
    /// Time (boss-hit effect_time) at which the pool this mit put on its own
    /// caster was first fully drained by a hit. Pools on other recipients do not
    /// count, and neither does a pool dropped by cross-type consume (e.g. Grassa
    /// dispelling Coat), by replacement or by duration expiry. Never set when the
    /// caster holds no pool of the instance.
    pub absorbed_at: Option<f64>,
    /// For consumer mits with a `consumes` field: the source_instance_id of the
    /// consumed pool that this mit dispelled. `None` if no live consumed pool was
    /// found at fire time. Used to tie a Grassa back to the Coat instance it came
    /// from for mirrored cooldown rendering.
    pub consumed_from_instance_id: Option<String>,
    /// Cast-time snapshot result for entries whose type carries a
    /// `conditional_bonus`. `Some(true)` => the gate was satisfied at this
    /// instance's effect_time (never set to `Some(false)`). Drives the bar's
    /// static-marker render; the damage chip already reflects the actual reduction
    /// applied.
    pub conditional_bonus_applied: Option<bool>,
    /// Earliest moment this instance's contribution was cut short of its window:
    /// by a `consumes_many` consumer or held-ability truncation on its caster
    /// slot, or by a cut window end (early end, follow-up, used-up prime). Set
    /// only when truncated; `None` => the instance runs its whole window. Drives
    /// bar-render clipping of the active band (active runs
    /// [effect_time, dispelled_at); cooldown backfills from there to the natural
    /// CD end). Damage math uses the same value via the engine's precomputed
    /// dispel map.
    pub dispelled_at: Option<f64>,
    /// `Some(true)` for a `consumes_many` consumer whose cast actually dispelled
    /// at least one listed type on the caster slot. Drives the "+" bonus glyph on
    /// the consumer's bar; the damage chip already reflects the bigger barrier.
    pub dispel_bonus_applied: Option<bool>,
    /// One entry per recipient and status the instance tried to put a barrier
    /// pool on, in roster order; empty when it has no barrier. An application the
    /// recipient's standing pool kept out is listed with [`PoolEnd::NotApplied`].
    pub pools: Vec<PoolOutcome>,
    /// Recast of the form this cast took, when that is not the type's own.
    pub recast_seconds: Option<f64>,
    /// Length of this cast's resolved active window, when that is not its
    /// natural length (ended early, cut by a follow-up, used up, or extended).
    pub active_seconds: Option<f64>,
    /// For a cast that ends pools or copies one: how many pools it ended, or how
    /// many slots took the copy (none, when every slot kept its own larger
    /// barrier). `None` when it found nothing to act on: no pool to end, no pool
    /// to copy.
    pub pool_action_count: Option<u32>,
    /// Times a hit used up one stack of the type's hit counter, in order.
    pub counter_hits: Vec<f64>,
    /// When the last stack of the hit counter went; the effect ends there.
    pub counter_ended_at: Option<f64>,
    /// When a hit that would have killed the caster started the type's
    /// death-trigger window instead. Known only after the fold over the damage
    /// chips, so the walk leaves it `None` and the evaluation fills it in.
    pub death_triggered_at: Option<f64>,
    /// The hits that started an effect of this cast, per holder, in order. The
    /// walk records the effects that start on a hit landing or taking HP; the
    /// ones that start on an HP threshold or a barrier are read from the damage
    /// chips and the pools instead.
    pub triggers: Vec<TriggerFired>,
    /// For a cast that spread a barrier: the cast whose pool on the target it took
    /// over.
    pub spread_from_instance_id: Option<String>,
}

/// A hit that started an effect of a cast on one holder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriggerFired {
    /// Index into the type's `secondary` effects; `None` is the main window's end.
    pub effect: Option<usize>,
    /// The holder's slot index in the roster.
    pub slot_index: usize,
    /// The hit's second.
    pub at: f64,
}

/// The resolved active length the walk reported for `inst`; its natural length
/// when the walk reported none.
pub fn state_active_seconds(
    per_instance_state: &HashMap<String, MitInstanceState>,
    inst: &MitigationInstance,
    ty: &MitigationType,
) -> f64 {
    per_instance_state
        .get(&inst.id)
        .and_then(|s| s.active_seconds)
        .unwrap_or_else(|| instance_active_duration_seconds(ty, Some(inst)))
}

/// The recast the walk reported for `inst`; the type's when it reported none.
pub fn state_recast_seconds(
    per_instance_state: &HashMap<String, MitInstanceState>,
    inst: &MitigationInstance,
    ty: &MitigationType,
) -> f64 {
    per_instance_state
        .get(&inst.id)
        .and_then(|s| s.recast_seconds)
        .unwrap_or(ty.cooldown_seconds)
}

impl MitInstanceState {
    /// The pools that were actually applied.
    pub fn applied_pools(&self) -> impl Iterator<Item = &PoolOutcome> {
        self.pools.iter().filter(|p| p.end != PoolEnd::NotApplied)
    }

    /// When the instance's barrier was gone from its last recipient. `None` when
    /// no pool was applied.
    pub fn barrier_end(&self) -> Option<f64> {
        self.applied_pools().map(|p| p.ended_at).reduce(f64::max)
    }

    /// When the last pool of the instance was replaced by a later cast, if that
    /// is how every pool it applied ended.
    pub fn replaced_at(&self) -> Option<f64> {
        let mut applied = self.applied_pools().peekable();
        applied.peek()?;
        applied.try_fold(f64::NEG_INFINITY, |latest, p| {
            (p.end == PoolEnd::Replaced).then(|| latest.max(p.ended_at))
        })
    }

    /// Whether hits used up every pool the instance applied.
    pub fn barrier_ended_by_damage(&self) -> bool {
        let mut applied = self.applied_pools().peekable();
        applied.peek().is_some() && applied.all(|p| p.end == PoolEnd::Consumed)
    }
}

/// Why a barrier pool ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolEnd {
    /// Its duration ran out (also the state of a pool nothing ended).
    Expired,
    /// Hits drained it, including every renewal it had.
    Consumed,
    /// A later cast put its own pool in this one's place.
    Replaced,
    /// Another action took it away.
    Removed,
    /// The instance was ended early.
    CutShort,
    /// A spreading cast took the pool over: the same barrier goes on under that cast.
    Spread,
    /// It never stood: the recipient's standing pool kept it out.
    NotApplied,
}

/// What became of the barrier pool one mit instance put on one recipient.
#[derive(Clone, Debug, PartialEq)]
pub struct PoolOutcome {
    /// Recipient's slot index in the roster.
    pub slot_index: usize,
    pub status_key: String,
    /// The status as shown to the user.
    pub status_name: String,
    /// Pool size when applied, after all modifiers, in whole HP.
    pub applied_hp: f64,
    /// Product of the healing modifiers applied, including the factor of a
    /// prime the cast used but not the critical multiplier; 1.0 for a max-HP
    /// barrier and for a copied pool.
    pub heal_multiplier: f64,
    pub applied_at: f64,
    /// When the pool ended; equals `applied_at` for [`PoolEnd::NotApplied`].
    pub ended_at: f64,
    pub end: PoolEnd,
    /// The instance whose cast replaced or removed the pool, or whose standing
    /// pool kept this one from being applied.
    pub ended_by: Option<String>,
    /// Times a hit broke a shield of a renewing barrier; empty otherwise.
    pub breaks: Vec<f64>,
    /// Renewals not used when the pool ended.
    pub stacks_left: u8,
}

/// In-flight barrier pool tracked while walking hits chronologically. Everything
/// the hit loop needs is resolved when the pool is applied, so draining and
/// ending a pool never looks an instance or a status up.
struct BarrierPool {
    /// Index of the source instance in the walk's mit list.
    inst: usize,
    /// Index of this pool's entry in the source instance's `pools`.
    outcome: usize,
    /// Interned status key.
    status: u32,
    /// Interned exclusion slot: pools sharing one never coexist on a recipient.
    slot: Option<u32>,
    /// Lower drains first.
    priority: u8,
    dominance: u8,
    /// Roster index of the caster.
    caster: Option<usize>,
    /// mit.effect_time
    applied_at: f64,
    /// Inclusive: a hit at this second is still absorbed.
    expires_at: f64,
    /// The source instance's early end: from this second on the pool is gone.
    /// Infinite without one.
    cut_at: f64,
    hp_remaining: f64,
    /// The barrier's shield comes back after it breaks.
    renews: bool,
    renewals_left: u8,
    /// Last second at which a broken shield is still renewed.
    renew_until: f64,
    /// Size of every renewed shield: the size at the cast.
    renew_hp: f64,
    /// Broke at the current time and waits for the hits of that time to finish.
    broken: bool,
}

/// The status of a barrier, resolved once per cast.
#[derive(Clone, Copy)]
struct PoolStatus<'a> {
    key: &'a str,
    name: &'a str,
    id: u32,
    slot: Option<u32>,
    priority: u8,
    dominance: u8,
}

/// Gives every distinct status key and exclusion slot a small integer.
#[derive(Default)]
struct Interner<'a>(HashMap<&'a str, u32>);

impl<'a> Interner<'a> {
    fn id(&mut self, s: &'a str) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(s).or_insert(next)
    }

    /// The status `barrier` carries on a pool of `ty`. Without an explicit one it
    /// is named after the type's non-stacking group (else its id), drains last and
    /// has no slot, so another cast of the group simply refreshes it.
    fn status(&mut self, ty: &'a MitigationType, barrier: &'a Barrier) -> PoolStatus<'a> {
        match &barrier.status {
            Some(st) => self.explicit(st),
            None => {
                let key = non_stacking_group(ty);
                PoolStatus {
                    key,
                    name: &ty.name,
                    id: self.id(key),
                    slot: None,
                    priority: DEFAULT_STATUS_PRIORITY,
                    dominance: 0,
                }
            }
        }
    }
}

impl<'a> Interner<'a> {
    fn explicit(&mut self, st: &'a BarrierStatus) -> PoolStatus<'a> {
        PoolStatus {
            key: &st.key,
            name: &st.name,
            id: self.id(&st.key),
            slot: st.slot.as_deref().map(|s| self.id(s)),
            priority: st.priority,
            dominance: st.dominance,
        }
    }
}

/// What every pool of one cast has in common.
struct CastPools<'a> {
    /// Index of the cast in the walk's mit list.
    index: usize,
    mit_id: &'a str,
    /// The cast's effect time.
    at: f64,
    /// Roster index of the caster.
    caster: Option<usize>,
    /// The instance's early end; infinite without one.
    cut_at: f64,
    /// How many pools the cast is expected to apply.
    recipients_hint: usize,
}

/// One pool about to be applied to one recipient.
#[derive(Clone, Copy)]
struct NewPool<'a> {
    status: PoolStatus<'a>,
    hp: f64,
    heal_multiplier: f64,
    expires_at: f64,
    /// Renewals of a renewing barrier.
    renewals: Option<u8>,
    renew_until: f64,
}

/// One slot's hit counter: stacks that hits on the caster use up.
struct HitCounterState {
    /// Index of the instance in the walk's mit list.
    inst: usize,
    start: f64,
    end: f64,
    end_inclusive: bool,
    stacks_left: u8,
    min_interval: f64,
    /// Time of the hit that used the last stack so far.
    last: f64,
}

/// One holder's wait for a hit that starts an effect of a cast, or ends its window.
struct TriggerWatch {
    /// Index of the instance in the walk's mit list.
    inst: usize,
    /// Index into the type's `secondary` effects; `None` is the main window's end.
    effect: Option<usize>,
    /// Only a hit that takes HP counts.
    hp_loss: bool,
    start: f64,
    end: f64,
    end_inclusive: bool,
    fired: bool,
}

impl TriggerWatch {
    fn is_open(&self, t: f64) -> bool {
        self.start <= t && (t < self.end || (self.end_inclusive && t == self.end))
    }
}

/// A percentage that applies to hits after the one that ended its cast's window,
/// for `duration` seconds.
struct HitStartedMit {
    /// Index of the instance in the walk's mit list.
    inst: usize,
    /// The caster's roster slot.
    slot: usize,
    duration: f64,
    mitigation: MitPerType,
}

/// The walk's mutable barrier state: the live pools per roster slot and the
/// per-instance state the pools report into (index = index in the mit list).
struct PoolBook {
    by_slot: Vec<Vec<BarrierPool>>,
    states: Vec<MitInstanceState>,
    /// Slots holding a shield that broke at the current time.
    broke: Vec<usize>,
}

impl PoolBook {
    /// Drops pools whose expiry has passed by `t`. A pool that expires exactly at
    /// t is still active for a hit at t (inclusive end, matching coverage's
    /// temporal window); a pool whose instance ends early at t is not. Its outcome
    /// already says so.
    fn expire(&mut self, t: f64) {
        for pools in &mut self.by_slot {
            pools.retain(|p| p.expires_at >= t && p.cut_at > t);
        }
    }

    /// Ends the pool at `pos` of `slot` at `t` and takes it off the recipient.
    fn end_pool(&mut self, slot: usize, pos: usize, t: f64, end: PoolEnd, by: Option<&str>) {
        let p = self.by_slot[slot].remove(pos);
        let outcome = &mut self.states[p.inst].pools[p.outcome];
        outcome.ended_at = t;
        outcome.end = end;
        outcome.ended_by = by.map(str::to_string);
    }

    /// Keeps a recipient's pools in drain order: priority, then time applied,
    /// then position of the source instance.
    fn insert(&mut self, slot: usize, pool: BarrierPool) {
        let pools = &mut self.by_slot[slot];
        let key = (pool.priority, pool.applied_at, pool.inst);
        let pos = pools
            .iter()
            .position(|p| (p.priority, p.applied_at, p.inst) > key)
            .unwrap_or(pools.len());
        pools.insert(pos, pool);
    }

    /// Applies `new` to `slot` and records the outcome on the cast. Returns
    /// whether the pool stands.
    ///
    /// A new pool meets the recipient's live pools as follows:
    ///   - no slot on its status: it replaces a pool of the same status (a plain
    ///     refresh) and stands next to every other pool;
    ///   - a slot on its status: at most one pool per slot stands on a recipient.
    ///     The higher dominance wins whatever the sizes; at equal dominance the new
    ///     pool replaces the old one only when it is larger than what is left of
    ///     it. Otherwise it is not applied and the old pool keeps its HP and its
    ///     expiry.
    fn apply(
        &mut self,
        all_mits: &[MitigationInstance],
        cast: &CastPools<'_>,
        slot: usize,
        new: &NewPool<'_>,
    ) -> bool {
        let status = new.status;
        let standing = self.by_slot[slot].iter().position(|p| match status.slot {
            None => p.status == status.id,
            Some(shared) => p.slot == Some(shared),
        });
        let mut kept_out_by = None;
        if let Some(pos) = standing {
            let old = &self.by_slot[slot][pos];
            let replaces = status.slot.is_none()
                || status.dominance > old.dominance
                || (status.dominance == old.dominance && new.hp > old.hp_remaining);
            if replaces {
                self.end_pool(slot, pos, cast.at, PoolEnd::Replaced, Some(cast.mit_id));
            } else {
                kept_out_by = Some(old.inst);
            }
        }
        let cut_short = cast.cut_at <= new.expires_at;
        let outcomes = &mut self.states[cast.index].pools;
        if outcomes.capacity() == 0 {
            outcomes.reserve_exact(cast.recipients_hint);
        }
        outcomes.push(PoolOutcome {
            slot_index: slot,
            status_key: status.key.to_string(),
            status_name: status.name.to_string(),
            applied_hp: round_half_up(new.hp),
            heal_multiplier: new.heal_multiplier,
            applied_at: cast.at,
            ended_at: if kept_out_by.is_some() {
                cast.at
            } else {
                new.expires_at.min(cast.cut_at)
            },
            end: if kept_out_by.is_some() {
                PoolEnd::NotApplied
            } else if cut_short {
                PoolEnd::CutShort
            } else {
                PoolEnd::Expired
            },
            ended_by: kept_out_by.map(|other| all_mits[other].id.clone()),
            breaks: Vec::new(),
            stacks_left: new.renewals.unwrap_or(0),
        });
        if kept_out_by.is_some() {
            return false;
        }
        let pool = BarrierPool {
            inst: cast.index,
            outcome: outcomes.len() - 1,
            status: status.id,
            slot: status.slot,
            priority: status.priority,
            dominance: status.dominance,
            caster: cast.caster,
            applied_at: cast.at,
            expires_at: new.expires_at,
            cut_at: cast.cut_at,
            hp_remaining: new.hp,
            renews: new.renewals.is_some(),
            renewals_left: new.renewals.unwrap_or(0),
            renew_until: new.renew_until,
            renew_hp: new.hp,
            broken: false,
        };
        self.insert(slot, pool);
        true
    }

    /// Lets the pools of `slot` absorb `damage` of a hit at `t`; returns what is
    /// left for HP.
    fn drain(&mut self, slot: usize, t: f64, damage: f64) -> f64 {
        let Some(pools) = self.by_slot.get_mut(slot) else {
            return damage;
        };
        let mut to_hp = damage;
        let mut emptied = false;
        for p in pools.iter_mut() {
            if to_hp <= 0.0 {
                break;
            }
            if p.hp_remaining <= 0.0 {
                continue;
            }
            let absorbed = p.hp_remaining.min(to_hp);
            p.hp_remaining -= absorbed;
            to_hp -= absorbed;
            if p.hp_remaining > 0.0 {
                continue;
            }
            emptied = true;
            let state = &mut self.states[p.inst];
            if p.caster == Some(slot) && state.absorbed_at.is_none() {
                state.absorbed_at = Some(t);
            }
            let outcome = &mut state.pools[p.outcome];
            if p.renews {
                // Whether the shield comes back is decided once every hit of this
                // second has landed, so a second hit now meets no shield.
                outcome.breaks.push(t);
                p.broken = true;
                self.broke.push(slot);
            } else {
                outcome.ended_at = t;
                outcome.end = PoolEnd::Consumed;
            }
        }
        if emptied {
            pools.retain(|p| p.hp_remaining > 0.0 || p.broken);
        }
        to_hp
    }

    /// After the last hit at `t`: every shield that broke at `t` comes back at the
    /// size it had at the cast, while its instance's window runs and renewals
    /// remain. The status keeps the one timer it got at the cast: a renewal never
    /// extends or restarts it. Otherwise the pool ends there.
    fn renew_broken(&mut self, t: f64) {
        for slot in self.broke.drain(..) {
            let pools = &mut self.by_slot[slot];
            for p in pools.iter_mut().filter(|p| p.broken) {
                p.broken = false;
                let outcome = &mut self.states[p.inst].pools[p.outcome];
                if p.renewals_left > 0 && t <= p.renew_until {
                    p.renewals_left -= 1;
                    p.hp_remaining = p.renew_hp;
                    outcome.stacks_left = p.renewals_left;
                } else {
                    outcome.ended_at = t;
                    outcome.end = PoolEnd::Consumed;
                }
            }
            pools.retain(|p| p.hp_remaining > 0.0);
        }
    }

    /// Total barrier HP on `slot`.
    fn shields(&self, slot: usize) -> f64 {
        self.by_slot
            .get(slot)
            // fold from +0.0: `Iterator::sum` starts at -0.0 for f64
            .map(|ps| ps.iter().fold(0.0, |s, p| s + p.hp_remaining))
            .unwrap_or(0.0)
    }
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// Returns an 8-length array of per-player results. `None` continues to mean
/// "this player wasn't targeted by this hit." Players who were targeted get a
/// [`PerPlayerHitResult`]; fully-mitigated hits show `damage_taken_to_hp: 0` and
/// `hp_after` unchanged.
pub fn compute_damage_per_player(
    hit: &BossAbilityInstance,
    hit_type: &BossAbilityType,
    all_mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    roster: &Roster,
) -> PlayerResults {
    // Single-hit entry point preserved for callers that don't yet drive the
    // time-ordered walk themselves. Builds a one-hit timeline and pulls the
    // result for this hit out of the per-instance map.
    let mut map = compute_damage_timeline(
        std::slice::from_ref(hit),
        std::slice::from_ref(hit_type),
        all_mits,
        lookup_mit_type,
        roster,
        None,
    );
    map.remove(&hit.id).unwrap_or([None; 8])
}

/// Effective max HP at a given time for a given slot. Scales the base cap by
/// every max-HP buff mit whose window covers `t` and whose recipient resolution
/// includes the slot. Stacking is multiplicative. Window is the instance's
/// resolved one, inclusive on both ends -- matches the
/// seed-at-t-applies-before-hit-at-t convention used for shields. Whatever ends
/// the buff early for a recipient (a dispel, a cut window end, a later cast of
/// its group) ends its contribution there at that time (half-open: gone *at*
/// that time).
struct MaxHpCalc<'r> {
    base_max_hp: Vec<f64>,
    roster: &'r Roster,
    /// The mits carrying `max_hp_buff_pct` (instance, type, buff %, last second
    /// of the resolved window), in `all_mits` order: the only ones the cap scan
    /// ever needs.
    buffs: Vec<(&'r MitigationInstance, &'r MitigationType, f64, f64)>,
    effective_ends: &'r HashMap<String, HashMap<String, f64>>,
}

impl MaxHpCalc<'_> {
    fn at(&self, slot_idx: usize, t: f64) -> f64 {
        let base = self
            .base_max_hp
            .get(slot_idx)
            .copied()
            .unwrap_or(PLAYER_MAX_HP);
        let Some(player) = self.roster.get(slot_idx) else {
            return base;
        };
        let mut mult = 1.0;
        for &(m, mt, buff, window_end) in &self.buffs {
            if t < m.effect_time || t > window_end {
                continue;
            }
            if !instance_reaches(mt, m, &player.id) {
                continue;
            }
            if self
                .effective_ends
                .get(&m.id)
                .and_then(|ends| ends.get(&player.id))
                .is_some_and(|&end| t >= end)
            {
                continue;
            }
            mult *= 1.0 + buff / 100.0;
        }
        // HP is conceptually integer; round to avoid float drift like
        // 100_000 * 1.1 = 110000.00000000001 leaking into UI strings and tests.
        round_half_up(base * mult)
    }
}

/// Per-instance hit-window data resolved once per damage walk.
struct MitWindow {
    /// The truncated window end (exclusive) per roster slot; `None` = whole window.
    trunc: [Option<f64>; 8],
    /// Last second of the instance's resolved window (inclusive).
    end: f64,
    /// Latest second any slot can still be covered (inclusive upper bound).
    window_end: f64,
}

/// Barrier-seeding event; each fires at a mit's effect_time.
struct BarrierEvent<'a> {
    /// mit.effect_time
    at: f64,
    /// Index of `mit` in the walk's mit list.
    index: usize,
    mit: &'a MitigationInstance,
    ty: &'a MitigationType,
    resolved: Option<&'a ResolvedCast>,
    /// The barrier the cast applies with its status: that of the form it took,
    /// absent when it has none or a prime turned it into healing.
    barrier: Option<(&'a Barrier, PoolStatus<'a>)>,
    /// The cast is a critical heal.
    critical: bool,
    /// Status of the second pool a critical cast on a single target adds.
    crit_status: Option<PoolStatus<'a>>,
    /// Interned status keys of the caster's pools the cast ends.
    removes: Vec<u32>,
    /// Status of the pool the cast copies from its target to the other slots.
    spreads: Option<PoolStatus<'a>>,
}

/// What a cast needs to read while it takes effect.
struct SeedContext<'a> {
    roster: &'a Roster,
    all_mits: &'a [MitigationInstance],
    mit_types: &'a [Option<&'a MitigationType>],
    max_hp: &'a MaxHpCalc<'a>,
    heal_mods: &'a HealMods<'a>,
    consumer_dispel_counts: &'a HashMap<String, usize>,
    instance_windows: &'a HashMap<String, InstanceWindow>,
}

/// Lets every cast up to and including `upto_t` take effect, in time order.
fn apply_seeds(
    upto_t: f64,
    seed_idx: &mut usize,
    sorted_seeds: &[BarrierEvent<'_>],
    ctx: &SeedContext<'_>,
    book: &mut PoolBook,
) {
    while let Some(seed) = sorted_seeds.get(*seed_idx) {
        if seed.at > upto_t {
            break;
        }
        // A pool that ran out before this cast is gone and cannot keep it out.
        book.expire(seed.at);
        seed_barrier(seed, ctx, book);
        *seed_idx += 1;
    }
}

/// Time-ordered walk over every boss hit in the timeline. Maintains per-player
/// HP and barrier pools across hits, so the second hit "sees" the leftover shield
/// from the first. Callers drive once per timeline snapshot.
///
/// Returns instance id -> 8-length per-slot results. `out_instance_states`, when
/// given, receives the per-mit-instance state (entries are inserted/overwritten).
///
/// Resolves the casts of `all_mits` itself and walks every one of them, so a
/// cast that the resolution finds impossible still takes effect; callers that
/// leave such casts out use [`compute_damage_timeline_resolved`].
pub fn compute_damage_timeline(
    hits: &[BossAbilityInstance],
    hit_types: &[BossAbilityType],
    all_mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    roster: &Roster,
    out_instance_states: Option<&mut HashMap<String, MitInstanceState>>,
) -> HashMap<String, PlayerResults> {
    let resolution = resolve_casts(all_mits, lookup_mit_type, roster, &HashSet::new());
    let windows = precompute_mit_windows(all_mits, lookup_mit_type, roster, &resolution);
    compute_damage_timeline_resolved(
        hits,
        hit_types,
        all_mits,
        lookup_mit_type,
        roster,
        &resolution,
        &windows,
        out_instance_states,
    )
}

/// [`compute_damage_timeline`] for casts that are already resolved.
/// `resolution` may cover more instances than `all_mits` (it is made once for
/// the whole timeline); `windows` is `precompute_mit_windows` of exactly
/// `all_mits` with that resolution.
#[allow(clippy::too_many_arguments)]
pub fn compute_damage_timeline_resolved(
    hits: &[BossAbilityInstance],
    hit_types: &[BossAbilityType],
    all_mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    roster: &Roster,
    resolution: &CastResolution,
    windows: &MitWindows,
    out_instance_states: Option<&mut HashMap<String, MitInstanceState>>,
) -> HashMap<String, PlayerResults> {
    // Each hit of a multi-hit placement is walked as a hit of its own.
    let hits = flat_hits(hits);
    let hits: &[BossAbilityInstance] = &hits;
    let type_by_id: HashMap<&str, &BossAbilityType> =
        hit_types.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut out: HashMap<String, PlayerResults> = HashMap::new();

    // Per-player state walked in chronological order. Only shield pools carry
    // between hits; HP is computed per-hit against max HP.
    let base_max_hp: Vec<f64> = roster
        .iter()
        .map(|s| s.hp.unwrap_or(PLAYER_MAX_HP))
        .collect();

    // Mit-window resolutions computed once per snapshot. See mit_windows.rs.
    //   - instance: each instance's resolved active window.
    //   - dispelled_ends: earliest dispel time per instance (caster slot). Past
    //     this time, the instance's % mit, tiers, max-HP buff, and conditional
    //     gating all stop on its caster. Barriers seeded before are locked.
    //   - consumer_dispel_counts: per `consumes_many` consumer, how many distinct
    //     types it actually dispelled -- drives the per-effect barrier bonus.
    //   - effective_ends: per (instance, recipient), exclusive upper bound when a
    //     same-group refresh or a dispel truncates the natural window.
    //   - conditional_satisfied: per `conditional_bonus` instance, did the gate
    //     fire at cast time?
    let instance_windows = &windows.instance;
    let dispelled_ends = &windows.dispelled_ends;
    let consumer_dispel_counts = &windows.consumer_dispel_counts;
    let effective_ends = &windows.effective_ends;
    let conditional_satisfied = &windows.conditional_satisfied;

    // Resolve every instance's library type once; the hit loop below would
    // otherwise repeat the lookup for each (hit, player, instance).
    let mit_types: Vec<Option<&MitigationType>> = all_mits
        .iter()
        .map(|m| lookup_mit_type(&m.type_id))
        .collect();

    // Last second of an instance's resolved window.
    let end_of = |m: &MitigationInstance, mt: &MitigationType| match instance_windows.get(&m.id) {
        Some(w) => w.end,
        None => m.effect_time + instance_active_duration_seconds(mt, Some(m)),
    };

    let max_hp = MaxHpCalc {
        base_max_hp,
        roster,
        buffs: all_mits
            .iter()
            .zip(&mit_types)
            .filter_map(|(m, mt)| {
                let mt = (*mt)?;
                Some((m, mt, mt.max_hp_buff_pct?, end_of(m, mt)))
            })
            .collect(),
        effective_ends,
    };
    let heal_mods = HealMods::new(
        all_mits,
        &mit_types,
        instance_windows,
        dispelled_ends,
        effective_ends,
    );

    // Per instance: the truncated window end for each roster slot (the
    // `effective_ends` lookup the hit loop needs), and the latest second at which
    // the instance can cover any hit. A hit outside `[effect_time, window_end]` is
    // never covered by that instance, so the hit loop skips it without the
    // per-player checks.
    let windows_of: Vec<MitWindow> = all_mits
        .iter()
        .zip(&mit_types)
        .map(|(m, mt)| {
            let mut trunc = [None; 8];
            let mut end = f64::NEG_INFINITY;
            let mut window_end = f64::NEG_INFINITY;
            if let Some(mt) = mt {
                end = end_of(m, mt);
                window_end = end;
                if let Some(ends) = effective_ends.get(&m.id) {
                    for (slot_trunc, player) in trunc.iter_mut().zip(roster.iter()) {
                        *slot_trunc = ends.get(&player.id).copied();
                        if let Some(end) = *slot_trunc {
                            if end > window_end {
                                window_end = end;
                            }
                        }
                    }
                }
            }
            MitWindow {
                trunc,
                end,
                window_end,
            }
        })
        .collect();

    // Internal per-instance state, parallel to `all_mits`. Always tracked so
    // cross-type consume can record its parent association; the entries that hold
    // anything are copied to out_instance_states at the end if provided.
    let mut book = PoolBook {
        by_slot: roster.iter().map(|_| Vec::new()).collect(),
        states: vec![MitInstanceState::default(); all_mits.len()],
        broke: Vec::new(),
    };

    // What the resolution changed about a cast's timing, for the readers that
    // only see the per-instance state.
    for ((m, mt), state) in all_mits.iter().zip(&mit_types).zip(&mut book.states) {
        let Some(mt) = mt else {
            continue;
        };
        if let Some(recast) = resolution
            .get(&m.id)
            .map(|r| r.recast_seconds)
            .filter(|r| *r != mt.cooldown_seconds)
        {
            state.recast_seconds = Some(recast);
        }
        if let Some(w) = instance_windows
            .get(&m.id)
            .filter(|w| w.cause != WindowEndCause::Natural)
        {
            state.active_seconds = Some(w.end - w.start);
        }
    }

    let any_window_state = !conditional_satisfied.is_empty()
        || !dispelled_ends.is_empty()
        || !consumer_dispel_counts.is_empty();
    if any_window_state {
        for (m, state) in all_mits.iter().zip(&mut book.states) {
            if conditional_satisfied.get(&m.id).copied().unwrap_or(false) {
                state.conditional_bonus_applied = Some(true);
            }
            state.dispelled_at = dispelled_ends.get(&m.id).copied();
            if consumer_dispel_counts.get(&m.id).is_some_and(|&c| c > 0) {
                state.dispel_bonus_applied = Some(true);
            }
        }
    }

    // Pre-compute barrier-seeding events; each fires at a mit's effect_time. We
    // don't gate seeding on coverage of any single hit -- barriers apply
    // independently of any given hit (they wait for any hit during their window).
    // Consumer mits (those with `consumes`) emit a seed even if they have no
    // barrier themselves -- the seed handles the dispel side-effect on the
    // consumed pool.
    let mut interner = Interner::default();
    let mut barrier_events: Vec<BarrierEvent<'_>> = Vec::new();
    for (index, (m, mt)) in all_mits.iter().zip(&mit_types).enumerate() {
        let Some(mt) = *mt else {
            continue;
        };
        let resolved = resolution.get(&m.id);
        let barrier =
            resolved_barrier(mt, resolved).filter(|_| !resolved.is_some_and(|r| r.no_barrier));
        if barrier.is_none()
            && mt.consumes.is_none()
            && mt.removes_pools.is_none()
            && mt.spreads_pool.is_none()
        {
            continue;
        }
        let critical = barrier.is_some_and(|b| barrier_is_critical(b, m, resolved));
        let crit_status = barrier
            .filter(|_| critical && mt.affects != MitAffects::Party)
            .and_then(|b| b.crit.as_ref()?.extra_status.as_ref())
            .map(|st| interner.explicit(st));
        barrier_events.push(BarrierEvent {
            at: m.effect_time,
            index,
            mit: m,
            ty: mt,
            resolved,
            barrier: barrier.map(|b| (b, interner.status(mt, b))),
            critical,
            crit_status,
            removes: mt
                .removes_pools
                .iter()
                .flat_map(|r| &r.statuses)
                .map(|key| interner.id(key))
                .collect(),
            spreads: mt
                .spreads_pool
                .as_ref()
                .map(|s| interner.explicit(&s.status)),
        });
    }

    // Per slot, the hit counters of that slot's own casts: a hit on a slot
    // without one costs an empty-slice check.
    let mut counters: Vec<Vec<HitCounterState>> = roster.iter().map(|_| Vec::new()).collect();
    for (index, (m, mt)) in all_mits.iter().zip(&mit_types).enumerate() {
        let Some((mt, counter)) = mt.and_then(|mt| Some((mt, mt.hit_counter?))) else {
            continue;
        };
        let Some(caster) = roster.iter().position(|s| s.id == m.player_slot_id) else {
            continue;
        };
        counters[caster].push(HitCounterState {
            inst: index,
            start: m.effect_time,
            end: end_of(m, mt),
            end_inclusive: instance_windows.get(&m.id).is_none_or(|w| w.end_inclusive),
            stacks_left: counter.stacks,
            min_interval: counter.min_interval_seconds,
            last: f64::NEG_INFINITY,
        });
    }

    // Per slot, the waits for a hit that starts an effect or ends a window; a slot
    // without one costs an empty-slice check per hit. `fired_at` (parallel to
    // `all_mits`) holds the second a window ended on its first hit.
    let mut watches: Vec<Vec<TriggerWatch>> = roster.iter().map(|_| Vec::new()).collect();
    let mut hit_started: Vec<HitStartedMit> = Vec::new();
    let mut fired_at: Vec<Option<f64>> = vec![None; all_mits.len()];
    let mut any_window_ends_on_hit = false;
    for (index, (m, mt)) in all_mits.iter().zip(&mit_types).enumerate() {
        let Some(mt) = *mt else {
            continue;
        };
        let secondary_waits = mt
            .secondary
            .iter()
            .enumerate()
            .filter_map(|(k, e)| match e.start {
                EffectStart::OnTrigger {
                    trigger: HitTrigger::Hit,
                    ..
                } => Some((Some(k), false)),
                EffectStart::OnTrigger {
                    trigger: HitTrigger::HpLoss,
                    ..
                } => Some((Some(k), true)),
                _ => None,
            });
        let main_wait = (mt.ends_on == Some(HitTrigger::Hit)).then_some((None, false));
        for (effect, hp_loss) in main_wait.into_iter().chain(secondary_waits) {
            for (slot_watches, player) in watches.iter_mut().zip(roster.iter()) {
                if !instance_reaches(mt, m, &player.id) {
                    continue;
                }
                slot_watches.push(TriggerWatch {
                    inst: index,
                    effect,
                    hp_loss,
                    start: m.effect_time,
                    end: end_of(m, mt),
                    end_inclusive: instance_windows.get(&m.id).is_none_or(|w| w.end_inclusive),
                    fired: false,
                });
            }
        }
        if mt.ends_on == Some(HitTrigger::Hit) {
            any_window_ends_on_hit = true;
            let caster = roster.iter().position(|s| s.id == m.player_slot_id);
            for e in &mt.secondary {
                if let (Some(slot), EffectKind::Mitigation, EffectStart::OnTrigger { .. }) =
                    (caster, e.kind, e.start)
                {
                    hit_started.push(HitStartedMit {
                        inst: index,
                        slot,
                        duration: e.duration_seconds,
                        mitigation: e.mitigation_per_type,
                    });
                }
            }
        }
    }
    let ctx = SeedContext {
        roster,
        all_mits,
        mit_types: &mit_types,
        max_hp: &max_hp,
        heal_mods: &heal_mods,
        consumer_dispel_counts,
        instance_windows,
    };

    // Chronological order, a tank buster before the other hits of its second (see
    // `hit_order`), else by natural input order -- barrier seeds at t are applied
    // before hit at t (so a shield and the boss hit landing on the same second
    // protects the player).
    let mut sorted_hits: Vec<&BossAbilityInstance> = hits.iter().collect();
    sorted_hits.sort_by(|a, b| hit_order(a, b, hit_types));
    barrier_events.sort_by(|a, b| cmp_f64(a.at, b.at));
    let sorted_seeds = barrier_events;

    let mut seed_idx = 0usize;
    // Time of the hit processed last; shields that broke then are renewed once
    // the walk moves past it.
    let mut last_hit_time = f64::NEG_INFINITY;

    for inst in sorted_hits {
        if inst.effect_time != last_hit_time {
            if !book.broke.is_empty() {
                book.renew_broken(last_hit_time);
            }
            last_hit_time = inst.effect_time;
        }
        apply_seeds(
            inst.effect_time,
            &mut seed_idx,
            &sorted_seeds,
            &ctx,
            &mut book,
        );
        book.expire(inst.effect_time);

        let Some(ty) = type_by_id.get(inst.type_id.as_str()).copied() else {
            out.insert(inst.id.clone(), [None; 8]);
            continue;
        };

        let resolved_hit = resolve_hit(inst, ty, roster);
        // Stack splits the type's base damage evenly across the picked targets;
        // each player then applies their own mits to their share.
        let resolved_ability = resolve_boss_ability(inst, ty);
        let base_damage = per_person_share(&resolved_hit, resolved_ability.damage);
        let mut result: PlayerResults = [None; 8];

        // The instances whose window contains this hit, in `all_mits` order (the
        // order the per-player product multiplies in).
        let live: Vec<usize> = windows_of
            .iter()
            .zip(all_mits)
            .enumerate()
            .filter(|(_, (w, m))| {
                !(resolved_hit.effect_time < m.effect_time
                    || resolved_hit.effect_time > w.window_end)
            })
            .map(|(mi, _)| mi)
            .collect();

        for (i, slot) in result.iter_mut().enumerate() {
            if !hit_lands_on(&resolved_hit, i, roster) {
                continue;
            }
            let mut post_mit = base_damage;
            for &mi in &live {
                let (m, Some(mt)) = (&all_mits[mi], mit_types[mi]) else {
                    continue;
                };
                // Untargetable boss: a boss_debuff can't land, so its % mit doesn't
                // apply. Single check at the per-hit level (boss_debuff mits never
                // seed barriers -- instance_reaches returns false -- so the
                // seeding path is already a no-op for them).
                if mt.affects == MitAffects::BossDebuff && !resolved_ability.boss_targetable {
                    continue;
                }
                let window = &windows_of[mi];
                // A window that ends on its first hit still covers that hit, and
                // any other hit at the same second.
                let ended_on_hit = any_window_ends_on_hit
                    && fired_at[mi].is_some_and(|f| resolved_hit.effect_time > f);
                if !ended_on_hit
                    && mit_covers_until(
                        m,
                        mt,
                        &resolved_hit,
                        i,
                        roster,
                        window.end,
                        window.trunc[i],
                    )
                {
                    // A satisfied conditional bonus adds its percentage points to
                    // the outer reduction. The gate is a cast-time snapshot: it
                    // applies for every hit this instance covers, even if the
                    // gating entry falls off mid-window.
                    let mut pct = mit_percent_for(mt, resolved_hit.damage_type);
                    if let Some(cb) = &mt.conditional_bonus {
                        if conditional_satisfied.get(&m.id).copied().unwrap_or(false) {
                            pct += cb.mitigation_per_type.percent_for(resolved_hit.damage_type);
                        }
                    }
                    post_mit *= 1.0 - pct / 100.0;
                    // Tier boosts: each tier whose [offset, offset+duration] window
                    // contains the hit's instance-relative time applies
                    // multiplicatively on top of the outer reduction. Models tank
                    // tiered mits like PLD Holy Sheltron (15% x 15% for 0-4s, 15%
                    // for 4-8s).
                    if let Some(tiers) = &mt.tiers {
                        let rel = resolved_hit.effect_time - m.effect_time;
                        for tier in tiers {
                            if rel < tier.offset_seconds {
                                continue;
                            }
                            if rel > tier.offset_seconds + tier.duration_seconds {
                                continue;
                            }
                            let tier_pct = tier
                                .mitigation_per_type
                                .percent_for(resolved_hit.damage_type);
                            if tier_pct > 0.0 {
                                post_mit *= 1.0 - tier_pct / 100.0;
                            }
                        }
                    }
                }
            }
            // What the hit that ended a window starts: a percentage on the caster
            // for the seconds after it.
            for started in hit_started.iter().filter(|s| s.slot == i) {
                let Some(fired) = fired_at[started.inst] else {
                    continue;
                };
                let t = resolved_hit.effect_time;
                let cut = windows_of[started.inst].trunc[i]
                    .into_iter()
                    .chain(book.states[started.inst].dispelled_at)
                    .reduce(f64::min);
                if t > fired && t <= fired + started.duration && cut.is_none_or(|c| t < c) {
                    let pct = started.mitigation.percent_for(resolved_hit.damage_type);
                    if pct > 0.0 {
                        post_mit *= 1.0 - pct / 100.0;
                    }
                }
            }
            let job = roster
                .get(i)
                .map(|s| s.job)
                .unwrap_or(super::types::JobOrUnset::Unset);
            if derive_role(job) == Role::Tank {
                post_mit *= TANK_MASTERY_MULTIPLIER;
            }

            // Pools absorb in drain order. Only this path records an absorption:
            // a pool dropped by expiry, replacement or cross-type consume never
            // does, matching CD-reduce-on-absorb's "absorbed by a boss hit".
            let to_hp = book.drain(i, inst.effect_time, post_mit);

            // The first hit that lands (or takes HP) inside an armed span starts
            // or ends what waits for it.
            for w in &mut watches[i] {
                let t = inst.effect_time;
                if w.fired || !w.is_open(t) || (w.hp_loss && to_hp <= 0.0) {
                    continue;
                }
                w.fired = true;
                book.states[w.inst].triggers.push(TriggerFired {
                    effect: w.effect,
                    slot_index: i,
                    at: t,
                });
                if w.effect.is_none() {
                    fired_at[w.inst] = Some(t);
                }
            }

            // A hit that takes HP from the caster uses up one stack of each of
            // the caster's running hit counters, at most one per interval.
            if to_hp > 0.0 {
                let t = inst.effect_time;
                for c in &mut counters[i] {
                    let open = c.start <= t && (t < c.end || (c.end_inclusive && t == c.end));
                    if c.stacks_left == 0 || !open || t - c.last < c.min_interval {
                        continue;
                    }
                    c.last = t;
                    c.stacks_left -= 1;
                    let state = &mut book.states[c.inst];
                    state.counter_hits.push(t);
                    if c.stacks_left == 0 {
                        state.counter_ended_at = Some(t);
                    }
                }
            }

            let cap = max_hp.at(i, inst.effect_time);
            let new_hp = (cap - to_hp).max(0.0);
            let shields_after = book.shields(i);
            *slot = Some(PerPlayerHitResult {
                damage_taken_to_hp: to_hp,
                hp_after: new_hp,
                hp_before: cap,
                active_shields_after: shields_after,
                max_hp: cap,
                lethal: to_hp >= cap,
            });
        }

        out.insert(inst.id.clone(), result);
    }

    if !book.broke.is_empty() {
        book.renew_broken(last_hit_time);
    }
    // Drain seeds past the last hit so cross-type consume records its parent
    // association even for placements that occur after every boss hit (or on
    // timelines with no hits at all). No barrier/HP math depends on this; only
    // state tracking does.
    apply_seeds(f64::INFINITY, &mut seed_idx, &sorted_seeds, &ctx, &mut book);

    if let Some(out_states) = out_instance_states {
        let empty = MitInstanceState::default();
        out_states.extend(
            all_mits
                .iter()
                .zip(book.states)
                .filter(|(_, state)| *state != empty)
                .map(|(m, state)| (m.id.clone(), state)),
        );
    }
    out
}

/// Lets one cast take effect: the cross-type consume first, then the pools it
/// ends, its own pool on every recipient, and the pool it copies to the other
/// slots. How a new pool meets the pools already standing is [`PoolBook::apply`].
fn seed_barrier(seed: &BarrierEvent<'_>, ctx: &SeedContext<'_>, book: &mut PoolBook) {
    let (mit, ty, roster) = (seed.mit, seed.ty, ctx.roster);
    let caster_idx = roster.iter().position(|s| s.id == mit.player_slot_id);
    // Cross-type consume: dispel the consumed mit's barrier pool on the caster
    // slot before seeding this mit's own pool. Independent of whether this mit
    // itself carries a barrier (a future utility-only consumer still ends the
    // prior pool). The dispelled pool's source instance id is recorded on the
    // consumer for downstream cooldown-mirror / CD-reduce attribution.
    if let (Some(consumed_id), Some(caster)) = (&ty.consumes, caster_idx) {
        let is_consumed =
            |p: &BarrierPool| ctx.mit_types[p.inst].is_some_and(|t| t.id == *consumed_id);
        while let Some(pos) = book.by_slot[caster].iter().position(is_consumed) {
            let source = book.by_slot[caster][pos].inst;
            let state = &mut book.states[seed.index];
            if state.consumed_from_instance_id.is_none() {
                state.consumed_from_instance_id = Some(ctx.all_mits[source].id.clone());
            }
            book.end_pool(caster, pos, seed.at, PoolEnd::Removed, Some(&mit.id));
        }
    }
    // Pool removal: the caster's own pools of the listed statuses end on every
    // recipient. Another caster's pools of the same status stay.
    if let (false, Some(caster)) = (seed.removes.is_empty(), caster_idx) {
        let mut removed = 0;
        for slot in 0..book.by_slot.len() {
            let is_listed =
                |p: &BarrierPool| p.caster == Some(caster) && seed.removes.contains(&p.status);
            while let Some(pos) = book.by_slot[slot].iter().position(is_listed) {
                book.end_pool(slot, pos, seed.at, PoolEnd::Removed, Some(&mit.id));
                removed += 1;
            }
        }
        if removed > 0 {
            book.states[seed.index].pool_action_count = Some(removed);
        }
    }
    let cast = CastPools {
        index: seed.index,
        mit_id: &mit.id,
        at: seed.at,
        caster: caster_idx,
        // The instance's early end takes every pool with it.
        cut_at: ctx
            .instance_windows
            .get(&mit.id)
            .filter(|w| w.cause == WindowEndCause::Override)
            .map_or(f64::INFINITY, |w| w.end),
        // Party barriers and copies reach everyone: size the list once instead
        // of growing it.
        recipients_hint: if ty.affects == MitAffects::Party || seed.spreads.is_some() {
            8
        } else {
            1 + usize::from(seed.crit_status.is_some())
        },
    };
    if let Some((barrier, status)) = seed.barrier {
        seed_own_pools(seed, barrier, status, &cast, ctx, book);
    }
    if let Some(status) = seed.spreads {
        spread_pool(seed, status, &cast, ctx, book);
    }
}

/// Puts the cast's own barrier on every recipient it reaches.
fn seed_own_pools(
    seed: &BarrierEvent<'_>,
    barrier: &Barrier,
    status: PoolStatus<'_>,
    cast: &CastPools<'_>,
    ctx: &SeedContext<'_>,
    book: &mut PoolBook,
) {
    let (mit, ty, roster) = (seed.mit, seed.ty, ctx.roster);
    let caster_idx = cast.caster;
    // A barrier sized by the time since the parent's cast; without the parent in
    // the walk it keeps its first value.
    let value = barrier
        .elapsed_scale
        .as_ref()
        .and_then(|scale| {
            let parent_id = mit.parent_instance_id.as_deref()?;
            let parent = ctx.all_mits.iter().find(|m| m.id == parent_id)?;
            elapsed_scale_value(scale, mit.effect_time - parent.effect_time)
        })
        .unwrap_or(barrier.value);
    // Per-dispelled-effect bonus: barrier value scales linearly with the count of
    // `consumes_many` types this cast actually dispelled. Applied uniformly to
    // every recipient -- the bonus is a property of the cast, not per-slot.
    let dispel_count = ctx
        .consumer_dispel_counts
        .get(&mit.id)
        .copied()
        .unwrap_or(0);
    let bonus_pct = ty.barrier_bonus_per_dispelled_pct.unwrap_or(0.0) * dispel_count as f64;
    let effective_value = value + bonus_pct;
    // A potency barrier scales with the caster's Mind (default Mind without a
    // roster slot for the caster), with the healing factor of a prime the cast
    // used, and with the critical multiplier.
    let mind = caster_idx
        .and_then(|c| roster.get(c))
        .map_or(MIND_DEFAULT, slot_mind);
    let prime_factor = seed.resolved.map_or(1.0, |r| r.heal_factor_from_prime);
    let crit_factor = if seed.critical {
        CRIT_HEAL_MULTIPLIER
    } else {
        1.0
    };
    // A pool lasts the barrier's own time, else the instance's natural length.
    let active = instance_active_duration_seconds(ty, Some(mit));
    let lifetime = barrier.duration_seconds.unwrap_or(active);
    let expires_at = mit.effect_time + lifetime;
    for i in 0..8 {
        let Some(player) = roster.get(i) else {
            continue;
        };
        if !instance_reaches(ty, mit, &player.id) {
            continue;
        }
        let (hp_pool, heal_multiplier) = match barrier.kind {
            BarrierKind::MaxHpPct => {
                let basis_idx = match barrier.basis {
                    BarrierBasis::Recipient => i,
                    BarrierBasis::Caster => caster_idx.unwrap_or(i),
                };
                // A tank's potency shield takes the caster's Strength when the slot
                // has one, whoever the pool sits on; no healing modifier or crit.
                let from_strength = barrier.tank_potency.zip(
                    caster_idx
                        .and_then(|c| roster.get(c))
                        .and_then(slot_strength),
                );
                if let Some((potency, strength)) = from_strength {
                    (round_half_up(tank_potency_hp(potency, strength)), 1.0)
                } else {
                    let cap = ctx.max_hp.at(basis_idx, mit.effect_time);
                    ((cap * effective_value) / 100.0, 1.0)
                }
            }
            BarrierKind::Potency => {
                let factor =
                    ctx.heal_mods
                        .factor(&mit.player_slot_id, &player.id, ty.gcd, mit.effect_time)
                        * prime_factor;
                (
                    round_half_up(potency_hp(value, mind) * factor * crit_factor),
                    factor,
                )
            }
        };
        if hp_pool.is_nan() || hp_pool <= 0.0 {
            continue;
        }
        let new = NewPool {
            status,
            hp: hp_pool,
            heal_multiplier,
            expires_at,
            renewals: barrier.renewals.map(|r| r.count),
            renew_until: mit.effect_time + active,
        };
        book.apply(ctx.all_mits, cast, i, &new);
        // A critical heal on a single target leaves a second pool of the same
        // size under its own status, whether or not the first one stands.
        if let Some(extra) = seed.crit_status {
            let extra = NewPool {
                status: extra,
                renewals: None,
                ..new
            };
            book.apply(ctx.all_mits, cast, i, &extra);
        }
    }
}

/// Takes the caster's own pool of `status` on the cast's target over: the source
/// ends there ([`PoolEnd::Spread`]) and the same barrier, with what is left of it
/// and its expiry, goes on every slot under this cast (every slot of the
/// instance's slot limit, when it has one, and always the target). Each copy meets
/// the pools standing on its slot like any new pool.
fn spread_pool(
    seed: &BarrierEvent<'_>,
    status: PoolStatus<'_>,
    cast: &CastPools<'_>,
    ctx: &SeedContext<'_>,
    book: &mut PoolBook,
) {
    let (mit, ty, roster) = (seed.mit, seed.ty, ctx.roster);
    let Some(caster) = cast.caster else {
        return;
    };
    let Some(target) = roster.iter().position(|s| instance_reaches(ty, mit, &s.id)) else {
        return;
    };
    let Some(pos) = book.by_slot[target]
        .iter()
        .position(|p| p.status == status.id && p.caster == Some(caster))
    else {
        return;
    };
    let source = &book.by_slot[target][pos];
    let (hp, expires_at, source_inst) = (source.hp_remaining, source.expires_at, source.inst);
    book.end_pool(target, pos, seed.at, PoolEnd::Spread, Some(&mit.id));
    book.states[seed.index].spread_from_instance_id = Some(ctx.all_mits[source_inst].id.clone());
    let only = mit.only_slot_ids.as_deref().filter(|o| !o.is_empty());
    let new = NewPool {
        status,
        hp,
        heal_multiplier: 1.0,
        expires_at,
        renewals: None,
        renew_until: f64::NEG_INFINITY,
    };
    let mut applied = 0;
    for (i, player) in roster.iter().enumerate() {
        if i != target && only.is_some_and(|o| !o.contains(&player.id)) {
            continue;
        }
        if book.apply(ctx.all_mits, cast, i, &new) {
            applied += 1;
        }
    }
    book.states[seed.index].pool_action_count = Some(applied);
}

/// Blocking footprint (in seconds) for a single mit instance -- the period from
/// `inst.effect_time` during which no other instance of the same (type,
/// recipient) may be placed or dragged into. Equals
/// `max(effective_cooldown_seconds, active)`: the buff's active window is itself
/// blocking even when the cooldown is shorter than the duration (Holy Sheltron:
/// 5s CD, 8s active). `active` is the instance's resolved window as the walk
/// reported it (held abilities: their held length; shorter after an early end,
/// longer after an extension). A GCD cast is the exception: only its recast
/// blocks, because its shield may be recast while it lasts.
pub fn effective_bar_footprint_seconds(
    inst: &MitigationInstance,
    ty: &MitigationType,
    all_mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    per_instance_state: &HashMap<String, MitInstanceState>,
) -> f64 {
    let cooldown =
        effective_cooldown_seconds(inst, ty, all_mits, lookup_mit_type, per_instance_state);
    if ty.gcd {
        cooldown
    } else {
        cooldown.max(state_active_seconds(per_instance_state, inst, ty))
    }
}

/// Effective cooldown (in seconds) for a single mit instance -- the length from
/// `inst.effect_time` to the end of this instance's footprint after applying
/// CD-reduce-on-absorb. Two cases:
///   1. Non-consumer mit (e.g. PCT Tempera Coat): self-absorb reduces self's CD;
///      additionally, any consumer instance that dispelled THIS instance and was
///      itself absorbed contributes its own reduction (Grassa-absorbed -> -30 to
///      Coat).
///   2. Consumer mit (e.g. PCT Tempera Grassa): the consumer's footprint ends at
///      the SAME absolute time as its parent's -- Grassa is a chained extension of
///      Coat, not an independent ability. The returned value is
///      `(parent.effect_time + parent_effective_cd) - inst.effect_time` so the
///      caller's bar ends at the parent's endpoint x-coordinate. Parent comes from
///      `consumed_from_instance_id` when recorded by the engine; for consumers
///      placed without a live consumed pool (gated/conflicted), the function
///      looks up the in-window consumed-type instance on the same caster slot --
///      its yellow-dashed bar still mirrors a Coat endpoint. Falls back to the
///      consumer's own data CD only when no candidate is found at all.
pub fn effective_cooldown_seconds(
    inst: &MitigationInstance,
    ty: &MitigationType,
    all_mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    per_instance_state: &HashMap<String, MitInstanceState>,
) -> f64 {
    if ty.consumes.is_some() {
        if let Some((parent_inst, parent_type)) =
            find_consumed_parent(inst, ty, all_mits, lookup_mit_type, per_instance_state)
        {
            let parent_cd = effective_cooldown_seconds(
                parent_inst,
                parent_type,
                all_mits,
                lookup_mit_type,
                per_instance_state,
            );
            return (parent_inst.effect_time + parent_cd - inst.effect_time).max(0.0);
        }
        return state_recast_seconds(per_instance_state, inst, ty);
    }
    let mut reduction = 0.0;
    let self_state = per_instance_state.get(&inst.id);
    if self_state.is_some_and(|s| s.absorbed_at.is_some()) {
        if let Some(r) = ty.cooldown_reduce_on_absorb {
            reduction += r;
        }
    }
    // Only a state that records `inst` as its consumed parent can contribute below;
    // scanning the state map for one is far cheaper than hashing every mit id.
    let has_consumer = per_instance_state
        .values()
        .any(|s| s.consumed_from_instance_id.as_deref() == Some(inst.id.as_str()));
    let candidates = if has_consumer { all_mits } else { &[] };
    for other in candidates {
        if other.id == inst.id {
            continue;
        }
        let Some(other_state) = per_instance_state.get(&other.id) else {
            continue;
        };
        if other_state.consumed_from_instance_id.as_deref() != Some(inst.id.as_str()) {
            continue;
        }
        if other_state.absorbed_at.is_none() {
            continue;
        }
        if let Some(other_type) = lookup_mit_type(&other.type_id) {
            if let Some(r) = other_type.cooldown_reduce_on_absorb {
                reduction += r;
            }
        }
    }
    let recast = self_state
        .and_then(|s| s.recast_seconds)
        .unwrap_or(ty.cooldown_seconds);
    (recast - reduction).max(0.0)
}

fn find_consumed_parent<'m, 't>(
    inst: &MitigationInstance,
    ty: &MitigationType,
    all_mits: &'m [MitigationInstance],
    lookup_mit_type: MitTypeLookup<'t>,
    per_instance_state: &HashMap<String, MitInstanceState>,
) -> Option<(&'m MitigationInstance, &'t MitigationType)> {
    if let Some(recorded_id) = per_instance_state
        .get(&inst.id)
        .and_then(|s| s.consumed_from_instance_id.as_deref())
        .filter(|id| !id.is_empty())
    {
        let rec = all_mits.iter().find(|m| m.id == recorded_id);
        let rec_type = rec.and_then(|r| lookup_mit_type(&r.type_id));
        if let (Some(rec), Some(rec_type)) = (rec, rec_type) {
            return Some((rec, rec_type));
        }
    }
    let consumed_id = ty.consumes.as_deref()?;
    let consumed_type = lookup_mit_type(consumed_id)?;
    // Latest in-window same-caster instance of the consumed type. Used for the
    // gated-consumer case (consumer placed when the consumed pool was already
    // absorbed) -- the bar still mirrors the would-be parent's endpoint.
    let mut best: Option<&'m MitigationInstance> = None;
    for other in all_mits {
        if other.type_id != consumed_id {
            continue;
        }
        if other.player_slot_id != inst.player_slot_id {
            continue;
        }
        let end =
            other.effect_time + state_active_seconds(per_instance_state, other, consumed_type);
        if !(other.effect_time <= inst.effect_time && inst.effect_time < end) {
            continue;
        }
        if best.is_none_or(|b| other.effect_time > b.effect_time) {
            best = Some(other);
        }
    }
    best.map(|b| (b, consumed_type))
}

/// Per-effect-time damage chips, in first-occurrence order of the effect times
/// among the input hits (insertion order). Look up one
/// time with [`DamageByTime::get`] or walk them with [`DamageByTime::iter`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DamageByTime {
    entries: Vec<(f64, PlayerResults)>,
    index: HashMap<u64, usize>,
}

/// Map key for an effect time: `+0` and `-0` must be the same key, so normalize
/// the zero sign before taking the bits.
fn time_key(t: f64) -> u64 {
    if t == 0.0 {
        0
    } else {
        t.to_bits()
    }
}

impl DamageByTime {
    /// Per-player results of the chip at exactly `t` (exact float equality).
    pub fn get(&self, t: f64) -> Option<&PlayerResults> {
        self.index.get(&time_key(t)).map(|&i| &self.entries[i].1)
    }

    /// `(effect_time, per-player results)` in first-occurrence order.
    pub fn iter(&self) -> impl Iterator<Item = (f64, &PlayerResults)> {
        self.entries.iter().map(|(t, r)| (*t, r))
    }

    /// The effect times, in first-occurrence order.
    pub fn times(&self) -> impl Iterator<Item = f64> + '_ {
        self.entries.iter().map(|(t, _)| *t)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn push(&mut self, t: f64, results: PlayerResults) {
        self.index.insert(time_key(t), self.entries.len());
        self.entries.push((t, results));
    }
}

/// Collapses the per-instance damage map into a per-effect-time map: every boss
/// hit landing at the same second is treated as one combined event for display
/// purposes. Per player, post-mit damages add together, lethality applies against
/// the summed total, and HP-after is recomputed from `max_hp - total`. Shield
/// state is carried from the engine's last-processed hit at each time -- the
/// engine already drains pools sequentially across simultaneous hits, so the
/// final `active_shields_after` for any given time is whatever the last hit at
/// that time reported.
///
/// Carried HP fold: after bucketing, the buckets are walked in ascending
/// effect-time order to thread each player's HP across their own chips. A chip
/// whose slot is flagged no-Full-heal by any contributing instance (OR-merge)
/// enters at the previous chip's exit HP (clamped to the current cap) instead of
/// resetting to max. A chip with no flag -- the default -- enters at the cap,
/// reproducing plain per-hit HP isolation exactly. The roster
/// supplies the index->slot-id map for the flag lookup.
pub fn aggregate_damage_by_time(
    hits: &[BossAbilityInstance],
    damage_by_instance: &HashMap<String, PlayerResults>,
    roster: &Roster,
) -> DamageByTime {
    fold_damage_by_time(hits, damage_by_instance, roster, &[]).0
}

/// The active window of an instance whose type has a death trigger, as the
/// fold over the damage chips needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct DeathTriggerWindow {
    pub instance_id: String,
    /// The caster's slot index in the roster.
    pub slot_index: usize,
    /// The instance's resolved window.
    pub start: f64,
    pub end: f64,
    pub end_inclusive: bool,
    /// How long the caster cannot die once the window triggered.
    pub seconds: f64,
}

/// The death-trigger windows of `mits`, in input order. `windows` is the window
/// computation of the same mits; pass only the mits that take part in the damage
/// math.
pub fn death_trigger_windows(
    mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    roster: &Roster,
    windows: &MitWindows,
) -> Vec<DeathTriggerWindow> {
    let mut out = Vec::new();
    for m in mits {
        let Some((ty, trigger)) =
            lookup_mit_type(&m.type_id).and_then(|ty| Some((ty, ty.death_trigger.as_ref()?)))
        else {
            continue;
        };
        let Some(slot_index) = roster.iter().position(|s| s.id == m.player_slot_id) else {
            continue;
        };
        let (end, end_inclusive) = match windows.instance.get(&m.id) {
            Some(w) => (w.end, w.end_inclusive),
            None => (
                m.effect_time + instance_active_duration_seconds(ty, Some(m)),
                true,
            ),
        };
        out.push(DeathTriggerWindow {
            instance_id: m.id.clone(),
            slot_index,
            start: m.effect_time,
            end,
            end_inclusive,
            seconds: trigger.seconds,
        });
    }
    out
}

/// [`aggregate_damage_by_time`] with the death-trigger windows applied, plus
/// the windows that triggered as `(instance id, time)`.
///
/// Per slot, chips in ascending time, once the entering HP is known:
///   1. while a triggered window of the slot runs (through `seconds` after the
///      trigger) the chip is not lethal and leaves at least 1 HP;
///   2. otherwise a chip that would kill triggers the slot's first open window
///      that has not triggered yet: the chip is not lethal and leaves 1 HP;
///   3. otherwise the chip is lethal when its damage reaches the entering HP.
///
/// A Full heal chip after a triggered window starts from the cap as usual; a
/// no-Full-heal chip carries on from the 1 HP.
pub fn fold_damage_by_time(
    hits: &[BossAbilityInstance],
    damage_by_instance: &HashMap<String, PlayerResults>,
    roster: &Roster,
    death_triggers: &[DeathTriggerWindow],
) -> (DamageByTime, Vec<(String, f64)>) {
    let hits = flat_hits(hits);
    let hits: &[BossAbilityInstance] = &hits;
    // Preserve input order within each time bucket -- the engine processes
    // simultaneous hits in input order (stable sort), so the bucket's last entry
    // carries the post-all-hits shield state. Pass the hits in `ordered_hits`
    // order so a tank buster sorted first by the walk is first here as well. The buckets keep the instances
    // themselves so the fold can OR-merge their no_full_heal flags.
    let mut bucket_index: HashMap<u64, usize> = HashMap::new();
    let mut buckets: Vec<(f64, Vec<&BossAbilityInstance>)> = Vec::new();
    for h in hits {
        match bucket_index.get(&time_key(h.effect_time)) {
            Some(&i) => buckets[i].1.push(h),
            None => {
                bucket_index.insert(time_key(h.effect_time), buckets.len());
                buckets.push((h.effect_time, vec![h]));
            }
        }
    }

    let mut out = DamageByTime::default();
    for (t, insts) in &buckets {
        let mut aggregated: PlayerResults = [None; 8];
        for (i, slot) in aggregated.iter_mut().enumerate() {
            let mut damage_sum = 0.0;
            let mut shields_after = 0.0;
            let mut cap = 0.0;
            let mut any = false;
            for h in insts {
                let Some(r) = damage_by_instance.get(&h.id).and_then(|v| v[i]) else {
                    continue;
                };
                damage_sum += r.damage_taken_to_hp;
                shields_after = r.active_shields_after;
                cap = r.max_hp;
                any = true;
            }
            if !any {
                continue;
            }
            // hp_before/hp_after are provisional here (full-heal values); the carry
            // fold below overwrites them for flagged chips.
            *slot = Some(PerPlayerHitResult {
                damage_taken_to_hp: damage_sum,
                hp_after: (cap - damage_sum).max(0.0),
                hp_before: cap,
                active_shields_after: shields_after,
                max_hp: cap,
                lethal: damage_sum >= cap,
            });
        }
        out.push(*t, aggregated);
    }

    // Carried HP fold. Walk buckets ascending (the entries above are
    // insertion-ordered, not time-ordered). `prev_exit`/`has_prev` track each
    // player's last chip independently -- a player's first chip has no
    // predecessor, so its flag is inert and it always enters at the cap.
    let mut sorted_idx: Vec<usize> = (0..out.entries.len()).collect();
    sorted_idx.sort_by(|&a, &b| cmp_f64(out.entries[a].0, out.entries[b].0));
    let mut prev_exit = [0.0_f64; 8];
    let mut has_prev = [false; 8];
    // Death triggers: which windows have triggered, and per slot the last
    // second of the triggered window that is running.
    let mut triggered = vec![false; death_triggers.len()];
    let mut undying_until = [f64::NEG_INFINITY; 8];
    let mut triggered_at: Vec<(String, f64)> = Vec::new();
    for ei in sorted_idx {
        let t = out.entries[ei].0;
        let insts_at_t: &[&BossAbilityInstance] = bucket_index
            .get(&time_key(t))
            .map(|&bi| buckets[bi].1.as_slice())
            .unwrap_or(&[]);
        for i in 0..8 {
            let Some(r) = out.entries[ei].1[i].as_mut() else {
                continue;
            };
            let cap = r.max_hp;
            let slot_id = roster.get(i).map(|s| s.id.as_str()).unwrap_or("");
            let no_full_heal = has_prev[i]
                && insts_at_t
                    .iter()
                    .any(|inst| inst.no_full_heal_slot_ids.iter().any(|s| s == slot_id));
            // Clamp the carry to the current cap -- a max-HP buff falling off
            // shrinks it; a buff coming up grants no free HP.
            let enter_hp = if no_full_heal {
                prev_exit[i].min(cap)
            } else {
                cap
            };
            let damage = r.damage_taken_to_hp;
            let mut lethal = damage >= enter_hp;
            let mut exit_hp = (enter_hp - damage).max(0.0);
            if t <= undying_until[i] {
                lethal = false;
                exit_hp = exit_hp.max(1.0);
            } else if lethal {
                let open = death_triggers.iter().enumerate().find(|(wi, w)| {
                    w.slot_index == i
                        && !triggered[*wi]
                        && w.start <= t
                        && (t < w.end || (w.end_inclusive && t == w.end))
                });
                if let Some((wi, w)) = open {
                    triggered[wi] = true;
                    triggered_at.push((w.instance_id.clone(), t));
                    undying_until[i] = t + w.seconds;
                    lethal = false;
                    exit_hp = 1.0;
                }
            }
            r.hp_before = enter_hp;
            r.hp_after = exit_hp;
            r.lethal = lethal;
            prev_exit[i] = exit_hp;
            has_prev[i] = true;
        }
    }
    (out, triggered_at)
}

#[cfg(test)]
#[path = "damage_tests/mod.rs"]
mod tests;
