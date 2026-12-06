//! Pure computations behind the per-player damage chips and lane labels.
//!
//! | Function | What |
//! |---|---|
//! | [`player_damage_marks`] | one mark per effect_time touching a slot, contextual lethal, no-full-heal flag suppression on the earliest chip |
//! | [`chip_variant`], [`chip_fractions`] | border variant, HP / missing / shield bar fractions |
//! | [`chip_title`] | tooltip |
//! | [`format_damage`] | chip label |
//! | [`chip_left_px`] | chip x |
//! | [`slot_label`], [`slot_group_label`] | lane label |
//!
//! Slot mits in lane order come from `logic::mit_lane_order::ordered_slot_mits`.
//! Clicking a chip calls `TimelineStore::toggle_chip_no_full_heal(effect_time,
//! slot_id)`; chips only render for non-unset slots.

use super::number_format::{format_fixed, to_locale_string};
use crate::domain::damage::DamageByTime;
use crate::domain::hit_series::flat_hits;
use crate::domain::types::{round_half_up, BossAbilityInstance, JobOrUnset, PlayerSlot};
use crate::util::format_number;

#[derive(Clone, Debug, PartialEq)]
pub struct DamageMark {
    /// `"t-{effect_time}"`.
    pub id: String,
    pub effect_time: f64,
    pub damage: f64,
    pub hp_after: f64,
    /// HP entering this chip: the cap for a Full heal chip, the Carried HP for a
    /// no-Full-heal chip. Drives the contextual Lethal test and the tooltip.
    pub hp_before: f64,
    pub shields_after: f64,
    pub max_hp: f64,
    pub lethal: bool,
    /// The slot is marked no-Full-heal for this chip (chains to the prior chip).
    /// Suppressed on the player's earliest chip: it has no predecessor, so the flag
    /// is inert (matches the engine fold's first-chip handling).
    pub no_full_heal: bool,
}

/// Per-player damage marks: one entry per effect_time that touches this player, with
/// damages summed across every boss hit landing at that second. Drives both the chip
/// bar and the vertical guide lines. `max_hp` is the engine-provided buffed cap at
/// this instant, not `slot.hp`, so max-HP buffs (Thrill, Protraction, Great Nebula)
/// widen lethality and resize the HP fill correctly. `lethal` is contextual and comes
/// from the engine's fold: damage >= entering HP, which reduces to >= max HP for an
/// unmarked (Full heal) chip, unless a death-trigger window keeps the player alive.
///
/// `slot_index` indexes the roster (0..8); `slot_id` is `roster[slot_index].id`.
pub fn player_damage_marks(
    damage_by_time: &DamageByTime,
    slot_index: usize,
    boss_instances: &[BossAbilityInstance],
    slot_id: Option<&str>,
) -> Vec<DamageMark> {
    let mut marks: Vec<DamageMark> = Vec::new();
    let mut min_time = f64::INFINITY;
    // Effect times of the boss instances that flag this slot no-Full-heal: usually a
    // handful, so each chip checks them instead of every boss instance.
    let flagged_times: Vec<f64> = match slot_id {
        Some(sid) => flat_hits(boss_instances)
            .iter()
            .filter(|b| b.no_full_heal_slot_ids.iter().any(|x| x == sid))
            .map(|b| b.effect_time)
            .collect(),
        None => Vec::new(),
    };
    for (t, results) in damage_by_time.iter() {
        let Some(Some(r)) = results.get(slot_index) else {
            continue;
        };
        if t < min_time {
            min_time = t;
        }
        let raw_flag = flagged_times.contains(&t);
        marks.push(DamageMark {
            id: format!("t-{}", format_number(t)),
            effect_time: t,
            damage: r.damage_taken_to_hp,
            hp_after: r.hp_after,
            hp_before: r.hp_before,
            shields_after: r.active_shields_after,
            max_hp: r.max_hp,
            lethal: r.lethal,
            no_full_heal: raw_flag,
        });
    }
    // The earliest chip has no predecessor: its flag never carries, so don't chain a
    // glyph onto it.
    for m in &mut marks {
        if m.effect_time == min_time {
            m.no_full_heal = false;
        }
    }
    marks
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipVariant {
    /// Zero damage.
    Zero,
    /// Lethal damage.
    Lethal,
    Normal,
}

/// Border-colour variant. No-Full-heal (`mark.no_full_heal`) is an independent
/// visual channel (dashed border + violet glow) layered on top of it, so a carried
/// chip composes with lethal/zero.
pub fn chip_variant(mark: &DamageMark) -> ChipVariant {
    if mark.damage == 0.0 {
        ChipVariant::Zero
    } else if mark.lethal {
        ChipVariant::Lethal
    } else {
        ChipVariant::Normal
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChipFractions {
    pub hp: f64,
    pub missing: f64,
    pub shield: f64,
}

/// Chip width is uniform across all players (`CHIP_BAR_PX`): segments are
/// percentage fills (0..=1 here; the view multiplies by 100), so a tank's chip and a
/// caster's chip are the same physical size and the bar segments speak in fractions
/// of each player's own max HP. The shield segment renders only when `> 0`.
pub fn chip_fractions(mark: &DamageMark) -> ChipFractions {
    let hp = if mark.max_hp > 0.0 {
        mark.hp_after / mark.max_hp
    } else {
        0.0
    };
    let missing = (1.0 - hp).max(0.0);
    let shield = if mark.max_hp > 0.0 {
        1.0_f64.min(mark.shields_after / mark.max_hp)
    } else {
        0.0
    };
    ChipFractions {
        hp,
        missing,
        shield,
    }
}

/// The rounded damage with thousands separators.
fn rounded_locale(n: f64) -> String {
    to_locale_string(round_half_up(n))
}

/// Chip tooltip.
pub fn chip_title(mark: &DamageMark) -> String {
    if mark.damage == 0.0 {
        return "Fully mitigated (no damage to HP)".to_string();
    }
    let mut s = format!(
        "{} damage · HP {} / {}",
        rounded_locale(mark.damage),
        rounded_locale(mark.hp_after),
        to_locale_string(mark.max_hp)
    );
    if mark.no_full_heal {
        s.push_str(&format!(
            " · entering HP {} (no full heal)",
            rounded_locale(mark.hp_before)
        ));
    }
    if mark.shields_after > 0.0 {
        s.push_str(&format!(" · shield {}", rounded_locale(mark.shields_after)));
    }
    s
}

/// Chip label: `>= 10000` shows one-decimal thousands (`12.5k`), else the rounded
/// integer.
pub fn format_damage(n: f64) -> String {
    if n >= 10_000.0 {
        return format!("{}k", format_fixed(n / 1000.0, 1));
    }
    format_number(round_half_up(n))
}

/// x of the chip's left edge.
pub fn chip_left_px(mark: &DamageMark, start_sec: f64, px_per_sec: f64) -> f64 {
    (mark.effect_time - start_sec) * px_per_sec
}

/// Lane / chip-row label: `name_label`, else "Unset" for an unset slot, else the job.
pub fn slot_label(slot: &PlayerSlot) -> String {
    match (&slot.name_label, slot.job) {
        (Some(l), _) => l.clone(),
        (None, JobOrUnset::Unset) => "Unset".to_string(),
        (None, job) => job.as_str().to_string(),
    }
}

/// Mit group label: `name_label`, else the job (an unset slot never reaches it: it
/// has no sub-lanes).
pub fn slot_group_label(slot: &PlayerSlot) -> String {
    slot.name_label
        .clone()
        .unwrap_or_else(|| slot.job.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::Job;

    fn mark(damage: f64, hp_after: f64, hp_before: f64, shields: f64, max_hp: f64) -> DamageMark {
        DamageMark {
            id: "t-1".into(),
            effect_time: 1.0,
            damage,
            hp_after,
            hp_before,
            shields_after: shields,
            max_hp,
            lethal: damage >= hp_before,
            no_full_heal: false,
        }
    }

    #[test]
    fn format_damage_switches_to_k_at_ten_thousand() {
        assert_eq!(format_damage(0.0), "0");
        assert_eq!(format_damage(9_999.4), "9999");
        assert_eq!(format_damage(9_999.5), "10000");
        assert_eq!(format_damage(10_000.0), "10.0k");
        assert_eq!(format_damage(12_345.0), "12.3k");
        assert_eq!(format_damage(12_250.0), "12.3k"); // exact tie: rounds up
        assert_eq!(format_damage(12_350.0), "12.3k"); // 12.35 is below the tie in binary
    }

    #[test]
    fn variant_and_fractions() {
        assert_eq!(
            chip_variant(&mark(0.0, 100.0, 100.0, 0.0, 100.0)),
            ChipVariant::Zero
        );
        assert_eq!(
            chip_variant(&mark(100.0, 0.0, 100.0, 0.0, 100.0)),
            ChipVariant::Lethal
        );
        assert_eq!(
            chip_variant(&mark(10.0, 90.0, 100.0, 0.0, 100.0)),
            ChipVariant::Normal
        );
        let f = chip_fractions(&mark(25_000.0, 75_000.0, 100_000.0, 150_000.0, 100_000.0));
        assert_eq!(f.hp, 0.75);
        assert_eq!(f.missing, 0.25);
        assert_eq!(f.shield, 1.0); // capped
        let f = chip_fractions(&mark(0.0, 5.0, 5.0, 3.0, 0.0));
        assert_eq!((f.hp, f.missing, f.shield), (0.0, 1.0, 0.0));
        // hp above max (buff expired) never yields negative missing
        assert_eq!(
            chip_fractions(&mark(0.0, 120.0, 120.0, 0.0, 100.0)).missing,
            0.0
        );
    }

    #[test]
    fn tooltips() {
        assert_eq!(
            chip_title(&mark(0.0, 100.0, 100.0, 0.0, 100.0)),
            "Fully mitigated (no damage to HP)"
        );
        assert_eq!(
            chip_title(&mark(12_345.6, 87_654.4, 100_000.0, 0.0, 100_000.0)),
            "12,346 damage · HP 87,654 / 100,000"
        );
        let mut m = mark(5_000.0, 45_000.0, 50_000.0, 1_234.0, 100_000.0);
        m.no_full_heal = true;
        assert_eq!(
            chip_title(&m),
            "5,000 damage · HP 45,000 / 100,000 · entering HP 50,000 (no full heal) · shield 1,234"
        );
    }

    #[test]
    fn labels() {
        let mut s = PlayerSlot::new("a", Job::PLD);
        assert_eq!(slot_label(&s), "PLD");
        s.name_label = Some("Tanky".into());
        assert_eq!(slot_label(&s), "Tanky");
        assert_eq!(slot_group_label(&s), "Tanky");
        let u = PlayerSlot::new("b", JobOrUnset::Unset);
        assert_eq!(slot_label(&u), "Unset");
        assert_eq!(slot_group_label(&u), "unset");
    }

    #[test]
    fn marks_come_from_the_damage_timeline_and_suppress_the_first_flag() {
        use crate::domain::job_hp::JobHpDefaults;
        use crate::domain::types::{DamageType, TargetPattern};
        use crate::state::evaluation::EvaluationCache;
        use crate::state::timeline_store::{BossInstanceInput, BossTypeInput, TimelineStore};

        let mut store = TimelineStore::new();
        store.new_timeline("t");
        store.set_slot_job(0, Job::DRK.into(), &JobHpDefaults::default());
        let ty = store
            .add_boss_ability_type(BossTypeInput {
                name: "Cleave".into(),
                base_damage: 30_000.0,
                damage_type: DamageType::Physical,
                target_pattern: TargetPattern::Raidwide,
                boss_targetable: true,
                tank_buster: None,
                description: None,
                alias: None,
                multi_hit: None,
            })
            .expect("type");
        for t in [30.0, 40.0] {
            store
                .add_boss_ability_instance(BossInstanceInput {
                    type_id: ty.clone(),
                    effect_time: t,
                    target_slot_ids: vec![],
                    ..Default::default()
                })
                .expect("instance");
        }
        let slot_id = store
            .timeline()
            .map(|t| t.roster[0].id.clone())
            .expect("tl");
        // Flag both chips no-full-heal; the earliest must be reported unflagged.
        store.toggle_chip_no_full_heal(30.0, &slot_id);
        store.toggle_chip_no_full_heal(40.0, &slot_id);

        let mut cache = EvaluationCache::new();
        let eval = cache.get(store.timeline());
        let tl = store.timeline().cloned().expect("tl");
        let marks = player_damage_marks(
            &eval.damage_by_time,
            0,
            &tl.boss_ability_instances,
            Some(&slot_id),
        );
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].id, "t-30");
        assert_eq!(marks[1].id, "t-40");
        assert_eq!(marks[0].damage, 24_000.0); // DRK: Tank Mastery trims the 30k hit
        assert!(!marks[0].lethal);
        assert!(!marks[0].no_full_heal, "earliest chip has no predecessor");
        assert!(marks[1].no_full_heal);
    }
}
