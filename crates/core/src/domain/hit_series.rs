//! Multi-hit placements: one boss ability instance that owns several hits (see
//! [`HitSeries`]). Everything that evaluates hits reads the flattened form from
//! [`flat_hits`] / [`hits_of`]: one plain instance per hit, carrying the hit's own
//! id, effect time, overrides (the hit's over the placement's) and label. A plain
//! placement flattens to itself, so a flattened list flattens to itself again.

use std::borrow::Cow;
use std::cmp::Ordering;

use super::types::{
    BossAbilityInstance, BossAbilityType, BossInstanceOverrides, HitSeries, SeriesHit,
    MAX_TANK_BUSTER_HITS,
};
use crate::util::format_number;

/// Seconds after the placement's effect time at which hit `index` lands.
pub fn hit_offset(series: &HitSeries, index: usize) -> f64 {
    if index == 0 {
        return 0.0;
    }
    series
        .hits
        .get(index)
        .and_then(|h| h.offset_sec)
        .unwrap_or(index as f64 * series.hit_spacing_sec)
}

/// The overrides of one hit: the hit's own value where it sets one, else the
/// placement's.
pub fn merge_overrides(
    placement: &BossInstanceOverrides,
    hit: &BossInstanceOverrides,
) -> BossInstanceOverrides {
    BossInstanceOverrides {
        base_damage: hit.base_damage.or(placement.base_damage),
        damage_type: hit.damage_type.or(placement.damage_type),
        target_pattern: hit.target_pattern.or(placement.target_pattern),
        boss_targetable: hit.boss_targetable.or(placement.boss_targetable),
        all_tanks: hit.all_tanks.or(placement.all_tanks),
    }
}

/// How many hits the placement lands: 1 for a plain one.
pub fn hit_count(instance: &BossAbilityInstance) -> usize {
    instance.series.as_ref().map_or(1, |s| s.hits.len().max(1))
}

/// Hit `index` of a series placement as a plain instance.
fn flat_hit(
    instance: &BossAbilityInstance,
    series: &HitSeries,
    index: usize,
) -> BossAbilityInstance {
    let hit = &series.hits[index];
    BossAbilityInstance {
        id: if index == 0 {
            instance.id.clone()
        } else {
            hit.id.clone()
        },
        type_id: instance.type_id.clone(),
        effect_time: instance.effect_time + hit_offset(series, index),
        target_slot_ids: hit
            .target_slot_ids
            .clone()
            .unwrap_or_else(|| instance.target_slot_ids.clone()),
        no_full_heal_slot_ids: hit.no_full_heal_slot_ids.clone(),
        observed_damage: if index == 0 {
            instance.observed_damage.clone()
        } else {
            Vec::new()
        },
        overrides: merge_overrides(&instance.overrides, &hit.overrides),
        label: hit.label.clone().or_else(|| instance.label.clone()),
        series: None,
    }
}

/// The hits of one placement, in order, each as a plain instance (`series` is
/// `None`). A plain placement is its own single hit.
pub fn hits_of(instance: &BossAbilityInstance) -> Vec<BossAbilityInstance> {
    match &instance.series {
        Some(series) if !series.hits.is_empty() => (0..series.hits.len())
            .map(|i| flat_hit(instance, series, i))
            .collect(),
        _ => vec![BossAbilityInstance {
            series: None,
            ..instance.clone()
        }],
    }
}

/// Every hit of `instances`, in order, a series expanded in place. Borrows the
/// input when it holds no series (the common case, and any already flat list).
pub fn flat_hits(instances: &[BossAbilityInstance]) -> Cow<'_, [BossAbilityInstance]> {
    if instances.iter().all(|i| i.series.is_none()) {
        return Cow::Borrowed(instances);
    }
    Cow::Owned(instances.iter().flat_map(hits_of).collect())
}

/// The order of two hits wherever a cast meets the first hit it covers: by effect
/// time, and at the same time a tank buster first, so a tank's personal cooldown
/// is applied to the buster before the party damage of that second. Equal hits
/// compare equal, so a stable sort keeps their input order. `types` are the
/// timeline's ability types; a hit whose type is unknown is not a tank buster.
pub fn hit_order(
    a: &BossAbilityInstance,
    b: &BossAbilityInstance,
    types: &[BossAbilityType],
) -> Ordering {
    a.effect_time.total_cmp(&b.effect_time).then_with(|| {
        let is_buster = |hit: &BossAbilityInstance| {
            types
                .iter()
                .any(|t| t.id == hit.type_id && t.tank_buster.is_some())
        };
        is_buster(b).cmp(&is_buster(a))
    })
}

/// Every hit of `instances` (see [`flat_hits`]) in [`hit_order`].
pub fn ordered_hits(
    instances: &[BossAbilityInstance],
    types: &[BossAbilityType],
) -> Vec<BossAbilityInstance> {
    let mut hits = flat_hits(instances).into_owned();
    hits.sort_by(|a, b| hit_order(a, b, types));
    hits
}

/// Where a hit id lives: the placement that owns it and the hit's index in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitRef<'a> {
    pub instance: &'a BossAbilityInstance,
    /// Index of the placement in the list searched.
    pub instance_index: usize,
    /// 0 for a plain placement and for the first hit of a series.
    pub hit_index: usize,
}

/// Finds the placement owning `id`, which may be a placement id (hit 0) or the id
/// of a later hit of a series.
pub fn find_hit<'a>(instances: &'a [BossAbilityInstance], id: &str) -> Option<HitRef<'a>> {
    instances
        .iter()
        .enumerate()
        .find_map(|(instance_index, inst)| {
            let hit_index = if inst.id == id {
                Some(0)
            } else {
                inst.series
                    .as_ref()
                    .and_then(|s| s.hits.iter().skip(1).position(|h| h.id == id))
                    .map(|p| p + 1)
            }?;
            Some(HitRef {
                instance: inst,
                instance_index,
                hit_index,
            })
        })
}

/// What a UI needs to show a series as one entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeriesShape {
    pub hits: usize,
    pub hit_spacing_sec: f64,
    /// Every hit lands at its index x spacing (no hit has an offset of its own).
    pub regular: bool,
    /// Seconds from the first hit to the last.
    pub span_sec: f64,
}

/// The shape of a series placement; `None` for a plain one.
pub fn series_shape(instance: &BossAbilityInstance) -> Option<SeriesShape> {
    let series = instance.series.as_ref().filter(|s| s.hits.len() > 1)?;
    let span_sec = (0..series.hits.len())
        .map(|i| hit_offset(series, i))
        .fold(0.0, f64::max);
    Some(SeriesShape {
        hits: series.hits.len(),
        hit_spacing_sec: series.hit_spacing_sec,
        regular: series.hits.iter().all(|h| h.offset_sec.is_none()),
        span_sec,
    })
}

/// `3 hits every 2s`, or `3 hits` when the hits are not evenly spaced.
pub fn series_summary(shape: &SeriesShape) -> String {
    if shape.regular {
        format!(
            "{} hits every {}s",
            shape.hits,
            format_number(shape.hit_spacing_sec)
        )
    } else {
        format!("{} hits", shape.hits)
    }
}

/// Seconds from the placement's effect time to its last hit (0 for a plain one).
pub fn last_hit_offset(instance: &BossAbilityInstance) -> f64 {
    series_shape(instance).map_or(0.0, |s| s.span_sec)
}

/// Turns a series of one hit back into a plain placement: the hit's overrides,
/// label and no-full-heal slots move onto the placement.
fn collapse_series(instance: &mut BossAbilityInstance) {
    let Some(series) = instance.series.take() else {
        return;
    };
    if let Some(first) = series.hits.into_iter().next() {
        instance.overrides = merge_overrides(&instance.overrides, &first.overrides);
        if first.label.is_some() {
            instance.label = first.label;
        }
        instance.no_full_heal_slot_ids = first.no_full_heal_slot_ids;
        if let Some(targets) = first.target_slot_ids {
            instance.target_slot_ids = targets;
        }
    }
}

/// Sets the number of hits of a placement to `hits` (`1..=MAX_TANK_BUSTER_HITS`).
/// New hits follow the spacing (`spacing_sec` for a placement that had no series)
/// and take fresh ids from `new_id`; hits that would land after `end` are not added.
/// Shrinking drops the last hits; one hit left makes the placement plain again.
pub fn resize_series(
    instance: &mut BossAbilityInstance,
    hits: u8,
    spacing_sec: f64,
    end: f64,
    mut new_id: impl FnMut() -> String,
) {
    let wanted = usize::from(hits.clamp(1, MAX_TANK_BUSTER_HITS));
    if instance.series.is_none() {
        if wanted < 2 {
            return;
        }
        instance.series = Some(HitSeries {
            hit_spacing_sec: spacing_sec,
            hits: vec![SeriesHit {
                id: instance.id.clone(),
                no_full_heal_slot_ids: std::mem::take(&mut instance.no_full_heal_slot_ids),
                ..SeriesHit::default()
            }],
        });
    }
    let effect_time = instance.effect_time;
    if let Some(series) = instance.series.as_mut() {
        series.hits.truncate(wanted);
        while series.hits.len() < wanted {
            let offset = series.hits.len() as f64 * series.hit_spacing_sec;
            if effect_time + offset > end {
                break;
            }
            series.hits.push(SeriesHit {
                id: new_id(),
                ..SeriesHit::default()
            });
        }
    }
    if hit_count(instance) < 2 {
        collapse_series(instance);
    }
}

/// Drops the hits of a series that land after `end`; one hit left makes the
/// placement plain again. A plain placement is left as it is.
pub fn trim_series_to(instance: &mut BossAbilityInstance, end: f64) {
    let effect_time = instance.effect_time;
    let Some(series) = instance.series.as_mut() else {
        return;
    };
    let keep: Vec<bool> = (0..series.hits.len())
        .map(|i| i == 0 || effect_time + hit_offset(series, i) <= end)
        .collect();
    if keep.iter().all(|k| *k) {
        return;
    }
    let spacing = series.hit_spacing_sec;
    // Hits that keep spacing-derived times must not move when an earlier one goes,
    // so every survivor pins its current offset first.
    let pinned: Vec<Option<f64>> = (0..series.hits.len())
        .map(|i| {
            let derived = i as f64 * spacing;
            series.hits[i].offset_sec.or(Some(derived))
        })
        .collect();
    let mut i = 0;
    series.hits.retain_mut(|h| {
        let index = i;
        i += 1;
        if index > 0 {
            let new_index = keep[..index].iter().filter(|k| **k).count();
            let derived = new_index as f64 * spacing;
            h.offset_sec = pinned[index].filter(|o| *o != derived);
        }
        keep[index]
    });
    if series.hits.len() < 2 {
        collapse_series(instance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{DamageType, TargetPattern};

    fn series_instance(hits: usize, spacing: f64) -> BossAbilityInstance {
        BossAbilityInstance {
            id: "p".into(),
            type_id: "t".into(),
            effect_time: 10.0,
            target_slot_ids: vec!["s0".into()],
            overrides: BossInstanceOverrides {
                base_damage: Some(500.0),
                damage_type: Some(DamageType::Physical),
                ..Default::default()
            },
            series: Some(HitSeries {
                hit_spacing_sec: spacing,
                hits: (0..hits)
                    .map(|i| SeriesHit {
                        id: if i == 0 { "p".into() } else { format!("p{i}") },
                        ..Default::default()
                    })
                    .collect(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_plain_placement_is_its_own_hit_and_a_flat_list_is_borrowed() {
        let plain = BossAbilityInstance {
            id: "a".into(),
            effect_time: 5.0,
            ..Default::default()
        };
        assert_eq!(hits_of(&plain), vec![plain.clone()]);
        let list = vec![plain];
        assert!(matches!(flat_hits(&list), Cow::Borrowed(_)));
        assert!(series_shape(&list[0]).is_none());
        assert_eq!(hit_count(&list[0]), 1);
    }

    #[test]
    fn a_series_flattens_to_spaced_hits_with_merged_overrides() {
        let mut inst = series_instance(3, 3.0);
        let s = inst.series.as_mut().unwrap();
        s.hits[1].overrides.base_damage = Some(900.0);
        s.hits[1].label = Some("Second".into());
        s.hits[2].offset_sec = Some(7.0);
        s.hits[2].overrides.target_pattern = Some(TargetPattern::Stack);
        let hits = hits_of(&inst);
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["p", "p1", "p2"]);
        let times: Vec<f64> = hits.iter().map(|h| h.effect_time).collect();
        assert_eq!(times, [10.0, 13.0, 17.0]);
        assert_eq!(hits[0].overrides.base_damage, Some(500.0));
        assert_eq!(hits[1].overrides.base_damage, Some(900.0));
        assert_eq!(hits[1].overrides.damage_type, Some(DamageType::Physical));
        assert_eq!(hits[2].overrides.target_pattern, Some(TargetPattern::Stack));
        assert_eq!(hits[1].label.as_deref(), Some("Second"));
        assert!(hits
            .iter()
            .all(|h| h.series.is_none() && h.target_slot_ids == ["s0"]));
        let flat = flat_hits(std::slice::from_ref(&inst)).into_owned();
        assert_eq!(flat, hits);
        assert_eq!(flat_hits(&flat).len(), 3);
    }

    #[test]
    fn a_hit_with_its_own_targets_lands_on_them() {
        let mut inst = series_instance(3, 3.0);
        inst.series.as_mut().unwrap().hits[2].target_slot_ids = Some(vec!["s5".into()]);
        let targets: Vec<Vec<String>> = hits_of(&inst)
            .into_iter()
            .map(|h| h.target_slot_ids)
            .collect();
        assert_eq!(targets, [vec!["s0"], vec!["s0"], vec!["s5"]]);
    }

    #[test]
    fn collapsing_keeps_the_first_hits_own_targets() {
        let mut inst = series_instance(2, 3.0);
        inst.series.as_mut().unwrap().hits[0].target_slot_ids = Some(vec!["s3".into()]);
        resize_series(&mut inst, 1, 3.0, 100.0, String::new);
        assert!(inst.series.is_none());
        assert_eq!(inst.target_slot_ids, ["s3"]);
    }

    #[test]
    fn a_tank_buster_comes_first_among_hits_of_the_same_second() {
        use crate::domain::types::TankBuster;
        let ty = |id: &str, tank_buster: Option<TankBuster>| BossAbilityType {
            id: id.into(),
            name: id.into(),
            base_damage: 0.0,
            damage_type: DamageType::Magical,
            target_pattern: TargetPattern::Raidwide,
            boss_targetable: true,
            description: None,
            tank_buster,
            alias: None,
            multi_hit: None,
        };
        let types = vec![ty("aoe", None), ty("tb", Some(TankBuster::DEFAULT))];
        let hit = |id: &str, type_id: &str, t: f64| BossAbilityInstance {
            id: id.into(),
            type_id: type_id.into(),
            effect_time: t,
            ..Default::default()
        };
        let list = vec![
            hit("a1", "aoe", 10.0),
            hit("a2", "aoe", 10.0),
            hit("b", "tb", 10.0),
            hit("early", "aoe", 5.0),
            hit("later-b", "tb", 12.0),
        ];
        let ids: Vec<String> = ordered_hits(&list, &types)
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, ["early", "b", "a1", "a2", "later-b"]);
        assert_eq!(hit_order(&list[0], &list[1], &types), Ordering::Equal);
        assert_eq!(hit_order(&list[2], &list[0], &types), Ordering::Less);
        assert_eq!(hit_order(&list[4], &list[0], &types), Ordering::Greater);
    }

    #[test]
    fn find_hit_resolves_placement_and_child_ids() {
        let list = vec![
            BossAbilityInstance {
                id: "x".into(),
                ..Default::default()
            },
            series_instance(3, 2.0),
        ];
        let r = find_hit(&list, "p2").unwrap();
        assert_eq!((r.instance_index, r.hit_index), (1, 2));
        let r = find_hit(&list, "p").unwrap();
        assert_eq!((r.instance_index, r.hit_index), (1, 0));
        assert_eq!(find_hit(&list, "x").unwrap().instance_index, 0);
        assert!(find_hit(&list, "nope").is_none());
    }

    #[test]
    fn the_shape_reports_count_spacing_and_regularity() {
        let mut inst = series_instance(3, 3.0);
        let shape = series_shape(&inst).unwrap();
        assert_eq!((shape.hits, shape.regular, shape.span_sec), (3, true, 6.0));
        assert_eq!(series_summary(&shape), "3 hits every 3s");
        inst.series.as_mut().unwrap().hits[2].offset_sec = Some(10.0);
        let shape = series_shape(&inst).unwrap();
        assert!(!shape.regular);
        assert_eq!(shape.span_sec, 10.0);
        assert_eq!(series_summary(&shape), "3 hits");
        assert_eq!(last_hit_offset(&inst), 10.0);
    }

    #[test]
    fn resizing_grows_within_the_end_and_collapses_at_one_hit() {
        let mut inst = BossAbilityInstance {
            id: "p".into(),
            effect_time: 10.0,
            no_full_heal_slot_ids: vec!["s1".into()],
            ..Default::default()
        };
        let mut n = 0;
        let mut ids = || {
            n += 1;
            format!("n{n}")
        };
        resize_series(&mut inst, 4, 5.0, 22.0, &mut ids);
        let s = inst.series.as_ref().unwrap();
        // 10, 15, 20 fit; 25 is past the end.
        assert_eq!(s.hits.len(), 3);
        assert_eq!(s.hits[0].id, "p");
        assert_eq!(s.hits[0].no_full_heal_slot_ids, ["s1"]);
        assert!(inst.no_full_heal_slot_ids.is_empty());
        inst.series.as_mut().unwrap().hits[0].label = Some("First".into());
        resize_series(&mut inst, 1, 5.0, 22.0, &mut ids);
        assert!(inst.series.is_none());
        assert_eq!(inst.no_full_heal_slot_ids, ["s1"]);
        assert_eq!(inst.label.as_deref(), Some("First"));
    }

    #[test]
    fn trimming_keeps_survivor_times_and_collapses_a_lone_hit() {
        let mut inst = series_instance(4, 3.0);
        trim_series_to(&mut inst, 17.0);
        let times: Vec<f64> = hits_of(&inst).iter().map(|h| h.effect_time).collect();
        assert_eq!(times, [10.0, 13.0, 16.0]);
        assert!(series_shape(&inst).unwrap().regular);
        trim_series_to(&mut inst, 11.0);
        assert!(inst.series.is_none());
        assert_eq!(inst.overrides.base_damage, Some(500.0));
    }
}
