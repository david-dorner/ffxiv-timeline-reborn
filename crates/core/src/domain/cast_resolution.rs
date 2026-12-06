//! Cast resolution: what each cast becomes once the caster's other casts are
//! taken into account. Per slot, in time order, every cast gets its active
//! window (shortened by an early end, a follow-up or the cast that used it up,
//! lengthened by an extension), its form with that form's recast, the primes it
//! used, and a verdict when it cannot be cast at all (locked out, or a gated
//! child outside its parent's window).
//!
//! Every relation here is between casts of the same slot. Pure and
//! library-agnostic: the mit-type lookup is injected and no boss hit is read.

use std::collections::{HashMap, HashSet};

use super::damage::MitTypeLookup;
use super::placement::{child_zone, ParentWindow};
use super::types::{
    instance_active_duration_seconds, FirstDraw, FormRule, MitigationInstance, MitigationType,
    PrimeEffect, Roster,
};

/// Why a resolved window ends where it does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowEndCause {
    /// The type's own length (held abilities: the instance's held length).
    #[default]
    Natural,
    /// The instance's early end.
    Override,
    /// A follow-up child was cast.
    FollowUp,
    /// A prime was used by a later cast.
    Consumed,
    /// A trigger cast moved the end.
    Extended,
}

/// Why a cast cannot be made where it sits. A cast with a verdict opens no
/// window and affects no other cast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CastBlock {
    /// A type in the cast's `locked_out_by` is active; the id of that instance.
    LockedOut(String),
    /// A gated child whose `parent_instance_id` names no instance of the gating
    /// type on the same slot.
    NoParent,
    /// A gated child whose parent cannot be cast itself.
    ParentBlocked(String),
    /// A gated child outside its parent's zone; the id of the parent.
    OutsideParentWindow(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCast {
    /// 0 = the entry itself; `i + 1` = the type's `forms[i]`.
    pub form: usize,
    /// Recast of the resolved form.
    pub recast_seconds: f64,
    /// A prime forces a critical heal, or the instance declares one.
    pub crit: bool,
    /// Product of the healing factors of the primes this cast used; 1.0 without.
    pub heal_factor_from_prime: f64,
    /// A prime turns this cast's barrier into healing.
    pub no_barrier: bool,
    /// A prime waives this cast's resource cost.
    pub free_cost: bool,
    /// Instance ids of the primes this cast used.
    pub primed_by: Vec<String>,
    /// For a prime: the instance that used it and when.
    pub consumed_by: Option<(String, f64)>,
    /// The follow-up child that ended this window.
    pub ended_by_follow_up: Option<String>,
    /// `Some` when the cast cannot be made; see [`CastBlock`].
    pub blocked: Option<CastBlock>,
    /// End of the active window, before anything hits do to it. A blocked
    /// cast keeps the end it would have had on its own.
    pub window_end: f64,
    /// Whether `window_end` itself still belongs to the window: natural and
    /// extended ends do, cut ends do not.
    pub window_end_inclusive: bool,
    pub window_end_cause: WindowEndCause,
    /// Time of the trigger cast that extended the window.
    pub extended_at: Option<f64>,
    /// The window end with every follow-up child left out: the natural or
    /// extended end, capped by the early end. Bounds where a follow-up may sit.
    pub end_without_follow_up: f64,
    pub end_without_follow_up_inclusive: bool,
}

impl ResolvedCast {
    /// Whether the active window covers `t`, for a cast that started at `start`.
    pub fn is_open_at(&self, start: f64, t: f64) -> bool {
        self.blocked.is_none() && covers(start, self.window_end, self.window_end_inclusive, t)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CastResolution {
    /// One entry per resolved instance. Instances that were left out of the
    /// resolution (unknown type, excluded by the caller) have none.
    pub by_instance: HashMap<String, ResolvedCast>,
}

impl CastResolution {
    pub fn get(&self, instance_id: &str) -> Option<&ResolvedCast> {
        self.by_instance.get(instance_id)
    }

    /// Whether the instance was resolved and cannot be cast where it sits.
    pub fn is_blocked(&self, instance_id: &str) -> bool {
        self.by_instance
            .get(instance_id)
            .is_some_and(|r| r.blocked.is_some())
    }
}

/// The form a resolved cast took: `None` for the entry itself.
pub fn resolved_form<'t>(
    ty: &'t MitigationType,
    resolved: Option<&ResolvedCast>,
) -> Option<&'t super::types::MitForm> {
    let form = resolved?.form;
    form.checked_sub(1).and_then(|i| ty.forms.get(i))
}

fn covers(start: f64, end: f64, end_inclusive: bool, t: f64) -> bool {
    start <= t && if end_inclusive { t <= end } else { t < end }
}

/// A cast being swept: its instance, type and the result so far.
struct Swept<'a> {
    inst: &'a MitigationInstance,
    ty: &'a MitigationType,
    out: ResolvedCast,
    /// Natural or extended end, ignoring every cut.
    uncut_end: f64,
    /// Absolute time of the instance's early end, when it has a usable one.
    cap: Option<f64>,
    extended: bool,
}

impl Swept<'_> {
    fn is_open_at(&self, t: f64) -> bool {
        self.out.is_open_at(self.inst.effect_time, t)
    }

    /// The early end, when it comes before the natural or extended end.
    fn effective_cap(&self) -> Option<f64> {
        self.cap.filter(|cap| *cap < self.uncut_end)
    }

    /// Set the window to its natural or extended end, capped by the early end.
    fn settle_uncut_end(&mut self) {
        let (end, inclusive, cause) = match self.effective_cap() {
            Some(cap) => (cap, false, WindowEndCause::Override),
            None if self.extended => (self.uncut_end, true, WindowEndCause::Extended),
            None => (self.uncut_end, true, WindowEndCause::Natural),
        };
        self.out.window_end = end;
        self.out.window_end_inclusive = inclusive;
        self.out.window_end_cause = cause;
        self.out.end_without_follow_up = end;
        self.out.end_without_follow_up_inclusive = inclusive;
    }

    fn cut(&mut self, t: f64, cause: WindowEndCause) {
        self.out.window_end = t;
        self.out.window_end_inclusive = false;
        self.out.window_end_cause = cause;
    }
}

/// Whether a gated child at `t` lies in its parent's zone, given the parent's
/// window as the sweep holds it when it reaches the child.
fn child_in_zone(child: &MitigationType, parent: &Swept<'_>, t: f64) -> bool {
    let window = ParentWindow {
        end: parent.out.window_end,
        end_inclusive: parent.out.window_end_inclusive,
        early_end: parent.effective_cap(),
    };
    child_zone(parent.inst, parent.ty, child, &window).contains(t)
}

/// Resolve every cast in `mits` except those in `excluded` (instances already
/// known to contribute nothing; they are treated as absent). Casts whose type
/// the lookup does not know are skipped as well.
pub fn resolve_casts(
    mits: &[MitigationInstance],
    lookup_mit_type: MitTypeLookup<'_>,
    roster: &Roster,
    excluded: &HashSet<String>,
) -> CastResolution {
    let mut casts: Vec<Swept<'_>> = Vec::with_capacity(mits.len());
    for inst in mits {
        if excluded.contains(&inst.id) {
            continue;
        }
        let Some(ty) = lookup_mit_type(&inst.type_id) else {
            continue;
        };
        let start = inst.effect_time;
        let mut cast = Swept {
            inst,
            ty,
            out: ResolvedCast {
                form: 0,
                recast_seconds: ty.cooldown_seconds,
                crit: inst.crit,
                heal_factor_from_prime: 1.0,
                no_barrier: false,
                free_cost: false,
                primed_by: Vec::new(),
                consumed_by: None,
                ended_by_follow_up: None,
                blocked: None,
                window_end: start,
                window_end_inclusive: true,
                window_end_cause: WindowEndCause::Natural,
                extended_at: None,
                end_without_follow_up: start,
                end_without_follow_up_inclusive: true,
            },
            uncut_end: start + instance_active_duration_seconds(ty, Some(inst)),
            cap: inst
                .end_after_seconds
                .filter(|s| s.is_finite() && *s > 0.0)
                .map(|s| start + s),
            extended: false,
        };
        cast.settle_uncut_end();
        casts.push(cast);
    }

    // Slot by slot, each slot's casts in time order. At the same time a cast that
    // primes comes first, so it still reaches a cast of the same second; the stable
    // sort keeps file order otherwise.
    let mut order: Vec<usize> = (0..casts.len()).collect();
    order.sort_by(|&a, &b| {
        let (ca, cb) = (&casts[a], &casts[b]);
        ca.inst
            .player_slot_id
            .cmp(&cb.inst.player_slot_id)
            .then(ca.inst.effect_time.total_cmp(&cb.inst.effect_time))
            .then(ca.ty.primes.is_empty().cmp(&cb.ty.primes.is_empty()))
    });
    let index_by_id: HashMap<&str, usize> = casts
        .iter()
        .enumerate()
        .map(|(i, c)| (c.inst.id.as_str(), i))
        .collect();

    let mut slot: &str = "";
    // Casts of the current slot that were swept, are not blocked and whose
    // window has not closed yet.
    let mut open: Vec<usize> = Vec::new();
    // Per type id: how many unblocked casts of it the current slot has made.
    let mut cast_counts: HashMap<&str, usize> = HashMap::new();
    let mut alternate_start = 0;

    for &i in &order {
        let (inst, ty) = (casts[i].inst, casts[i].ty);
        let t = inst.effect_time;
        if inst.player_slot_id != slot {
            slot = inst.player_slot_id.as_str();
            open.clear();
            cast_counts.clear();
            alternate_start = roster
                .iter()
                .find(|s| s.id == slot)
                .is_some_and(|s| s.first_draw == Some(FirstDraw::Umbral))
                as usize;
        }
        open.retain(|&w| casts[w].is_open_at(t));

        // A gated child needs its own parent, castable, and must lie in its zone.
        // The zone starts after the parent, so a parent that qualifies was swept before.
        let mut parent: Option<usize> = None;
        if let Some(gating_type) = ty.gated_by.as_deref() {
            let named = inst
                .parent_instance_id
                .as_deref()
                .and_then(|id| index_by_id.get(id).copied())
                .filter(|&p| {
                    casts[p].inst.type_id == gating_type
                        && casts[p].inst.player_slot_id == inst.player_slot_id
                });
            let block = match named {
                None => Some(CastBlock::NoParent),
                Some(p) if casts[p].out.blocked.is_some() => {
                    Some(CastBlock::ParentBlocked(casts[p].inst.id.clone()))
                }
                Some(p) if !child_in_zone(ty, &casts[p], t) => {
                    Some(CastBlock::OutsideParentWindow(casts[p].inst.id.clone()))
                }
                Some(p) => {
                    parent = Some(p);
                    None
                }
            };
            if block.is_some() {
                casts[i].out.blocked = block;
                continue;
            }
        }

        if let Some(&blocker) = open
            .iter()
            .find(|&&w| ty.locked_out_by.contains(&casts[w].inst.type_id))
        {
            casts[i].out.blocked = Some(CastBlock::LockedOut(casts[blocker].inst.id.clone()));
            continue;
        }

        // Form: the first rule that matches.
        let nth = cast_counts.entry(ty.id.as_str()).or_insert(0);
        let form = ty
            .forms
            .iter()
            .position(|f| match &f.when {
                FormRule::WhileActive(type_id) => {
                    open.iter().any(|&w| &casts[w].inst.type_id == type_id)
                }
                FormRule::Alternate => (*nth + alternate_start) % 2 == 1,
            })
            .map_or(0, |p| p + 1);
        *nth += 1;
        casts[i].out.form = form;
        if let Some(recast) = form
            .checked_sub(1)
            .and_then(|f| ty.forms[f].cooldown_seconds)
        {
            casts[i].out.recast_seconds = recast;
        }

        // Primes: every pending one that lists this cast is used up by it.
        for &w in &open {
            let source = &casts[w];
            let effects: Vec<PrimeEffect> = source
                .ty
                .primes
                .iter()
                .filter(|p| p.targets.contains(&ty.id) && !(p.base_form_only && form != 0))
                .map(|p| p.effect)
                .collect();
            if effects.is_empty() {
                continue;
            }
            let source_id = source.inst.id.clone();
            casts[w].cut(t, WindowEndCause::Consumed);
            casts[w].out.consumed_by = Some((inst.id.clone(), t));
            let out = &mut casts[i].out;
            out.primed_by.push(source_id);
            for effect in effects {
                match effect {
                    PrimeEffect::ForceCrit => out.crit = true,
                    PrimeEffect::HealPct(pct) => out.heal_factor_from_prime *= 1.0 + pct / 100.0,
                    PrimeEffect::NoBarrier => out.no_barrier = true,
                    PrimeEffect::FreeCost => out.free_cost = true,
                }
            }
        }

        // A follow-up ends its parent's window here.
        if let Some(p) = parent.filter(|_| ty.ends_parent) {
            casts[p].cut(t, WindowEndCause::FollowUp);
            casts[p].out.ended_by_follow_up = Some(inst.id.clone());
        }

        // The first trigger cast inside a window moves that window's end.
        for &w in &open {
            let window = &mut casts[w];
            if window.extended || !window.is_open_at(t) {
                continue;
            }
            let window_type = window.ty;
            let Some(extension) = window_type
                .extended_by
                .as_ref()
                .filter(|e| e.triggers.contains(&ty.id))
            else {
                continue;
            };
            window.extended = true;
            window.uncut_end = t + extension.seconds;
            window.out.extended_at = Some(t);
            window.settle_uncut_end();
        }

        open.push(i);
    }

    CastResolution {
        by_instance: casts
            .into_iter()
            .map(|c| (c.inst.id.clone(), c.out))
            .collect(),
    }
}

#[cfg(test)]
#[path = "cast_resolution_tests.rs"]
mod tests;
