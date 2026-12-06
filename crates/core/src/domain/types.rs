//! Domain types for the FFXIV Raid Timeline app.
//!
//! Pure types and tiny derivations -- no UI, no I/O. The serde representation of
//! every timeline-file type is byte-compatible with files written by earlier
//! versions of the app (field names are snake_case; string unions serialize to
//! fixed strings).

use super::barrier_size::tank_potency_hp;
use crate::logic::number_format::to_locale_string;
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

// ─── Numeric helper ─────────────────────────────────────────────────────────

/// Rounds half toward +infinity
/// (`round_half_up(-2.5) == -2.0`, `round_half_up(2.5) == 3.0`). Rust's `f64::round`
/// rounds half away from zero, which differs for negative halves.
///
/// Computed from the fractional part rather than `floor(x + 0.5)`: that sum is
/// inexact for `0.49999999999999994` (-> 1) and for odd integers above 2^52.
pub fn round_half_up(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

// ─── String-union enums ─────────────────────────────────────────────────────

/// Declares a fieldless enum that serializes to / parses from fixed strings and
/// carries an `ALL` list (in declaration order) plus `as_str`.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $( $(#[$vmeta:meta])* $var:ident = $s:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        $vis enum $name {
            $( $(#[$vmeta])* #[serde(rename = $s)] $var ),+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [$name] = &[ $( $name::$var ),+ ];

            /// The exact string used in the JSON files.
            pub const fn as_str(self) -> &'static str {
                match self { $( $name::$var => $s ),+ }
            }

            /// Inverse of [`Self::as_str`]; `None` for an unknown string.
            pub fn parse(s: &str) -> Option<$name> {
                match s { $( $s => Some($name::$var), )+ _ => None }
            }
        }
    };
}

string_enum! {
    pub enum DamageType {
        Magical = "magical",
        Physical = "physical",
        Unaspected = "unaspected",
    }
}

string_enum! {
    pub enum TargetPattern {
        Raidwide = "raidwide",
        Targeted = "targeted",
        Stack = "stack",
    }
}

string_enum! {
    /// Whom a mitigation reaches. `Self_` / `None_` carry a trailing underscore
    /// because `Self` is a Rust keyword and bare `None` would shadow `Option::None`
    /// under a glob import; they serialize as `"self"` / `"none"`.
    pub enum MitAffects {
        Self_ = "self",
        Target = "target",
        Party = "party",
        BossDebuff = "boss_debuff",
        /// Picker offers all 8 slots including the caster (DRK TBN).
        TargetOrSelf = "target_or_self",
        /// Planner anchor with no recipient (utility entries only).
        None_ = "none",
    }
}

string_enum! {
    /// UI discriminator. The math for an invuln is the same as 100% all-types
    /// mit; the flag exists so the timeline can render invulns distinctly.
    /// `Utility` entries are planner anchors with no % mit and no barrier.
    pub enum Mechanic {
        Mit = "mit",
        Invuln = "invuln",
        Utility = "utility",
    }
}

string_enum! {
    pub enum CoverageOverrideMode {
        ForceInclude = "force_include",
        ForceExclude = "force_exclude",
    }
}

string_enum! {
    pub enum Role {
        Tank = "tank",
        Healer = "healer",
        Melee = "melee",
        Ranged = "ranged",
        Caster = "caster",
        Unset = "unset",
    }
}

string_enum! {
    pub enum BarrierKind {
        /// Value is a percent of the basis slot's max HP.
        MaxHpPct = "max_hp_pct",
        /// Value is a cure potency, scaled by the caster's Mind.
        Potency = "potency",
    }
}

string_enum! {
    /// Whose max HP a max-HP barrier is a percent of.
    pub enum BarrierBasis {
        Recipient = "recipient",
        Caster = "caster",
    }
}

string_enum! {
    /// Which side of a healing modifier the entry's owner is on.
    pub enum HealDirection {
        /// The caster's own healing and shields.
        Given = "given",
        /// Healing and shields received by whoever the entry reaches.
        Received = "received",
    }
}

string_enum! {
    /// The non-default first draw of an Astrologian slot: Umbral Draw comes first
    /// and the Astral cards are held from the start of the timeline.
    pub enum FirstDraw {
        Umbral = "umbral",
    }
}

string_enum! {
    /// One of the 21 supported jobs, in role order.
    #[allow(clippy::upper_case_acronyms)] // job codes are the domain vocabulary (PLD, WAR, ...)
    pub enum Job {
        // Tanks
        PLD = "PLD",
        WAR = "WAR",
        DRK = "DRK",
        GNB = "GNB",
        // Healers
        WHM = "WHM",
        SCH = "SCH",
        AST = "AST",
        SGE = "SGE",
        // Melee DPS
        MNK = "MNK",
        DRG = "DRG",
        NIN = "NIN",
        SAM = "SAM",
        RPR = "RPR",
        VPR = "VPR",
        // Physical Ranged DPS
        BRD = "BRD",
        MCH = "MCH",
        DNC = "DNC",
        // Casters
        BLM = "BLM",
        SMN = "SMN",
        RDM = "RDM",
        PCT = "PCT",
    }
}

/// Every [`Job`] in role order, as a fixed-size array (same list as `Job::ALL`).
pub const ALL_JOBS: [Job; 21] = [
    Job::PLD,
    Job::WAR,
    Job::DRK,
    Job::GNB,
    Job::WHM,
    Job::SCH,
    Job::AST,
    Job::SGE,
    Job::MNK,
    Job::DRG,
    Job::NIN,
    Job::SAM,
    Job::RPR,
    Job::VPR,
    Job::BRD,
    Job::MCH,
    Job::DNC,
    Job::BLM,
    Job::SMN,
    Job::RDM,
    Job::PCT,
];

impl Job {
    /// The functional role this job belongs to (never `Role::Unset`).
    pub const fn role(self) -> Role {
        match self {
            Job::PLD | Job::WAR | Job::DRK | Job::GNB => Role::Tank,
            Job::WHM | Job::SCH | Job::AST | Job::SGE => Role::Healer,
            Job::MNK | Job::DRG | Job::NIN | Job::SAM | Job::RPR | Job::VPR => Role::Melee,
            Job::BRD | Job::MCH | Job::DNC => Role::Ranged,
            Job::BLM | Job::SMN | Job::RDM | Job::PCT => Role::Caster,
        }
    }
}

/// A slot's job, or the `"unset"` sentinel. Serializes as a bare string: the job
/// code (`"PLD"`) or `"unset"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobOrUnset {
    Unset,
    Job(Job),
}

impl JobOrUnset {
    pub const fn as_str(self) -> &'static str {
        match self {
            JobOrUnset::Unset => "unset",
            JobOrUnset::Job(j) => j.as_str(),
        }
    }

    /// `"unset"` or a job code; `None` for anything else.
    pub fn parse(s: &str) -> Option<JobOrUnset> {
        if s == "unset" {
            Some(JobOrUnset::Unset)
        } else {
            Job::parse(s).map(JobOrUnset::Job)
        }
    }

    /// The concrete job, or `None` for `unset`.
    pub const fn job(self) -> Option<Job> {
        match self {
            JobOrUnset::Unset => None,
            JobOrUnset::Job(j) => Some(j),
        }
    }
}

impl From<Job> for JobOrUnset {
    fn from(j: Job) -> Self {
        JobOrUnset::Job(j)
    }
}

impl Serialize for JobOrUnset {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for JobOrUnset {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        JobOrUnset::parse(&s).ok_or_else(|| {
            de::Error::custom(format!(
                "unknown job \"{s}\" (expected a job code or \"unset\")"
            ))
        })
    }
}

// ─── Per-damage-type percentages ────────────────────────────────────────────

/// Percentages keyed by damage type or the `all` shorthand. Per-type entries
/// override the `all` shorthand. Absent keys are `None`; the JSON only carries present keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MitPerType {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magical: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unaspected: Option<f64>,
}

impl MitPerType {
    /// The empty map `{}` (no % mit; relies on barrier or utility).
    pub const NONE: MitPerType = MitPerType {
        all: None,
        magical: None,
        physical: None,
        unaspected: None,
    };

    /// `{ all: v }`.
    pub const fn with_all(v: f64) -> MitPerType {
        MitPerType {
            all: Some(v),
            ..MitPerType::NONE
        }
    }

    /// The value stored for one damage type (does NOT fall back to `all`).
    pub const fn get(&self, dt: DamageType) -> Option<f64> {
        match dt {
            DamageType::Magical => self.magical,
            DamageType::Physical => self.physical,
            DamageType::Unaspected => self.unaspected,
        }
    }

    /// The per-type value if set, else `all`, else 0 -- the percentage that applies to `dt`.
    pub fn percent_for(&self, dt: DamageType) -> f64 {
        self.get(dt).or(self.all).unwrap_or(0.0)
    }

    /// True when no key is set (`{}`).
    pub const fn is_empty(&self) -> bool {
        self.all.is_none()
            && self.magical.is_none()
            && self.physical.is_none()
            && self.unaspected.is_none()
    }

    /// True when any key is set to a non-zero value.
    pub fn has_nonzero_magnitude(&self) -> bool {
        [self.all, self.magical, self.physical, self.unaspected]
            .into_iter()
            .flatten()
            .any(|v| v != 0.0)
    }
}

// ─── Boss abilities ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BossAbilityType {
    pub id: String,
    pub name: String,
    /// default 0
    pub base_damage: f64,
    /// default `Magical`
    pub damage_type: DamageType,
    /// default `Raidwide`
    pub target_pattern: TargetPattern,
    /// Whether the boss is targetable during this ability. When false, every mit
    /// with `affects: boss_debuff` is excluded from the per-hit % mit walk -- the
    /// debuff can't land on an untargetable boss. Defaults to true on new types.
    /// A single placement can differ via [`BossInstanceOverrides::boss_targetable`].
    pub boss_targetable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Present => the ability is a tank buster (see [`TankBuster`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tank_buster: Option<TankBuster>,
    /// Short name shown in place of (or next to) the official one. Not unique.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Hits one placement of a regular (non tank buster) ability adds. A tank buster
    /// keeps its hit series in [`TankBuster`] instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_hit: Option<MultiHit>,
}

/// A placement that is several hits in a row: `hits` hits, `hit_spacing_sec` apart.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MultiHit {
    /// Hits one placement adds, `1..=MAX_TANK_BUSTER_HITS`.
    pub hits: u8,
    /// Whole seconds between two hits of one placement.
    pub hit_spacing_sec: f64,
}

impl MultiHit {
    /// `hits` and `hit_spacing_sec` pulled into their allowed ranges.
    pub fn clamped(self) -> MultiHit {
        let (hits, hit_spacing_sec) = clamp_hit_series(self.hits, self.hit_spacing_sec);
        MultiHit {
            hits,
            hit_spacing_sec,
        }
    }
}

/// Pulls a hit count and spacing into the ranges every hit series shares.
fn clamp_hit_series(hits: u8, hit_spacing_sec: f64) -> (u8, f64) {
    let spacing = if hit_spacing_sec.is_finite() {
        hit_spacing_sec
            .round()
            .clamp(MIN_HIT_SPACING_SEC, MAX_HIT_SPACING_SEC)
    } else {
        DEFAULT_HIT_SPACING_SEC
    };
    (hits.clamp(1, MAX_TANK_BUSTER_HITS), spacing)
}

/// What marks a boss ability as a tank buster: it lands on tanks only, and a
/// placement may be several hits in a row.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TankBuster {
    /// `true`: every tank in the roster is hit and nothing is picked. `false`:
    /// each placement picks its tank(s) from the roster's tanks.
    pub all_tanks: bool,
    /// Hits one placement adds, `1..=MAX_TANK_BUSTER_HITS`.
    pub hits: u8,
    /// Whole seconds between two hits of one placement.
    pub hit_spacing_sec: f64,
}

impl TankBuster {
    /// One hit per placement, both tanks, the default spacing.
    pub const DEFAULT: TankBuster = TankBuster {
        all_tanks: true,
        hits: 1,
        hit_spacing_sec: DEFAULT_HIT_SPACING_SEC,
    };

    /// `hits` and `hit_spacing_sec` pulled into their allowed ranges.
    pub fn clamped(self) -> TankBuster {
        let (hits, hit_spacing_sec) = clamp_hit_series(self.hits, self.hit_spacing_sec);
        TankBuster {
            all_tanks: self.all_tanks,
            hits,
            hit_spacing_sec,
        }
    }
}

/// Most hits one tank-buster placement may add.
pub const MAX_TANK_BUSTER_HITS: u8 = 8;
/// Allowed range of the spacing between the hits of one placement, in seconds.
pub const MIN_HIT_SPACING_SEC: f64 = 1.0;
pub const MAX_HIT_SPACING_SEC: f64 = 60.0;
pub const DEFAULT_HIT_SPACING_SEC: f64 = 2.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObservedDamageEntry {
    /// e.g. "Lindwurm Savage Wipe 10"
    pub source_label: String,
    /// ISO-8601
    pub imported_at: String,
    /// length 8; index = player_slot index in roster
    pub damage_per_player: Vec<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BossAbilityInstance {
    pub id: String,
    /// FK -> `BossAbilityType.id`
    pub type_id: String,
    /// seconds from pull
    pub effect_time: f64,
    /// User-picked targets for `targeted`/`stack` instances; empty for
    /// `raidwide`. Always present (defaults to `[]`).
    pub target_slot_ids: Vec<String>,
    /// Slots NOT topped to full HP before this hit -- the negative sense of the
    /// Full heal flag. A slot listed here enters this chip at its Carried HP (the
    /// previous chip's exit HP) instead of resetting to max. Empty (the default)
    /// = everyone full-healed. Entries need not reference live roster slots -- a
    /// stale id is inert (it never matches a slot).
    pub no_full_heal_slot_ids: Vec<String>,
    pub observed_damage: Vec<ObservedDamageEntry>,
    /// Per-placement differences from the type; empty = the type's own values.
    #[serde(default, skip_serializing_if = "BossInstanceOverrides::is_empty")]
    pub overrides: BossInstanceOverrides,
    /// Short name of this placement, shown instead of the ability's name or alias.
    /// On a multi-hit placement it names every hit that has no label of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Present => one placement of several hits (see [`HitSeries`]). The fields above
    /// apply to every hit, except `no_full_heal_slot_ids`, which each hit keeps itself
    /// (the placement's own list stays empty), and `target_slot_ids`, which a hit may
    /// replace with its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<HitSeries>,
}

/// The hits of a multi-hit placement, the first one included. Hit `i` lands
/// `offset_sec` (or `i * hit_spacing_sec`) after the placement's effect time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitSeries {
    /// Whole seconds between two hits that have no offset of their own.
    pub hit_spacing_sec: f64,
    /// `2..=MAX_TANK_BUSTER_HITS` hits in order. The first hit's id is the
    /// placement's own id and it never has an offset.
    pub hits: Vec<SeriesHit>,
}

/// One hit of a [`HitSeries`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SeriesHit {
    /// Id of the hit: what damage results, coverage overrides and conflicts refer to.
    pub id: String,
    /// Seconds after the placement's effect time; `None` = index x spacing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_sec: Option<f64>,
    /// Short name of this hit; `None` = the placement's label, alias or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Values this hit takes instead of the placement's (which win over the type's).
    #[serde(default, skip_serializing_if = "BossInstanceOverrides::is_empty")]
    pub overrides: BossInstanceOverrides,
    /// Slots not topped to full HP before this hit (see
    /// [`BossAbilityInstance::no_full_heal_slot_ids`]).
    pub no_full_heal_slot_ids: Vec<String>,
    /// Slots this hit lands on instead of the placement's `target_slot_ids`;
    /// `None` = the placement's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_slot_ids: Option<Vec<String>>,
}

/// Values one placement takes instead of its type's. `None` = follow the type.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BossInstanceOverrides {
    pub base_damage: Option<f64>,
    pub damage_type: Option<DamageType>,
    pub target_pattern: Option<TargetPattern>,
    pub boss_targetable: Option<bool>,
    /// Hits every tank; only meaningful on a tank buster.
    pub all_tanks: Option<bool>,
}

impl BossInstanceOverrides {
    /// True when no field is overridden.
    pub const fn is_empty(&self) -> bool {
        self.base_damage.is_none()
            && self.damage_type.is_none()
            && self.target_pattern.is_none()
            && self.boss_targetable.is_none()
            && self.all_tanks.is_none()
    }
}

// ─── Mitigations ────────────────────────────────────────────────────────────

/// The status a barrier pool carries on its recipient. Applying, replacing,
/// rejecting and draining pools are decided from these values alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarrierStatus {
    /// Identity of the status, e.g. "galvanize".
    pub key: String,
    /// Display name, e.g. "Galvanize".
    pub name: String,
    /// Drain order: a lower priority absorbs damage first.
    pub priority: u8,
    /// Statuses that share a slot never coexist on one recipient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// Inside a slot: a higher dominance replaces a lower one whatever the sizes.
    pub dominance: u8,
}

/// A shield that is applied again each time it breaks while the type's active
/// window runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarrierRenewals {
    /// How many times the shield comes back after the first one.
    pub count: u8,
}

/// What a critical cast adds to a barrier.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CritRule {
    /// A second pool of the same size with this status, on a single-target cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_status: Option<BarrierStatus>,
}

/// A barrier sized by the time since the parent's cast: every `every_seconds`
/// moves one step along `values`, stopping at the last.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElapsedScale {
    pub every_seconds: f64,
    /// One barrier value per step; `values[0]` equals the barrier's `value`.
    pub values: Vec<f64>,
}

/// A shield/barrier attached to a mitigation type. Sized at the moment of
/// application (a percent of a slot's max HP, or cure potency scaled by the
/// caster's Mind); the resulting HP-equivalent pool absorbs post-% damage until
/// it expires or is fully consumed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Barrier {
    pub kind: BarrierKind,
    /// Percent (`MaxHpPct`) or potency (`Potency`).
    pub value: f64,
    /// `MaxHpPct` only: whose max HP the percent is taken from.
    pub basis: BarrierBasis,
    /// Pool lifetime when it differs from the instance's active duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<f64>,
    /// The status the pool carries. Absent = a status named after the type's
    /// non-stacking group (else its id), drained last, with no slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<BarrierStatus>,
    /// Present => the shield is applied again when it breaks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewals: Option<BarrierRenewals>,
    /// What a critical cast adds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crit: Option<CritRule>,
    /// Present => the size depends on the time since the parent's cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_scale: Option<ElapsedScale>,
    /// `MaxHpPct` of a tank only: the cure potency the shield stands in for. With a
    /// Strength on the caster's slot the pool is sized from it; without one, `value`
    /// percent of max HP stands in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tank_potency: Option<f64>,
}

impl Barrier {
    /// A percent-of-max-HP barrier on the recipient.
    pub fn max_hp_pct(value: f64) -> Barrier {
        Barrier {
            kind: BarrierKind::MaxHpPct,
            value,
            basis: BarrierBasis::Recipient,
            duration_seconds: None,
            status: None,
            renewals: None,
            crit: None,
            elapsed_scale: None,
            tank_potency: None,
        }
    }

    /// A cure-potency barrier (the basis is unused).
    pub fn potency(value: f64) -> Barrier {
        Barrier {
            kind: BarrierKind::Potency,
            ..Barrier::max_hp_pct(value)
        }
    }

    /// Takes the percent from the caster's max HP instead of the recipient's.
    pub fn from_caster(self) -> Barrier {
        Barrier {
            basis: BarrierBasis::Caster,
            ..self
        }
    }

    /// The pool lasts `seconds` regardless of the instance's active duration.
    pub fn lasting(self, seconds: f64) -> Barrier {
        Barrier {
            duration_seconds: Some(seconds),
            ..self
        }
    }

    /// The pool carries `status`.
    pub fn with_status(self, status: BarrierStatus) -> Barrier {
        Barrier {
            status: Some(status),
            ..self
        }
    }

    /// The shield comes back `count` times after it breaks.
    pub fn renewing(self, count: u8) -> Barrier {
        Barrier {
            renewals: Some(BarrierRenewals { count }),
            ..self
        }
    }

    /// A critical cast enlarges the pool and, with `extra_status`, adds a second one.
    pub fn with_crit(self, extra_status: Option<BarrierStatus>) -> Barrier {
        Barrier {
            crit: Some(CritRule { extra_status }),
            ..self
        }
    }

    /// With a Strength on the caster's slot the pool is `potency` x Strength x 0.0085
    /// instead of `value` percent of max HP.
    pub fn with_tank_potency(self, potency: f64) -> Barrier {
        Barrier {
            tank_potency: Some(potency),
            ..self
        }
    }

    /// Sized by the time since the parent's cast; `value` becomes `values[0]`.
    pub fn scaled_by_elapsed(self, every_seconds: f64, values: &[f64]) -> Barrier {
        Barrier {
            value: values.first().copied().unwrap_or(self.value),
            elapsed_scale: Some(ElapsedScale {
                every_seconds,
                values: values.to_vec(),
            }),
            ..self
        }
    }
}

/// A multiplier an entry puts on potency barriers while it is active.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HealModifier {
    pub direction: HealDirection,
    /// Percentage points: 15 means x1.15.
    pub pct: f64,
    /// Applies only to barriers of a `gcd` entry.
    pub gcd_only: bool,
}

/// A time-bounded sub-window inside a mitigation's active duration with its own
/// % reduction. Applied multiplicatively on top of the outer `mitigation_per_type`
/// at any hit time where `(hit.t - instance.t)` is within
/// `[offset_seconds, offset_seconds + duration_seconds]`. Models abilities like
/// PLD Holy Sheltron whose first 4s carry an extra mit boost (15% x 15%) before
/// stepping down to the outer mit for the remaining duration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    /// from instance.effect_time; >= 0
    pub offset_seconds: f64,
    /// length of the inner window
    pub duration_seconds: f64,
    pub mitigation_per_type: MitPerType,
}

/// Cast-time-gated bonus reduction. If at least one entry in `requires_active`
/// has an active window covering this instance's `effect_time` on the same
/// caster slot, the bonus percentage is added to the outer mit's percentage
/// (10% + 10% = 20%) for every hit this instance covers -- for the full active
/// duration, even if the gating entry falls off mid-window. Models PLD
/// Intervention's +10% when cast under Rampart or Guardian.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConditionalBonus {
    /// mit-library entry IDs; at least one must gate
    pub requires_active: Vec<String>,
    pub mitigation_per_type: MitPerType,
}

// ─── Cast interactions ──────────────────────────────────────────────────────

/// When a cast takes one of its type's forms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormRule {
    /// While an instance of this type id by the same caster is active at the cast time.
    WhileActive(String),
    /// Every second cast of this type by the same slot, in time order.
    Alternate,
}

/// What a form does to the type's barrier.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormBarrier {
    /// The type's own barrier.
    #[default]
    Keep,
    /// No barrier in this form.
    Remove,
    /// This barrier instead of the type's.
    Replace(Box<Barrier>),
}

/// Another shape a cast of a type takes under a rule (Adloquium becomes
/// Manifestation during Seraphism). The entry itself is form 0; `forms[i]` is
/// form `i + 1`. The first form whose rule matches wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MitForm {
    pub when: FormRule,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub barrier: FormBarrier,
    /// Recast in this form. Absent = the type's `cooldown_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_seconds: Option<f64>,
    /// Resource effects in this form. Absent = the type's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_effects: Option<Vec<ResourceEffect>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiki_url: Option<String>,
}

/// What a prime does to the cast that consumes it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimeEffect {
    /// The cast is a critical heal.
    ForceCrit,
    /// Percentage points on the cast's healing: 50 means x1.5.
    HealPct(f64),
    /// The cast creates no barrier.
    NoBarrier,
    /// The cast spends no resource.
    FreeCost,
}

/// A status consumed by the caster's next cast of one of `targets`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prime {
    /// Type ids of the casts that consume the prime.
    pub targets: Vec<String>,
    pub effect: PrimeEffect,
    /// The prime ignores a target cast that took a form other than form 0.
    pub base_form_only: bool,
}

/// A cast of one of `triggers` by the same slot inside the active window moves
/// the window's end to trigger time + `seconds`. Only the first trigger counts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowExtension {
    /// Type ids.
    pub triggers: Vec<String>,
    pub seconds: f64,
    /// Name of the extended part, e.g. "Horoscope Helios".
    pub name: String,
}

/// A hit that would kill the caster inside the active window instead starts a
/// window of `seconds` in which the caster cannot die.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeathTrigger {
    pub seconds: f64,
    /// Name of the triggered window, e.g. "Walking Dead".
    pub name: String,
}

/// Stacks used up by hits that take HP from the caster; the window ends with the last.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitCounter {
    pub stacks: u8,
    /// A hit sooner than this after the previous counted hit does not count.
    pub min_interval_seconds: f64,
}

/// What an effect of a cast is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Percentage mitigation, a max-HP increase or a healing modifier.
    Mitigation,
    /// A named window that changes no number.
    Window,
    /// A barrier.
    Barrier,
    /// A heal over time (shown, not counted).
    Regen,
    /// A heal that waits for an HP threshold and goes off at the trigger or when it
    /// runs out (shown, not counted).
    PendingHeal,
}

/// A boss hit event a holder of an effect can meet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitTrigger {
    /// A hit lands on the holder.
    Hit,
    /// A hit takes HP from the holder.
    HpLoss,
    /// After a hit the holder is at or below this percent of its max HP.
    HpAtOrBelow(f64),
    /// After a hit the holder is strictly below this percent of its max HP.
    HpBelow(f64),
    /// The cast's own barrier on the holder was used up by a hit.
    BarrierAbsorbed,
    /// The cast's own barrier on the holder was used up or ran out.
    BarrierEnded,
}

/// When a secondary effect starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectStart {
    /// This long after the cast.
    AtCast { offset_seconds: f64 },
    /// It waits for `trigger` and starts there. Without one it never starts, or, with
    /// `else_at_window_end`, starts when the cast's window ends.
    OnTrigger {
        trigger: HitTrigger,
        else_at_window_end: bool,
    },
}

impl EffectStart {
    /// The offset of an effect that starts at a fixed time after the cast.
    pub fn at_cast_offset(&self) -> Option<f64> {
        match self {
            EffectStart::AtCast { offset_seconds } => Some(*offset_seconds),
            EffectStart::OnTrigger { .. } => None,
        }
    }
}

/// A named effect of a cast besides its main window and its barrier: a heal over
/// time, a pending heal, a window, or a percentage that starts on an event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SecondaryEffect {
    pub name: String,
    /// `Regen`, `PendingHeal`, `Window` or `Mitigation`.
    pub kind: EffectKind,
    pub start: EffectStart,
    pub duration_seconds: f64,
    /// The effect resolves when its holder reaches this HP (`HpAtOrBelow` or `HpBelow`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<HitTrigger>,
    /// Kind `Mitigation` only: the percentages it applies while it runs.
    #[serde(default, skip_serializing_if = "mit_per_type_is_none")]
    pub mitigation_per_type: MitPerType,
}

fn mit_per_type_is_none(m: &MitPerType) -> bool {
    *m == MitPerType::NONE
}

impl SecondaryEffect {
    /// An effect that starts `offset_seconds` after the cast and has no event in it.
    pub fn at_cast(
        name: impl Into<String>,
        kind: EffectKind,
        offset_seconds: f64,
        duration_seconds: f64,
    ) -> SecondaryEffect {
        SecondaryEffect {
            name: name.into(),
            kind,
            start: EffectStart::AtCast { offset_seconds },
            duration_seconds,
            ends_on: None,
            mitigation_per_type: MitPerType::NONE,
        }
    }
}

/// At the cast, the caster's own pools with one of these status keys end on every recipient.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovesPools {
    /// Barrier status keys.
    pub statuses: Vec<String>,
}

/// At the cast, the caster's own pool with this status on the target is copied
/// to every other slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadsPool {
    pub status: BarrierStatus,
}

// ─── Resources ──────────────────────────────────────────────────────────────

/// A gauge timer: `amount` every `every_seconds` while the value is below the maximum.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResourceTimer {
    pub every_seconds: f64,
    pub amount: u32,
    /// Time before the pull does not count.
    pub from_pull_only: bool,
}

/// How a gauge is drawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GaugeDisplay {
    /// Filled and empty pips.
    Pips,
    /// The number.
    Number,
    /// A held / not held letter; resources of one `group` share a sub-lane.
    Flag { group: String, letter: String },
}

/// The two draws of an Astrologian, and the pair of cards each one puts in hand.
/// Derived from the saved first draw and the casts; never saved itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawKind {
    Astral,
    Umbral,
}

impl DrawKind {
    /// The kind of the first Draw of a slot: Astral unless the slot says otherwise.
    pub fn of(first_draw: Option<FirstDraw>) -> DrawKind {
        match first_draw {
            None => DrawKind::Astral,
            Some(FirstDraw::Umbral) => DrawKind::Umbral,
        }
    }

    /// The draw that follows this one.
    pub fn other(self) -> DrawKind {
        match self {
            DrawKind::Astral => DrawKind::Umbral,
            DrawKind::Umbral => DrawKind::Astral,
        }
    }

    /// "Astral Draw" / "Umbral Draw".
    pub fn draw_name(self) -> &'static str {
        match self {
            DrawKind::Astral => "Astral Draw",
            DrawKind::Umbral => "Umbral Draw",
        }
    }
}

/// The colour family a gauge is drawn in, when its name is not enough.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GaugeTone {
    #[default]
    Default,
    /// The Blood Lily: red.
    Blood,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A job gauge: a named counter per slot that casts spend, grant and fill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResourceDef {
    /// "{job_short}.{gauge_short}", e.g. "sch.aetherflow".
    pub id: String,
    pub job: Job,
    pub name: String,
    pub max: u32,
    /// Value at the start of the timeline (including the pre-pull section).
    pub start: u32,
    /// Start value when the slot's first draw is Umbral. Absent = `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_alt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer: Option<ResourceTimer>,
    pub display: GaugeDisplay,
    /// A cast that cannot pay does not happen (a blocking conflict) instead of
    /// counting while short. The cards.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default)]
    pub tone: GaugeTone,
    /// Asset key of the gauge's icon under `assets/mits` (no folder, no extension).
    #[serde(default)]
    pub icon: String,
    /// The draw that puts this card in hand. Cards only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_draw: Option<DrawKind>,
}

/// What a cast does to a gauge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceOp {
    /// Needs and takes this much.
    Spend(u32),
    /// Needs and takes the instance's `amount`.
    SpendAmount,
    /// Adds this much, up to the maximum.
    Gain(u32),
    /// Sets the exact value.
    Set(u32),
}

/// One change a cast makes to one gauge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceEffect {
    /// FK -> `ResourceDef.id`
    pub resource: String,
    pub op: ResourceOp,
    /// Type ids; the effect is skipped while one of them (same caster) is active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_during: Vec<String>,
}

/// Bounds of the user-chosen `amount` an instance of the type carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmountRule {
    pub step: u32,
    pub min: u32,
    pub max: u32,
    pub default: u32,
}

/// A bundled mitigation-library entry (a **type**). Never deserialized from
/// timeline files; see `crate::data::mit_library`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MitigationType {
    /// "{job_short}.{ability_short}" -- stable forever
    pub id: String,
    pub name: String,
    pub job: Job,
    pub cooldown_seconds: f64,
    /// `0` is allowed for instant-effect entries (utility entries). For held
    /// abilities (`min_duration_seconds` set), this is the MAXIMUM possible active
    /// window; the floor is `min_duration_seconds`.
    pub duration_seconds: f64,
    /// Held-ability floor: the active window applied immediately, before the
    /// player extends it by holding. When set, `duration_seconds` becomes the
    /// maximum the user can drag to. Today: PLD Passage of Arms (5s floor, 23s max).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_duration_seconds: Option<f64>,
    /// Per-damage-type %. Use `all` as a shorthand when every type shares the same
    /// value. Per-type keys override `all` for that type. Invulns use `{all: 100}`
    /// together with `mechanic: Invuln`. An empty map is allowed (entry contributes
    /// no % mit; relies on barrier or utility).
    pub mitigation_per_type: MitPerType,
    pub affects: MitAffects,
    pub max_charges: u32,
    pub mechanic: Mechanic,
    /// Optional barrier/shield component. Present => the entry seeds an
    /// HP-equivalent pool on each recipient when applied. Stacks additively across
    /// instances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier: Option<Barrier>,
    /// Cross-type consume relationship: the id of another mit-library entry that
    /// this entry's activation ends on the caster slot. When this mit fires, any
    /// active barrier pool of `consumes` on the caster is dropped. Used for
    /// mit-dispels-mit pairs like PCT Tempera Grassa -> Tempera Coat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumes: Option<String>,
    /// Multi-target opportunistic dispel: at this entry's effect_time, every listed
    /// type's active instance on the **caster slot only** has its window truncated
    /// at the consumer's effect_time. % mit, tiers, max-HP buffs, and
    /// conditional-bonus gating stop contributing past that moment. Barrier pools
    /// seeded before the dispel survive (locked at seed-time). No conflict flag
    /// fires when nothing is up to dispel. Mutually exclusive with `consumes`.
    /// Used today for WAR Shake It Off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumes_many: Option<Vec<String>>,
    /// Per-dispelled-effect bonus added to this entry's barrier `value` at seed
    /// time. Counted once at the consumer's effect_time as the number of distinct
    /// `consumes_many` entries actively dispelled on the caster slot. Final barrier
    /// size = (barrier.value + count x bonus)% of effective max HP, applied
    /// uniformly to every recipient. Only meaningful alongside `consumes_many` and
    /// `barrier`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier_bonus_per_dispelled_pct: Option<f64>,
    /// Seconds shaved off a cooldown when *this entry's* shield is fully absorbed
    /// by a boss hit. If the entry also has `consumes`, the reduction applies to
    /// the consumed entry's instance (the "parent"), not self. Absorption
    /// attribution follows the engine's consumption order: soonest-to-expire-first,
    /// oldest-applied-first tiebreak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_reduce_on_absorb: Option<f64>,
    /// FFXIV wiki page for this ability. Re-verify against this URL before
    /// changing any numeric value -- it is the source of truth.
    pub wiki_url: String,
    /// Irreducible modeling-caveat prose -- the *why* a number is what it is, when
    /// no other field can express it. Provenance about the model, not screen copy.
    /// Behavior the structured fields already encode is DERIVED at the view; do NOT
    /// restate it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_notes: Option<Vec<String>>,
    /// ID of the parent mit-library entry that gates this child. A gated child can
    /// only be cast inside its parent's **execution zone** on the same caster slot,
    /// has no sub-lane of its own, and renders as an icon on the parent's bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated_by: Option<String>,
    /// Seconds after the parent's effect_time during which this child can be cast.
    /// Only meaningful when `gated_by` is set. When omitted, defaults to the
    /// parent's `duration_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_zone_seconds: Option<f64>,
    /// Inner sub-windows that boost `mitigation_per_type` while active. Each tier
    /// applies multiplicatively on top of the outer mit for any hit whose
    /// `(hit.t - instance.t)` falls in `[offset, offset + duration]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiers: Option<Vec<Tier>>,
    /// Identifier for a recast group shared with one or more other library entries
    /// (e.g. WAR Bloodwhetting <-> Nascent Flash). Casting any group member locks
    /// every other member out of its sub-lane for that member's effective cooldown
    /// window; the UI paints a phantom cooldown bar on the locked-out partner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_recast_group: Option<String>,
    /// Max-HP buff (percentage points above 1x). Present => during the entry's
    /// active window each recipient's effective max HP is scaled by
    /// `(1 + value/100)`. Buffs from multiple entries active on the same recipient
    /// stack multiplicatively.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_hp_buff_pct: Option<f64>,
    /// Cast-time-gated bonus reduction. Evaluated once at `inst.effect_time`
    /// against the caster slot's other in-window mits; if satisfied, its percentage
    /// is added to the outer mit's for every hit this instance covers. Models PLD
    /// Intervention's +10% under Rampart or Guardian.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditional_bonus: Option<ConditionalBonus>,
    /// Cross-type non-stacking slot. Library entries that share this string apply a
    /// single in-game effect (all four tank Reprisals share the "reprisal" debuff
    /// slot; BRD Troubadour / MCH Tactician / DNC Shield Samba share one party-buff
    /// slot). The damage engine treats instances within a group on the same
    /// recipient as overwriting each other -- soonest-start truncates at the next
    /// instance's effect_time. When omitted the entry stacks freely with other
    /// entries but still non-stacks with other instances of its own id (the
    /// implicit group is the type id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_stacking_group: Option<String>,
    /// Cast on the global cooldown. Its blocking footprint is the recast, and
    /// `gcd_only` healing modifiers apply to its barrier.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gcd: bool,
    /// Multiplier this entry puts on potency barriers while active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heal_modifier: Option<HealModifier>,
    /// Initial Mit lane layout visibility for a type the user has not arranged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default_hidden: bool,
    /// Other shapes a cast of this type takes under a rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forms: Vec<MitForm>,
    /// Statuses this entry leaves for the caster's next qualifying cast.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primes: Vec<Prime>,
    /// Type ids: cannot be cast while one of them (same caster) is active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_out_by: Vec<String>,
    /// A later cast that moves the end of the active window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_by: Option<WindowExtension>,
    /// A lethal hit inside the active window starts a window in which the caster cannot die.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death_trigger: Option<DeathTrigger>,
    /// Stacks used up by hits on the caster; the active window ends with the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_counter: Option<HitCounter>,
    /// Gated child only: placing it ends the parent's active window at the child's time.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ends_parent: bool,
    /// Gated child only: never created automatically with the parent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_child: bool,
    /// Gated child only: seconds after the parent at which it is created with the
    /// parent. Absent = parent + 2s, stepped by 2s per charge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_default_offset_seconds: Option<f64>,
    /// Effects besides the main window and the barrier: heals over time, pending
    /// heals, windows, and percentages that start on a hit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secondary: Vec<SecondaryEffect>,
    /// The main window ends at the first hit that lands on the caster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<HitTrigger>,
    /// Pools this entry's cast ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removes_pools: Option<RemovesPools>,
    /// The pool this entry's cast copies from its target to the other slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spreads_pool: Option<SpreadsPool>,
    /// What a cast does to the caster's gauges.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_effects: Vec<ResourceEffect>,
    /// Present => an instance carries a user-chosen `amount` within these bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<AmountRule>,
}

impl MitigationType {
    /// A neutral starting point for struct-update syntax, so library entries and
    /// test fixtures list only the fields they care about:
    /// `MitigationType { id: "x".into(), ..MitigationType::base() }`.
    ///
    /// Defaults: empty strings, `Job::PLD`, zero cooldown/duration, empty
    /// `mitigation_per_type`, `Self_`, one charge, `Mit`, every optional field `None`,
    /// every list empty, every flag off.
    pub fn base() -> MitigationType {
        MitigationType {
            id: String::new(),
            name: String::new(),
            job: Job::PLD,
            cooldown_seconds: 0.0,
            duration_seconds: 0.0,
            min_duration_seconds: None,
            mitigation_per_type: MitPerType::NONE,
            affects: MitAffects::Self_,
            max_charges: 1,
            mechanic: Mechanic::Mit,
            barrier: None,
            consumes: None,
            consumes_many: None,
            barrier_bonus_per_dispelled_pct: None,
            cooldown_reduce_on_absorb: None,
            wiki_url: String::new(),
            reference_notes: None,
            gated_by: None,
            execution_zone_seconds: None,
            tiers: None,
            shared_recast_group: None,
            max_hp_buff_pct: None,
            conditional_bonus: None,
            non_stacking_group: None,
            gcd: false,
            heal_modifier: None,
            default_hidden: false,
            forms: Vec::new(),
            primes: Vec::new(),
            locked_out_by: Vec::new(),
            extended_by: None,
            death_trigger: None,
            hit_counter: None,
            ends_parent: false,
            manual_child: false,
            child_default_offset_seconds: None,
            secondary: Vec::new(),
            ends_on: None,
            removes_pools: None,
            spreads_pool: None,
            resource_effects: Vec::new(),
            amount: None,
        }
    }
}

/// Whether placing `parent` auto-spawns this gated child. Gated children that
/// need a target are added by hand; auto-spawning one would create an instance
/// with no target.
pub fn child_auto_spawns(child: &MitigationType) -> bool {
    !matches!(child.affects, MitAffects::Target | MitAffects::TargetOrSelf)
}

/// Resolve the % mit an ability applies to a given damage type. Per-type entries
/// override the "all" shorthand.
pub fn mit_percent_for(mit: &MitigationType, dt: DamageType) -> f64 {
    mit.mitigation_per_type.percent_for(dt)
}

/// Number formatting for display strings (`20` not `20.0`, `1e+21`, `1e-7`).
pub(super) fn num(v: f64) -> String {
    crate::util::format_number(v)
}

/// Tooltip-friendly magnitude string. Examples: "20%" (all-types), "10% phys /
/// 5% mag" (split), "Invuln", "30% max-HP shield" (barrier-only), "40% + 15%
/// max-HP shield" (combo), "540-potency shield" (potency barrier),
/// "+20% max HP" (buff-only), "40% + +20% max HP"
/// (combo), "15% + 15% healing received" and "+20% GCD healing given" (healing
/// modifier), "Utility" (planner anchor).
pub fn format_mit_magnitude(mit: &MitigationType) -> String {
    format_mit_magnitude_for(mit, None)
}

/// [`format_mit_magnitude`] for a caster with the given Strength: a tank's potency
/// shield is then its size in HP (`10% + 20,832 shield`) rather than the percent
/// stand-in.
pub fn format_mit_magnitude_for(mit: &MitigationType, caster_strength: Option<f64>) -> String {
    if mit.mechanic == Mechanic::Invuln {
        return "Invuln".to_string();
    }
    let t = &mit.mitigation_per_type;
    let mut parts: Vec<String> = Vec::new();
    if let Some(all) = t.all {
        parts.push(format!("{}%", num(all)));
    } else {
        if let Some(v) = t.physical {
            parts.push(format!("{}% phys", num(v)));
        }
        if let Some(v) = t.magical {
            parts.push(format!("{}% mag", num(v)));
        }
        if let Some(v) = t.unaspected {
            parts.push(format!("{}% unasp", num(v)));
        }
    }
    let pct = parts.join(" / ");
    let mut extras: Vec<String> = Vec::new();
    if let Some(b) = &mit.barrier {
        extras.push(match b.tank_potency.zip(caster_strength) {
            Some((potency, strength)) => format!(
                "{} shield",
                to_locale_string(round_half_up(tank_potency_hp(potency, strength)))
            ),
            None => barrier_label(b),
        });
    }
    if let Some(v) = mit.max_hp_buff_pct {
        extras.push(format!("+{}% max HP", num(v)));
    }
    if let Some(h) = &mit.heal_modifier {
        let gcd = if h.gcd_only { "GCD " } else { "" };
        let direction = match h.direction {
            HealDirection::Given => "given",
            HealDirection::Received => "received",
        };
        // The plus only leads the whole string; after another part it would double up.
        let lead = if pct.is_empty() && extras.is_empty() {
            "+"
        } else {
            ""
        };
        extras.push(format!("{lead}{}% {gcd}healing {direction}", num(h.pct)));
    }
    if pct.is_empty() && extras.is_empty() && mit.mechanic == Mechanic::Utility {
        return "Utility".to_string();
    }
    if pct.is_empty() {
        // An entry whose only effect is the shield of a form it takes.
        if extras.is_empty() {
            if let Some(form) = mit.forms.first() {
                return format!("Only as {}", form.name);
            }
        }
        return extras.join(" + ");
    }
    if extras.is_empty() {
        return pct;
    }
    format!("{pct} + {}", extras.join(" + "))
}

/// The barrier part of a magnitude string.
pub(super) fn barrier_label(b: &Barrier) -> String {
    match b.kind {
        BarrierKind::Potency => format!("{}-potency shield", num(b.value)),
        BarrierKind::MaxHpPct => format!("{}% max-HP shield", num(b.value)),
    }
}

/// Friendly "reaches" word from the affects enum.
///   self -> "Self" · target -> "One ally" · target_or_self -> "One ally or self"
///   party -> "Whole party" · boss_debuff -> "Boss debuff" · none -> "—"
pub fn mit_reaches_label(mit: &MitigationType) -> &'static str {
    match mit.affects {
        MitAffects::Self_ => "Self",
        MitAffects::Target => "One ally",
        MitAffects::TargetOrSelf => "One ally or self",
        MitAffects::Party => "Whole party",
        MitAffects::BossDebuff => "Boss debuff",
        MitAffects::None_ => "—",
    }
}

/// Cross-entry names looked up at the seam so [`mit_reference_notes`] stays
/// library-free (this module must not import the mit library). The caller
/// resolves these via `get_mit_by_id` / `get_shared_recast_partners` and passes
/// them in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedMitRefs {
    /// `get_mit_by_id(mit.gated_by)?.name`
    pub parent_name: Option<String>,
    /// `get_shared_recast_partners(mit).map(|m| m.name)`
    pub recast_partners: Option<Vec<String>>,
    /// `mit.conditional_bonus.requires_active` -> names
    pub condition_names: Option<Vec<String>>,
    /// Names of the entries and gauges the notes of the entry refer to
    /// (`mit_reference::referenced_ids`): id -> name. An id missing here is shown as
    /// words made from the id.
    pub names: std::collections::HashMap<String, String>,
}

/// The single % magnitude of a tier / conditional-bonus map (every such map
/// carries one value today). Mirrors [`format_mit_magnitude`]'s per-type handling.
fn pct_label(m: &MitPerType) -> String {
    if let Some(all) = m.all {
        return format!("{}%", num(all));
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = m.physical {
        parts.push(format!("{}% phys", num(v)));
    }
    if let Some(v) = m.magical {
        parts.push(format!("{}% mag", num(v)));
    }
    if let Some(v) = m.unaspected {
        parts.push(format!("{}% unasp", num(v)));
    }
    parts.join(" / ")
}

/// Modeling notes for an ability: *derived* notes from the structured fields,
/// followed by the authored `mit.reference_notes`. Each note is one short
/// sentence. Cross-entry names come from `refs` (resolved at the modal seam).
pub fn mit_reference_notes(mit: &MitigationType, refs: &ResolvedMitRefs) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    if let Some(tiers) = &mit.tiers {
        for t in tiers {
            notes.push(format!(
                "Extra {} reduction for the first {}s.",
                pct_label(&t.mitigation_per_type),
                num(t.duration_seconds)
            ));
        }
    }
    if mit.max_hp_buff_pct.is_some() {
        notes.push(
            "Temporarily raises max HP — lifts the lethal threshold for hits in the window and sizes any max-HP shield applied during it off the larger max HP."
                .to_string(),
        );
    }
    if let Some(b) = &mit.barrier {
        if b.kind == BarrierKind::Potency {
            notes.push("Shield size scales with the caster's Mind.".to_string());
        }
        if b.basis == BarrierBasis::Caster && b.tank_potency.is_none() {
            notes.push("Shield is sized from the caster's max HP.".to_string());
        }
        if let Some(d) = b.duration_seconds {
            notes.push(format!("Shield lasts {}s.", num(d)));
        }
    }
    notes.extend(super::mit_reference::barrier_notes(mit, refs));
    if let Some(h) = &mit.heal_modifier {
        notes.push(match h.direction {
            HealDirection::Received if h.gcd_only => {
                "GCD potency shields applied to the recipient are larger.".to_string()
            }
            HealDirection::Received => {
                "Potency shields applied to the recipient are larger.".to_string()
            }
            HealDirection::Given if h.gcd_only => {
                "This healer's GCD potency shields are larger.".to_string()
            }
            HealDirection::Given => "This healer's potency shields are larger.".to_string(),
        });
    }
    if mit.gcd && mit.gated_by.is_none() {
        notes.push(format!(
            "Cast on the global cooldown: recasts need {}s between them.",
            num(mit.cooldown_seconds)
        ));
    }
    if let (Some(cb), Some(names)) = (&mit.conditional_bonus, &refs.condition_names) {
        if !names.is_empty() {
            notes.push(format!(
                "+{} if cast while {} is active.",
                pct_label(&cb.mitigation_per_type),
                names.join(" or ")
            ));
        }
    }
    if let (Some(group), Some(partners)) = (&mit.shared_recast_group, &refs.recast_partners) {
        if !group.is_empty() && !partners.is_empty() {
            notes.push(format!("Shares a recast with {}.", partners.join(", ")));
        }
    }
    // A shield with a status says how it stacks in its own note.
    if mit
        .non_stacking_group
        .as_deref()
        .is_some_and(|g| !g.is_empty())
        && !mit.barrier.as_ref().is_some_and(|b| b.status.is_some())
    {
        notes.push(
            if mit.barrier.is_some() {
                "A newer shield of this kind replaces the earlier one on the same recipient."
            } else {
                "Only one copy applies across the party (re-casts refresh)."
            }
            .to_string(),
        );
    }
    if mit.max_charges > 1 {
        notes.push(format!("{} charges.", mit.max_charges));
    }
    if mit.gated_by.is_some() {
        if let Some(parent) = refs.parent_name.as_deref().filter(|p| !p.is_empty()) {
            notes.push(format!("Castable after {parent} is activated."));
        }
    }
    notes.extend(super::mit_reference::interaction_notes(mit, refs));
    if let Some(v) = mit.cooldown_reduce_on_absorb {
        notes.push(format!(
            "Cooldown drops {}s if the shield is fully absorbed.",
            num(v)
        ));
    }
    if mit.mechanic == Mechanic::Utility {
        notes.push(
            "Planner marker: adds no mitigation of its own (what it changes in other casts is listed in these notes)."
                .to_string(),
        );
    }
    if mit.mechanic == Mechanic::Invuln {
        notes.push("Takes no damage for the duration.".to_string());
    }
    if let Some(extra) = &mit.reference_notes {
        notes.extend(extra.iter().cloned());
    }
    notes
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoverageOverride {
    /// FK -> `BossAbilityInstance.id`
    pub ability_instance_id: String,
    pub mode: CoverageOverrideMode,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MitigationInstance {
    pub id: String,
    /// FK -> `MitigationType.id` (a library entry)
    pub type_id: String,
    /// FK -> `PlayerSlot.id` (REQUIRED -- mits are slot-bound)
    pub player_slot_id: String,
    /// seconds from pull; cooldown begins here
    pub effect_time: f64,
    /// User-picked recipient for `affects: target` mits (Oblation, Aquaveil,
    /// Exaltation). Empty for all other affects modes AND for newly-dropped
    /// target-mits before the user picks (coverage is 0 until set).
    pub target_slot_ids: Vec<String>,
    /// Which charge-row this placement lives on (0-based). Sticky -- set at
    /// placement so that deleting one charge of a multi-charge ability does not
    /// re-flow surviving placements onto other rows. Omitted on load => derived
    /// chronologically by `charges`. Always 0 for 1-charge mits. An f64 because any
    /// non-negative number is kept (a hand-edited `1.5` loads as-is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge_row: Option<f64>,
    pub coverage_overrides: Vec<CoverageOverride>,
    /// Link to the specific parent `MitigationInstance` this child belongs to. Set
    /// when a gated child is auto-spawned or re-added via the inspector. `None`
    /// for non-children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_instance_id: Option<String>,
    /// User-chosen active duration for held abilities (those whose type sets
    /// `min_duration_seconds`). When absent, the engine uses the type's
    /// `min_duration_seconds`. Bounded to `[min_duration_seconds, duration_seconds]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_duration_seconds: Option<f64>,
    /// Ends everything this instance applied this many seconds after
    /// `effect_time`. At or past the natural end it changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_after_seconds: Option<f64>,
    /// Limits a type that reaches every slot to these slots. Ignored on other types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_slot_ids: Option<Vec<String>>,
    /// The planner assumes this cast is a critical heal. Ignored unless the
    /// type's barrier has a `crit` rule.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crit: bool,
    /// User-chosen amount for a type with an `amount` rule. Absent = the rule's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<u32>,
}

/// Resolve the non-stacking grouping key for a mit type. Entries that share a
/// `non_stacking_group` string fold into one slot for both % mit truncation and
/// barrier-pool overwrite; entries without one act as their own implicit group.
pub fn non_stacking_group(ty: &MitigationType) -> &str {
    ty.non_stacking_group.as_deref().unwrap_or(&ty.id)
}

/// Whether a mit instance reaches a given player slot. Branches on the type's
/// `affects` mode:
///   - self / target / target_or_self: literal slot match
///   - party: every slot, or only those in the instance's `only_slot_ids`
///     (an empty list limits nothing)
///   - boss_debuff / none: never (no per-player recipient)
pub fn instance_reaches(ty: &MitigationType, inst: &MitigationInstance, player_id: &str) -> bool {
    match ty.affects {
        MitAffects::Self_ => inst.player_slot_id == player_id,
        MitAffects::Party => match inst.only_slot_ids.as_deref() {
            Some(only) if !only.is_empty() => only.iter().any(|s| s == player_id),
            _ => true,
        },
        MitAffects::Target | MitAffects::TargetOrSelf => {
            inst.target_slot_ids.iter().any(|s| s == player_id)
        }
        MitAffects::BossDebuff | MitAffects::None_ => false,
    }
}

/// Effective active duration for a single placement. Held-ability semantics:
///   - If the type opts in via `min_duration_seconds`, the instance's
///     `held_duration_seconds` wins (the user's chosen hold time); absent -> fall
///     back to the floor (`min_duration_seconds`).
///   - Otherwise, the type's `duration_seconds` is authoritative -- any stray
///     `held_duration_seconds` on the instance is ignored. This keeps held
///     semantics strictly opt-in at the type level, so a corrupted save cannot
///     silently extend a non-held mit.
///
/// Pass `None` for the not-yet-placed case (hover ghost) to get the
/// default-at-placement.
pub fn instance_active_duration_seconds(
    ty: &MitigationType,
    instance: Option<&MitigationInstance>,
) -> f64 {
    match ty.min_duration_seconds {
        None => ty.duration_seconds,
        Some(min) => instance
            .and_then(|i| i.held_duration_seconds)
            .unwrap_or(min),
    }
}

// ─── Roster ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerSlot {
    pub id: String,
    pub job: JobOrUnset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_label: Option<String>,
    /// Per-slot max HP, drives the per-player **Lethal** threshold. Omitted => the
    /// party-wide `PLAYER_MAX_HP` fallback applies (only for `unset` slots; a
    /// job-holding slot always materializes a concrete value). Bounded to a
    /// plausible FFXIV range at the store boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hp: Option<f64>,
    /// Whether `hp` was hand-typed by the user (true, **hand-tuned**, sticky) or
    /// seeded from a **Job HP default** (absent/false, **default-derived**).
    /// Travels with the file so a recipient sees the same distinction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hp_manual: Option<bool>,
    /// Mind of a healer slot. Absent = `MIND_DEFAULT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mind: Option<f64>,
    /// Whether `mind` was hand-typed (true, sticky) or seeded from the job's default
    /// Mind (absent/false). Absent next to a `mind` means hand-typed: files from before
    /// the flag existed only ever held typed values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mind_manual: Option<bool>,
    /// Strength of a tank slot. Absent = none given: potency barriers fall back to
    /// their percent-of-max-HP stand-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// Whether `strength` was hand-typed (true, sticky) or seeded from the job's
    /// default Strength (absent/false). Absent next to a `strength` means hand-typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength_manual: Option<bool>,
    /// Which draw an Astrologian slot makes first. Absent = Astral. Ignored on other jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_draw: Option<FirstDraw>,
    // role is DERIVED from job -- not stored. See `derive_role`.
}

impl PlayerSlot {
    /// A slot with only `id` and `job` set (no label, no HP).
    pub fn new(id: impl Into<String>, job: impl Into<JobOrUnset>) -> PlayerSlot {
        PlayerSlot {
            id: id.into(),
            job: job.into(),
            name_label: None,
            hp: None,
            hp_manual: None,
            mind: None,
            mind_manual: None,
            strength: None,
            strength_manual: None,
            first_draw: None,
        }
    }

    /// Whether the slot's Mind is its own (a typed value) rather than seeded from the job
    /// default. A slot with no Mind is not hand-tuned.
    pub fn mind_is_manual(&self) -> bool {
        self.mind_manual.unwrap_or(self.mind.is_some())
    }

    /// Whether the slot's Strength is its own (a typed value) rather than seeded from
    /// the job default. A slot with no Strength is not hand-tuned.
    pub fn strength_is_manual(&self) -> bool {
        self.strength_manual.unwrap_or(self.strength.is_some())
    }
}

/// Roster is always exactly 8 slots; array position is the **Slot order**.
pub type Roster = [PlayerSlot; 8];

// ─── Phases ─────────────────────────────────────────────────────────────────

/// A user-annotated contiguous segment of the timeline. Phases tile
/// `[0, fight_duration_sec]` in order; an instance's phase is derived at render
/// time from which `[phase.start_time, next_phase.start_time)` interval contains
/// its effect_time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phase {
    pub id: String,
    /// seconds from pull; structurally 0 for the first phase
    pub start_time: f64,
    /// user-given; defaults to "Phase {N}" / "Intermission {N}" at creation
    pub name: String,
    /// The first phase is always a [`PhaseKind::Phase`].
    #[serde(default, skip_serializing_if = "PhaseKind::is_phase")]
    pub kind: PhaseKind,
}

/// What a [`Phase`] segment is. Phases and intermissions are counted separately
/// when labelled (P1, P2, I1, P3, ...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKind {
    #[default]
    Phase,
    Intermission,
}

impl PhaseKind {
    pub const fn is_phase(&self) -> bool {
        matches!(self, PhaseKind::Phase)
    }
}

// ─── Freeform Notes ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeformNote {
    pub id: String,
    pub timestamp: f64,
    /// omit => "any lane"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_id: Option<String>,
    pub text: String,
}

// ─── Timeline File ──────────────────────────────────────────────────────────

pub const TIMELINE_SCHEMA_VERSION: u32 = 5;

/// 10:00 default fight length
pub const DEFAULT_FIGHT_DURATION_SEC: f64 = 600.0;
/// 30:00 hard cap on user-set length
pub const MAX_FIGHT_DURATION_SEC: f64 = 1800.0;

/// Pre-pull section bounds (CONTEXT.md "Pre-pull section"). The cap matches the
/// in-game /countdown maximum; no defensive lasts long enough for an earlier
/// placement to matter. The default seeds the Edit > Add Pre-pull Section menu
/// action; the user fine-tunes via the Start field.
pub const MAX_PRE_PULL_SEC: f64 = 30.0;
pub const DEFAULT_PRE_PULL_SEC: f64 = 15.0;

/// 7-digit cap on boss-ability base damage -- catches typo-zeros (10M+ is implausible)
pub const MAX_BASE_DAMAGE: f64 = 9_999_999.0;

/// User-given name fields (fight name, boss name, type name, phase name, slot
/// label) -- prevents pasted-document overflow without constraining real names.
pub const MAX_NAME_LEN: usize = 80;

/// User-given description fields (boss ability description, freeform notes) --
/// room for a paragraph or two; newlines preserved.
pub const MAX_DESC_LEN: usize = 1000;

/// Hard caps for the four unbounded collections in the file. Sized at roughly
/// 5-10x a realistic L100 savage fight so a planner never bumps them, but a
/// malicious or runaway import is rejected before it can freeze the canvas.
pub const MAX_BOSS_ABILITY_TYPES: usize = 200;
pub const MAX_BOSS_ABILITY_INSTANCES: usize = 1000;
pub const MAX_MITIGATION_INSTANCES: usize = 2000;
pub const MAX_PHASES: usize = 50;

/// Hard cap on the JSON string length passed to deserialize (10 MB). Blocks a
/// 100 MB adversarial or runaway file from freezing the UI on parse.
pub const MAX_IMPORT_CHARS: usize = 10_485_760;

/// The timeline-level metadata block of a [`TimelineFile`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineMetadata {
    /// user-given fight name
    pub name: String,
    /// user-given boss name shown on the BOSS lane label
    pub boss_name: String,
    /// fight length (End); canvas cannot extend past this
    pub fight_duration_sec: f64,
    /// Pre-pull section size: how far before the pull the timeline extends
    /// (Start = -pre_pull_duration_sec). Only mitigation instances may sit there.
    /// Optional + absent => 0 so every existing v2 file keeps loading unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_pull_duration_sec: Option<f64>,
    /// ISO-8601
    pub created_at: String,
    /// ISO-8601
    pub updated_at: String,
}

/// The whole document (`.fftl`). `schema_version` must equal
/// [`TIMELINE_SCHEMA_VERSION`] and `kind` must be `"timeline"`; strict validation
/// of both belongs to the deserializer layer -- here they just round-trip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineFile {
    pub schema_version: u32,
    pub kind: String,
    pub metadata: TimelineMetadata,
    pub roster: Roster,
    pub boss_ability_types: Vec<BossAbilityType>,
    pub boss_ability_instances: Vec<BossAbilityInstance>,
    pub mitigation_instances: Vec<MitigationInstance>,
    /// Phase list. `[]` = no phase UI; otherwise length >= 2 and
    /// `first.start_time == 0` by invariant.
    pub phases: Vec<Phase>,
    pub freeform_notes: Vec<FreeformNote>,
}

/// Boss-timeline export file (`.ffbt`): a scoped slice of a [`TimelineFile`]
/// carrying only the boss timeline (types + instances) and the timeline-level
/// fields needed to interpret it. `kind` is `"boss_timeline"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BossTimelineFile {
    pub schema_version: u32,
    pub kind: String,
    pub boss_name: String,
    pub fight_duration_sec: f64,
    pub boss_ability_types: Vec<BossAbilityType>,
    pub boss_ability_instances: Vec<BossAbilityInstance>,
    pub phases: Vec<Phase>,
}

// ─── Derivations ────────────────────────────────────────────────────────────

pub fn derive_role(job: JobOrUnset) -> Role {
    match job {
        JobOrUnset::Unset => Role::Unset,
        JobOrUnset::Job(j) => j.role(),
    }
}

/// A boss ability instance's effective values (see [`resolve_boss_ability`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedBossAbility {
    pub damage: f64,
    pub target_pattern: TargetPattern,
    pub damage_type: DamageType,
    pub boss_targetable: bool,
    /// Hits every tank; false for anything but a tank buster.
    pub all_tanks: bool,
}

/// Resolve a boss ability instance's effective values: the type's, except where the
/// instance overrides them. Type-level edits still reach every field that is not
/// overridden.
pub fn resolve_boss_ability(
    instance: &BossAbilityInstance,
    ty: &BossAbilityType,
) -> ResolvedBossAbility {
    let effective = effective_type(instance, ty);
    ResolvedBossAbility {
        damage: effective.base_damage,
        target_pattern: effective.target_pattern,
        damage_type: effective.damage_type,
        boss_targetable: effective.boss_targetable,
        all_tanks: effective.tank_buster.is_some_and(|tb| tb.all_tanks),
    }
}

/// The type with the instance's overrides applied; borrowed when there are none.
/// A raidwide pattern is never applied to a tank buster, and `all_tanks` only to one.
pub fn effective_type<'a>(
    instance: &BossAbilityInstance,
    ty: &'a BossAbilityType,
) -> Cow<'a, BossAbilityType> {
    let o = &instance.overrides;
    if o.is_empty() {
        return Cow::Borrowed(ty);
    }
    let mut eff = ty.clone();
    if let Some(v) = o.base_damage {
        eff.base_damage = v;
    }
    if let Some(v) = o.damage_type {
        eff.damage_type = v;
    }
    if let Some(v) = o.target_pattern {
        if !(ty.tank_buster.is_some() && v == TargetPattern::Raidwide) {
            eff.target_pattern = v;
        }
    }
    if let Some(v) = o.boss_targetable {
        eff.boss_targetable = v;
    }
    if let (Some(v), Some(tb)) = (o.all_tanks, eff.tank_buster.as_mut()) {
        tb.all_tanks = v;
    }
    Cow::Owned(eff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::mit_library::get_mit_by_id;

    fn by_id(id: &str) -> &'static MitigationType {
        get_mit_by_id(id).unwrap_or_else(|| panic!("mit-library has no entry \"{id}\""))
    }

    // ─── mit_reaches_label ────────────────────────────────────────────────────

    #[test]
    fn mit_reaches_label_maps_affects_to_label() {
        let cases = [
            (MitAffects::Self_, "Self"),
            (MitAffects::Target, "One ally"),
            (MitAffects::TargetOrSelf, "One ally or self"),
            (MitAffects::Party, "Whole party"),
            (MitAffects::BossDebuff, "Boss debuff"),
            (MitAffects::None_, "—"),
        ];
        for (affects, label) in cases {
            let mit = MitigationType {
                affects,
                ..MitigationType::base()
            };
            assert_eq!(
                mit_reaches_label(&mit),
                label,
                "affects {}",
                affects.as_str()
            );
        }
    }

    // ─── mit_reference_notes ──────────────────────────────────────────────────

    #[test]
    fn derives_the_first_4s_note_for_a_tiered_ability_holy_sheltron() {
        assert_eq!(
            mit_reference_notes(by_id("pld.holy_sheltron"), &ResolvedMitRefs::default()),
            vec![
                "Extra 15% reduction for the first 4s.".to_string(),
                "Knight's Benediction restores HP over 12s (250 potency per tick). \
                 Costs 50 Oath Gauge, which the planner does not track."
                    .to_string()
            ]
        );
    }

    #[test]
    fn derives_the_charges_note_for_a_2_charge_ability_oblation() {
        assert!(
            mit_reference_notes(by_id("drk.oblation"), &ResolvedMitRefs::default())
                .contains(&"2 charges.".to_string())
        );
    }

    #[test]
    fn derives_the_gated_note_for_a_gated_child_given_parent_name_tempera_grassa() {
        let refs = ResolvedMitRefs {
            parent_name: Some("Tempera Coat".to_string()),
            ..Default::default()
        };
        let notes = mit_reference_notes(by_id("pct.tempera_grassa"), &refs);
        assert!(notes.contains(&"Castable after Tempera Coat is activated.".to_string()));
    }

    #[test]
    fn derives_the_shared_slot_note_for_a_non_stacking_member_reprisal() {
        assert!(
            mit_reference_notes(by_id("pld.reprisal"), &ResolvedMitRefs::default()).contains(
                &"Only one copy applies across the party (re-casts refresh).".to_string()
            )
        );
    }

    #[test]
    fn derives_the_strength_note_for_guardian() {
        assert!(
            mit_reference_notes(by_id("pld.guardian"), &ResolvedMitRefs::default()).contains(
                &"With a Strength on the slot: 1000 potency x Strength x 0.0085. Without: 15% of max HP as an estimate.".to_string()
            )
        );
    }

    #[test]
    fn returns_empty_for_a_plain_ability() {
        let plain = MitigationType {
            mitigation_per_type: MitPerType::with_all(20.0),
            ..MitigationType::base()
        };
        assert_eq!(
            mit_reference_notes(&plain, &ResolvedMitRefs::default()),
            Vec::<String>::new()
        );
    }

    // ─── Additional coverage for the helpers ─

    // ─── Barrier ──────────────────────────────────────────────────────────────

    #[test]
    fn barrier_constructors_set_kind_basis_and_options() {
        let b = Barrier::max_hp_pct(15.0);
        assert_eq!(b.kind, BarrierKind::MaxHpPct);
        assert_eq!(b.value, 15.0);
        assert_eq!(b.basis, BarrierBasis::Recipient);
        assert_eq!(b.duration_seconds, None);
        assert_eq!(
            (&b.status, b.renewals, &b.crit, &b.elapsed_scale),
            (&None, None, &None, &None)
        );

        let b = Barrier::potency(540.0);
        assert_eq!(b.kind, BarrierKind::Potency);
        assert_eq!(b.value, 540.0);
        assert_eq!(b.basis, BarrierBasis::Recipient);

        let b = Barrier::max_hp_pct(10.0).from_caster().lasting(30.0);
        assert_eq!(b.basis, BarrierBasis::Caster);
        assert_eq!(b.duration_seconds, Some(30.0));
        assert_eq!(b.value, 10.0);
    }

    #[test]
    fn barrier_builders_set_status_renewals_crit_and_elapsed_scale() {
        let status = BarrierStatus {
            key: "galvanize".into(),
            name: "Galvanize".into(),
            priority: 23,
            slot: Some("healer_gcd".into()),
            dominance: 1,
        };
        let b = Barrier::potency(540.0)
            .with_status(status.clone())
            .with_crit(None);
        assert_eq!(b.status, Some(status));
        assert_eq!(b.crit, Some(CritRule { extra_status: None }));
        assert_eq!(
            Barrier::potency(300.0).renewing(5).renewals,
            Some(BarrierRenewals { count: 5 })
        );
        let b = Barrier::max_hp_pct(1.0).scaled_by_elapsed(3.0, &[5.0, 6.0, 7.0, 8.0, 10.0]);
        assert_eq!(b.value, 5.0);
        assert_eq!(
            b.elapsed_scale,
            Some(ElapsedScale {
                every_seconds: 3.0,
                values: vec![5.0, 6.0, 7.0, 8.0, 10.0],
            })
        );
    }

    #[test]
    fn barrier_optional_fields_are_omitted_from_json_when_none() {
        let json = serde_json::to_value(Barrier::max_hp_pct(15.0)).unwrap_or_default();
        assert_eq!(
            json,
            serde_json::json!({ "kind": "max_hp_pct", "value": 15.0, "basis": "recipient" })
        );
        let json = serde_json::to_value(Barrier::potency(100.0).from_caster()).unwrap_or_default();
        assert_eq!(json["kind"], "potency");
        assert_eq!(json["basis"], "caster");
    }

    #[test]
    fn new_barrier_enums_round_trip_through_strings() {
        for k in BarrierKind::ALL {
            assert_eq!(BarrierKind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(BarrierKind::Potency.as_str(), "potency");
        assert_eq!(BarrierBasis::parse("caster"), Some(BarrierBasis::Caster));
        assert_eq!(
            HealDirection::parse("received"),
            Some(HealDirection::Received)
        );
        assert_eq!(HealDirection::parse("nope"), None);
    }

    #[test]
    fn mitigation_type_base_has_no_new_behaviour() {
        let m = MitigationType::base();
        assert!(!m.gcd);
        assert!(!m.default_hidden);
        assert_eq!(m.heal_modifier, None);
        assert!(m.forms.is_empty() && m.primes.is_empty() && m.locked_out_by.is_empty());
        assert!(m.secondary.is_empty() && m.resource_effects.is_empty());
        assert!(m.ends_on.is_none());
        assert!(!m.ends_parent && !m.manual_child);
        let json = serde_json::to_value(&m).unwrap_or_default();
        for key in [
            "gcd",
            "heal_modifier",
            "default_hidden",
            "forms",
            "primes",
            "locked_out_by",
            "extended_by",
            "death_trigger",
            "hit_counter",
            "ends_parent",
            "manual_child",
            "child_default_offset_seconds",
            "secondary",
            "ends_on",
            "removes_pools",
            "spreads_pool",
            "resource_effects",
            "amount",
        ] {
            assert!(json.get(key).is_none(), "{key} serialized");
        }
    }

    #[test]
    fn child_auto_spawns_only_for_untargeted_children() {
        let child = |affects| MitigationType {
            affects,
            ..MitigationType::base()
        };
        assert!(child_auto_spawns(&child(MitAffects::Self_)));
        assert!(child_auto_spawns(&child(MitAffects::Party)));
        assert!(child_auto_spawns(&child(MitAffects::None_)));
        assert!(!child_auto_spawns(&child(MitAffects::Target)));
        assert!(!child_auto_spawns(&child(MitAffects::TargetOrSelf)));
    }

    #[test]
    fn slot_and_instance_optional_fields_are_omitted_when_unset() {
        let mut slot = PlayerSlot::new("s4", Job::SCH);
        let json = serde_json::to_value(&slot).unwrap_or_default();
        assert!(json.get("mind").is_none() && json.get("first_draw").is_none());
        slot.mind = Some(7_000.0);
        slot.first_draw = Some(FirstDraw::Umbral);
        let json = serde_json::to_value(&slot).unwrap_or_default();
        assert_eq!(json["mind"], 7_000.0);
        assert_eq!(json["first_draw"], "umbral");
        assert!(json.get("strength").is_none() && json.get("strength_manual").is_none());
        slot.strength = Some(6_127.0);
        let json = serde_json::to_value(&slot).unwrap_or_default();
        assert_eq!(json["strength"], 6_127.0);

        let mut inst = MitigationInstance::default();
        let json = serde_json::to_value(&inst).unwrap_or_default();
        for key in ["end_after_seconds", "only_slot_ids", "crit", "amount"] {
            assert!(json.get(key).is_none(), "{key} serialized");
        }
        inst.end_after_seconds = Some(6.0);
        inst.only_slot_ids = Some(vec!["s5".into()]);
        inst.crit = true;
        inst.amount = Some(30);
        let json = serde_json::to_value(&inst).unwrap_or_default();
        assert_eq!(json["end_after_seconds"], 6.0);
        assert_eq!(json["only_slot_ids"], serde_json::json!(["s5"]));
        assert_eq!(json["crit"], true);
        assert_eq!(json["amount"], 30);
    }

    #[test]
    fn instance_reaches_follows_affects_and_the_slot_limit() {
        let ty = |affects| MitigationType {
            affects,
            ..MitigationType::base()
        };
        let mut inst = MitigationInstance {
            player_slot_id: "s1".into(),
            target_slot_ids: vec!["s3".into()],
            ..Default::default()
        };
        assert!(instance_reaches(&ty(MitAffects::Self_), &inst, "s1"));
        assert!(!instance_reaches(&ty(MitAffects::Self_), &inst, "s3"));
        for affects in [MitAffects::Target, MitAffects::TargetOrSelf] {
            assert!(instance_reaches(&ty(affects), &inst, "s3"));
            assert!(!instance_reaches(&ty(affects), &inst, "s1"));
        }
        assert!(instance_reaches(&ty(MitAffects::Party), &inst, "s8"));
        for affects in [MitAffects::BossDebuff, MitAffects::None_] {
            assert!(!instance_reaches(&ty(affects), &inst, "s1"));
        }

        // The slot limit narrows a type that reaches every slot and nothing else.
        inst.only_slot_ids = Some(vec!["s5".into(), "not-a-slot".into()]);
        assert!(instance_reaches(&ty(MitAffects::Party), &inst, "s5"));
        assert!(!instance_reaches(&ty(MitAffects::Party), &inst, "s8"));
        assert!(instance_reaches(&ty(MitAffects::Self_), &inst, "s1"));
        assert!(instance_reaches(&ty(MitAffects::Target), &inst, "s3"));
        assert!(!instance_reaches(&ty(MitAffects::BossDebuff), &inst, "s5"));
        inst.only_slot_ids = Some(Vec::new());
        assert!(instance_reaches(&ty(MitAffects::Party), &inst, "s8"));
    }

    #[test]
    fn round_half_up_rounds_half_toward_positive_infinity() {
        assert_eq!(round_half_up(2.5), 3.0);
        assert_eq!(round_half_up(-2.5), -2.0);
        assert_eq!(round_half_up(-2.6), -3.0);
        assert_eq!(round_half_up(110_000.000_000_000_01), 110_000.0);
    }

    #[test]
    fn round_half_up_is_exact_where_adding_one_half_rounds_up() {
        // `floor(x + 0.5)` is inexact for these inputs.
        assert_eq!(round_half_up(0.49999999999999994), 0.0);
        assert_eq!(
            round_half_up(4_503_599_627_370_497.0),
            4_503_599_627_370_497.0
        );
        assert_eq!(
            round_half_up(4_503_599_627_370_499.0),
            4_503_599_627_370_499.0
        );
        assert_eq!(round_half_up(-0.49999999999999994), 0.0);
        assert_eq!(
            round_half_up(9_007_199_254_740_993.0),
            9_007_199_254_740_992.0
        );
        assert_eq!(round_half_up(0.5), 1.0);
        assert_eq!(round_half_up(-0.5), 0.0);
        assert_eq!(round_half_up(-0.5000000000000001), -1.0);
        assert!(round_half_up(f64::NAN).is_nan());
        assert_eq!(round_half_up(f64::INFINITY), f64::INFINITY);
        assert_eq!(round_half_up(f64::NEG_INFINITY), f64::NEG_INFINITY);
    }

    #[test]
    fn job_or_unset_serializes_as_bare_string() {
        assert_eq!(
            serde_json::to_string(&JobOrUnset::Job(Job::PLD))
                .ok()
                .as_deref(),
            Some("\"PLD\"")
        );
        assert_eq!(
            serde_json::to_string(&JobOrUnset::Unset).ok().as_deref(),
            Some("\"unset\"")
        );
        let j: Result<JobOrUnset, _> = serde_json::from_str("\"unset\"");
        assert_eq!(j.ok(), Some(JobOrUnset::Unset));
        let j: Result<JobOrUnset, _> = serde_json::from_str("\"nope\"");
        assert!(j.is_err());
    }

    #[test]
    fn enums_round_trip_through_json_strings() {
        for j in Job::ALL {
            let s = serde_json::to_string(j).unwrap_or_default();
            assert_eq!(s, format!("\"{}\"", j.as_str()));
            assert_eq!(Job::parse(j.as_str()), Some(*j));
        }
        assert_eq!(Job::ALL.len(), 21);
        assert_eq!(Job::ALL, &ALL_JOBS[..]);
        assert_eq!(
            serde_json::to_string(&MitAffects::Self_).ok().as_deref(),
            Some("\"self\"")
        );
        assert_eq!(
            serde_json::to_string(&MitAffects::None_).ok().as_deref(),
            Some("\"none\"")
        );
        assert_eq!(
            serde_json::to_string(&MitAffects::TargetOrSelf)
                .ok()
                .as_deref(),
            Some("\"target_or_self\"")
        );
    }

    #[test]
    fn derive_role_matches_the_ts_table() {
        assert_eq!(derive_role(JobOrUnset::Unset), Role::Unset);
        assert_eq!(derive_role(Job::PLD.into()), Role::Tank);
        assert_eq!(derive_role(Job::SGE.into()), Role::Healer);
        assert_eq!(derive_role(Job::VPR.into()), Role::Melee);
        assert_eq!(derive_role(Job::DNC.into()), Role::Ranged);
        assert_eq!(derive_role(Job::PCT.into()), Role::Caster);
    }

    #[test]
    fn timeline_file_optional_fields_are_omitted_when_none() {
        let slot = PlayerSlot::new("s0", Job::DRK);
        let json = serde_json::to_value(&slot).unwrap_or_default();
        assert_eq!(json, serde_json::json!({ "id": "s0", "job": "DRK" }));
        let inst = MitigationInstance::default();
        let json = serde_json::to_value(&inst).unwrap_or_default();
        assert!(json.get("charge_row").is_none());
        assert!(json.get("parent_instance_id").is_none());
        assert!(json.get("held_duration_seconds").is_none());
    }

    #[test]
    fn format_mit_magnitude_matches_documented_examples() {
        assert_eq!(format_mit_magnitude(by_id("pld.reprisal")), "10%");
        assert_eq!(
            format_mit_magnitude(by_id("drk.dark_mind")),
            "10% phys / 20% mag"
        );
        assert_eq!(format_mit_magnitude(by_id("pld.hallowed_ground")), "Invuln");
        assert_eq!(
            format_mit_magnitude(by_id("blm.manaward")),
            "30% max-HP shield"
        );
        assert_eq!(
            format_mit_magnitude(by_id("pld.guardian")),
            "40% + 15% max-HP shield"
        );
        assert_eq!(
            format_mit_magnitude(by_id("war.thrill_of_battle")),
            "+20% max HP + 20% healing received"
        );
        assert_eq!(
            format_mit_magnitude(by_id("gnb.great_nebula")),
            "40% + +20% max HP"
        );
        assert_eq!(format_mit_magnitude(by_id("ast.macrocosmos")), "Utility");
    }

    #[test]
    fn format_mit_magnitude_names_the_form_that_carries_the_only_effect() {
        assert_eq!(
            format_mit_magnitude(by_id("ast.helios_conjunction")),
            "Only as Helios Conjunction (Neutral Sect)"
        );
    }

    #[test]
    fn format_mit_magnitude_formats_numbers_as_shortest_round_trip_text() {
        // 1e21 formats as "1e+21", 1e-7 as "1e-7" and -0 as "0".
        let mut m = MitigationType::base();
        m.mitigation_per_type = MitPerType::with_all(1e21);
        assert_eq!(format_mit_magnitude(&m), "1e+21%");
        m.mitigation_per_type = MitPerType::with_all(1e-7);
        assert_eq!(format_mit_magnitude(&m), "1e-7%");
        m.mitigation_per_type = MitPerType::with_all(-0.0);
        assert_eq!(format_mit_magnitude(&m), "0%");
    }

    // ─── Barrier and healing-modifier strings ────────────────────────────────

    fn synthetic(barrier: Option<Barrier>, heal: Option<HealModifier>) -> MitigationType {
        MitigationType {
            id: "test.synthetic".to_string(),
            name: "Synthetic".to_string(),
            barrier,
            heal_modifier: heal,
            ..MitigationType::base()
        }
    }

    fn heal(direction: HealDirection, pct: f64, gcd_only: bool) -> HealModifier {
        HealModifier {
            direction,
            pct,
            gcd_only,
        }
    }

    fn notes_of(mit: &MitigationType) -> Vec<String> {
        mit_reference_notes(mit, &ResolvedMitRefs::default())
    }

    #[test]
    fn magnitude_of_a_potency_barrier() {
        let m = synthetic(Some(Barrier::potency(540.0)), None);
        assert_eq!(format_mit_magnitude(&m), "540-potency shield");
        let m = synthetic(Some(Barrier::potency(162.5)), None);
        assert_eq!(format_mit_magnitude(&m), "162.5-potency shield");
    }

    #[test]
    fn magnitude_of_a_max_hp_barrier_is_unchanged_by_basis_and_duration() {
        let m = synthetic(
            Some(Barrier::max_hp_pct(10.0).from_caster().lasting(30.0)),
            None,
        );
        assert_eq!(format_mit_magnitude(&m), "10% max-HP shield");
    }

    #[test]
    fn magnitude_names_healing_modifiers() {
        let received = synthetic(None, Some(heal(HealDirection::Received, 15.0, false)));
        assert_eq!(format_mit_magnitude(&received), "+15% healing received");
        let given = synthetic(None, Some(heal(HealDirection::Given, 20.0, true)));
        assert_eq!(format_mit_magnitude(&given), "+20% GCD healing given");
        let given_all = synthetic(None, Some(heal(HealDirection::Given, 20.0, false)));
        assert_eq!(format_mit_magnitude(&given_all), "+20% healing given");
    }

    #[test]
    fn magnitude_puts_a_healing_modifier_after_the_other_parts() {
        let mut m = synthetic(None, Some(heal(HealDirection::Received, 15.0, false)));
        m.mitigation_per_type = MitPerType::with_all(20.0);
        assert_eq!(format_mit_magnitude(&m), "20% + 15% healing received");
        m.max_hp_buff_pct = Some(20.0);
        assert_eq!(
            format_mit_magnitude(&m),
            "20% + +20% max HP + 15% healing received"
        );
        let mut shield = synthetic(Some(Barrier::max_hp_pct(15.0)), None);
        shield.mitigation_per_type = MitPerType::with_all(40.0);
        assert_eq!(format_mit_magnitude(&shield), "40% + 15% max-HP shield");
    }

    #[test]
    fn a_utility_entry_with_a_healing_modifier_is_not_a_bare_utility() {
        let mut m = synthetic(None, Some(heal(HealDirection::Received, 10.0, false)));
        m.mechanic = Mechanic::Utility;
        assert_eq!(format_mit_magnitude(&m), "+10% healing received");
        m.heal_modifier = None;
        assert_eq!(format_mit_magnitude(&m), "Utility");
    }

    #[test]
    fn notes_for_a_potency_barrier() {
        let m = synthetic(Some(Barrier::potency(540.0)), None);
        assert_eq!(
            notes_of(&m),
            vec!["Shield size scales with the caster's Mind."]
        );
    }

    #[test]
    fn notes_for_a_caster_based_barrier() {
        let m = synthetic(Some(Barrier::max_hp_pct(10.0).from_caster()), None);
        assert_eq!(
            notes_of(&m),
            vec!["Shield is sized from the caster's max HP."]
        );
        let m = synthetic(Some(Barrier::max_hp_pct(10.0)), None);
        assert!(notes_of(&m).is_empty());
    }

    #[test]
    fn a_tank_potency_shield_reads_as_hp_once_the_caster_has_a_strength() {
        let mut m = synthetic(
            Some(
                Barrier::max_hp_pct(6.0)
                    .from_caster()
                    .with_tank_potency(400.0),
            ),
            None,
        );
        m.mitigation_per_type = MitPerType::with_all(10.0);
        assert_eq!(format_mit_magnitude(&m), "10% + 6% max-HP shield");
        assert_eq!(format_mit_magnitude_for(&m, None), "10% + 6% max-HP shield");
        assert_eq!(
            format_mit_magnitude_for(&m, Some(6_127.0)),
            "10% + 20,832 shield"
        );
    }

    #[test]
    fn notes_for_a_tank_potency_barrier() {
        let m = synthetic(
            Some(
                Barrier::max_hp_pct(6.0)
                    .from_caster()
                    .with_tank_potency(400.0),
            ),
            None,
        );
        assert_eq!(
            notes_of(&m),
            vec![
                "With a Strength on the slot: 400 potency x Strength x 0.0085. Without: 6% of max HP as an estimate."
            ]
        );
    }

    #[test]
    fn notes_for_a_barrier_with_its_own_lifetime() {
        let m = synthetic(Some(Barrier::potency(300.0).lasting(30.0)), None);
        assert!(notes_of(&m).contains(&"Shield lasts 30s.".to_string()));
        let m = synthetic(Some(Barrier::potency(300.0).lasting(7.5)), None);
        assert!(notes_of(&m).contains(&"Shield lasts 7.5s.".to_string()));
    }

    #[test]
    fn notes_for_healing_modifiers() {
        let received = synthetic(None, Some(heal(HealDirection::Received, 15.0, false)));
        assert_eq!(
            notes_of(&received),
            vec!["Potency shields applied to the recipient are larger."]
        );
        let received_gcd = synthetic(None, Some(heal(HealDirection::Received, 10.0, true)));
        assert_eq!(
            notes_of(&received_gcd),
            vec!["GCD potency shields applied to the recipient are larger."]
        );
        let given = synthetic(None, Some(heal(HealDirection::Given, 20.0, false)));
        assert_eq!(
            notes_of(&given),
            vec!["This healer's potency shields are larger."]
        );
        let given_gcd = synthetic(None, Some(heal(HealDirection::Given, 20.0, true)));
        assert_eq!(
            notes_of(&given_gcd),
            vec!["This healer's GCD potency shields are larger."]
        );
    }

    #[test]
    fn the_shared_slot_note_of_a_shield_group_says_a_newer_shield_replaces_the_earlier() {
        let mut m = synthetic(Some(Barrier::potency(540.0)), None);
        m.non_stacking_group = Some("galvanize".to_string());
        let notes = notes_of(&m);
        assert!(notes.contains(
            &"A newer shield of this kind replaces the earlier one on the same recipient."
                .to_string()
        ));
        assert!(!notes.iter().any(|n| n.starts_with("Only one copy")));
    }

    #[test]
    fn the_max_hp_buff_note_names_max_hp_shields_only() {
        let mut m = synthetic(None, None);
        m.max_hp_buff_pct = Some(20.0);
        assert!(notes_of(&m)
            .iter()
            .any(|n| n.contains("sizes any max-HP shield applied during it")));
    }

    #[test]
    fn notes_for_a_gcd_cast_skip_gated_children() {
        let mut m = synthetic(Some(Barrier::potency(540.0)), None);
        m.gcd = true;
        m.cooldown_seconds = 2.5;
        assert!(notes_of(&m)
            .contains(&"Cast on the global cooldown: recasts need 2.5s between them.".to_string()));
        m.gated_by = Some("test.parent".to_string());
        assert!(!notes_of(&m)
            .iter()
            .any(|n| n.starts_with("Cast on the global")));
    }

    // ─── effective values of an instance ─────────────────────────────────────

    fn overridable_type(tank_buster: Option<TankBuster>) -> BossAbilityType {
        BossAbilityType {
            id: "t".into(),
            name: "Hit".into(),
            base_damage: 1000.0,
            damage_type: DamageType::Magical,
            target_pattern: if tank_buster.is_some() {
                TargetPattern::Targeted
            } else {
                TargetPattern::Raidwide
            },
            boss_targetable: true,
            description: None,
            tank_buster,
            alias: None,
            multi_hit: None,
        }
    }

    fn with_overrides(overrides: BossInstanceOverrides) -> BossAbilityInstance {
        BossAbilityInstance {
            overrides,
            ..Default::default()
        }
    }

    #[test]
    fn no_overrides_resolve_to_the_type_and_borrow_it() {
        let ty = overridable_type(None);
        let inst = BossAbilityInstance::default();
        assert!(matches!(effective_type(&inst, &ty), Cow::Borrowed(_)));
        assert_eq!(
            resolve_boss_ability(&inst, &ty),
            ResolvedBossAbility {
                damage: 1000.0,
                target_pattern: TargetPattern::Raidwide,
                damage_type: DamageType::Magical,
                boss_targetable: true,
                all_tanks: false,
            }
        );
    }

    #[test]
    fn overrides_replace_each_value_they_set() {
        let ty = overridable_type(None);
        let inst = with_overrides(BossInstanceOverrides {
            base_damage: Some(5.0),
            damage_type: Some(DamageType::Physical),
            target_pattern: Some(TargetPattern::Stack),
            boss_targetable: Some(false),
            // Not a tank buster: ignored.
            all_tanks: Some(true),
        });
        let eff = effective_type(&inst, &ty);
        assert_eq!(
            (
                eff.base_damage,
                eff.damage_type,
                eff.target_pattern,
                eff.boss_targetable,
                eff.tank_buster
            ),
            (5.0, DamageType::Physical, TargetPattern::Stack, false, None)
        );
        assert!(!resolve_boss_ability(&inst, &ty).all_tanks);
    }

    #[test]
    fn a_buster_takes_all_tanks_but_never_a_raidwide_pattern() {
        let ty = overridable_type(Some(TankBuster::DEFAULT));
        assert!(resolve_boss_ability(&BossAbilityInstance::default(), &ty).all_tanks);
        let inst = with_overrides(BossInstanceOverrides {
            target_pattern: Some(TargetPattern::Raidwide),
            all_tanks: Some(false),
            ..Default::default()
        });
        let r = resolve_boss_ability(&inst, &ty);
        assert_eq!(r.target_pattern, TargetPattern::Targeted);
        assert!(!r.all_tanks);
    }
}
