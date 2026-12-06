//! The pure Share -> Discord markdown renderer.
//! Turns pre-resolved timeline scalars + a Slice + Share options into the
//! copy/paste-ready Discord-flavored digest: a per-Boss-ability list grouped by
//! Phase, listing which mitigations are present on each hit and who presses them.
//! The single source of truth for the output text.
//!
//! It takes pre-resolved scalars and uses no domain engine: only the Simple-view
//! presence projection ([`project_instances_to_hits`]) and the small pure time
//! formatter ([`seconds_to_timecode`]), so the digest and the grid can never disagree
//! about presence. The caller resolves slots/rows/mits at the seam before calling.
//!
//! Presence here is TEMPORAL ONLY (active window contains the hit time): the same
//! test the Simple view's Cell uses, not the full `coverage()` check.

use std::collections::{HashMap, HashSet};

use super::number_format::{format_fixed, parse_number_literal};
use super::simple_grid_projection::{project_instances_to_hits, ProjectionInput};
use super::timeline_constants::seconds_to_timecode;
use crate::util::format_number;

pub use crate::prefs::share_options::{ShareAttribution, ShareOptions};

/// One boss instance, pre-resolved + pre-sorted (effect_time asc, insertion-order
/// tiebreak) by the caller. The renderer does not re-sort.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareRow {
    pub effect_time: f64,
    /// Type name (raw; escaped inside the renderer).
    pub name: String,
    /// Enum value (`DamageType::as_str()`): safe, not escaped.
    pub damage_type: String,
    /// Enum value (`TargetPattern::as_str()`): safe, not escaped.
    pub target_pattern: String,
    /// What each person takes before mitigation (a stack's already split).
    pub base_damage: f64,
    /// A multi-hit ability's count and interval, or the hit's place in it (`1/3`).
    pub series_note: Option<String>,
    /// For a later hit of a multi-hit ability: the row of its first hit. Unless every
    /// hit is listed, the later hits are left out and their mitigation moves there.
    pub folds_into: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareSlot {
    pub id: String,
    /// Job enum value (`JobOrUnset::as_str()`): safe, not escaped.
    pub job: String,
    pub name_label: Option<String>,
}

/// One mit instance bound to a slot, with its resolved active duration.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareMit {
    pub slot_id: String,
    /// Name of the mit's form (the type's when it has none).
    pub name: String,
    /// Appended to the escaped name as it is, e.g. ` (until 1:12)` (empty for none).
    pub note: String,
    pub effect_time: f64,
    pub duration_sec: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhaseBoundary {
    pub start_time: f64,
    /// `"P2"` / `"I1"`: the phase's kind and its number among phases of that kind.
    pub label: String,
    pub name: String,
}

/// The resolved slice (an unset bound -> 0 / fight end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShareSlice {
    pub from_sec: f64,
    pub to_sec: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareInput {
    pub fight_name: String,
    pub boss_name: String,
    pub fight_duration_sec: f64,
    /// Ordered; empty = no phases.
    pub phase_boundaries: Vec<PhaseBoundary>,
    /// Displayed slots, in roster order.
    pub slots: Vec<ShareSlot>,
    /// All boss instances, effect_time asc + insertion tiebreak.
    pub rows: Vec<ShareRow>,
    /// All mits on displayed slots.
    pub mits: Vec<ShareMit>,
    pub slice: ShareSlice,
    pub options: ShareOptions,
}

/// Backslash-escape Discord-special chars in user-authored strings, plus a leading
/// `#`/`>` (header / quote at line start). Enum values (damage type, target pattern,
/// job) are never passed through this: they are safe by construction.
pub fn escape_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '~' | '|') {
            out.push('\\');
        }
        out.push(c);
    }
    if out.starts_with(['#', '>']) {
        out.insert(0, '\\');
    }
    out
}

/// k-suffix damage formatter: whole thousands
/// render bare (80000 -> "80k"), non-round values get one decimal (81500 ->
/// "81.5k"), sub-1000 values fall back to the raw integer rather than "0.x k".
fn format_damage_k(n: f64) -> String {
    if n < 1000.0 {
        return format_number(n);
    }
    let k = n / 1000.0;
    let shown = if k.is_finite() && k.fract() == 0.0 {
        k
    } else {
        parse_number_literal(&format_fixed(k, 1))
    };
    format!("{}k", format_number(shown))
}

/// The parenthetical attribution label per the attribution mode. `None_` drops the
/// label entirely (the caller emits the mit name with no parens). Name/Both fall back
/// to job when the slot has no label; name labels are escaped (jobs are not).
fn attribution_label(slot: &ShareSlot, mode: ShareAttribution) -> String {
    if mode == ShareAttribution::None_ {
        return String::new();
    }
    let Some(name_label) = slot.name_label.as_deref() else {
        return slot.job.clone();
    };
    if mode == ShareAttribution::Job {
        return slot.job.clone();
    }
    let label = escape_markdown(name_label);
    if mode == ShareAttribution::Name {
        label
    } else {
        format!("{} · {}", slot.job, label)
    }
}

/// 1-indexed phase ordinal containing `t`. Mirrors `domain::phases::phase_ordinal_for`
/// over the pre-resolved boundaries (kept inline so the renderer stays engine-free).
fn ordinal_for(t: f64, boundaries: &[PhaseBoundary]) -> usize {
    let mut ordinal = 1;
    for (i, b) in boundaries.iter().enumerate().skip(1) {
        if t < b.start_time {
            return ordinal;
        }
        ordinal = i + 1;
    }
    ordinal
}

struct Present {
    slot_index: usize,
    mit_effect_time: f64,
    label: String,
}

pub fn render_share_markdown(input: &ShareInput) -> String {
    let ShareInput {
        fight_name,
        boss_name,
        fight_duration_sec,
        phase_boundaries,
        slots,
        rows,
        mits,
        slice,
        options,
    } = input;

    // ── Presence projection over the FULL hit list ──────────────────────────────
    // For each slot, project its mits onto every boss-hit row. present_by_hit holds
    // the labels to list per hit (home-only or all-covered); covered_hits is the
    // honest union of every covered hit, computed regardless of list_each_mit_once so
    // no toggle can make a covered hit read as uncovered.
    let hit_times: Vec<f64> = rows.iter().map(|r| r.effect_time).collect();
    let mut present_by_hit: HashMap<usize, Vec<Present>> = HashMap::new();
    let mut covered_hits: HashSet<usize> = HashSet::new();

    for (slot_index, slot) in slots.iter().enumerate() {
        let slot_mits: Vec<&ShareMit> = mits.iter().filter(|m| m.slot_id == slot.id).collect();
        if slot_mits.is_empty() {
            continue;
        }
        let inputs: Vec<ProjectionInput> = slot_mits
            .iter()
            .enumerate()
            .map(|(i, m)| ProjectionInput {
                id: i.to_string(),
                effect_time: m.effect_time,
                duration_sec: m.duration_sec,
            })
            .collect();
        let projections = project_instances_to_hits(&hit_times, &inputs);
        for (i, projection) in projections.iter().enumerate() {
            let Some(m) = slot_mits.get(i) else {
                continue;
            };
            covered_hits.extend(projection.covered_hit_indices.iter().copied());
            let present_idxs: Vec<usize> = if options.list_each_mit_once {
                projection.home_hit_index.into_iter().collect()
            } else {
                projection.covered_hit_indices.clone()
            };
            let attr = attribution_label(slot, options.attribution);
            let name = format!("{}{}", escape_markdown(&m.name), m.note);
            let label = if attr.is_empty() {
                name
            } else {
                format!("{name} ({attr})")
            };
            for idx in present_idxs {
                present_by_hit.entry(idx).or_default().push(Present {
                    slot_index,
                    mit_effect_time: m.effect_time,
                    label: label.clone(),
                });
            }
        }
    }

    // Without `all_hits` a later hit of a multi-hit ability is not listed: whatever
    // covers it is listed on the first hit instead.
    // A later hit folds into its first hit only when that row is inside the slice;
    // otherwise it is listed on its own.
    let fold_target = |r: &ShareRow| {
        r.folds_into.filter(|&f| {
            rows.get(f)
                .is_some_and(|t| t.effect_time >= slice.from_sec && t.effect_time <= slice.to_sec)
        })
    };
    if !options.all_hits {
        for (i, r) in rows.iter().enumerate() {
            let Some(first) = fold_target(r) else {
                continue;
            };
            if covered_hits.remove(&i) {
                covered_hits.insert(first);
            }
            for p in present_by_hit.remove(&i).unwrap_or_default() {
                let listed = present_by_hit.get(&first).is_some_and(|v| {
                    v.iter().any(|q| {
                        q.slot_index == p.slot_index
                            && q.mit_effect_time == p.mit_effect_time
                            && q.label == p.label
                    })
                });
                if !listed {
                    present_by_hit.entry(first).or_default().push(p);
                }
            }
        }
    }

    // ── Body: sliced rows, grouped by phase, empty phase headers dropped ─────────
    let grouped = options.group_by_phase && !phase_boundaries.is_empty();
    let mut body_lines: Vec<String> = Vec::new();
    let mut rendered_count = 0_usize;
    let mut last_ordinal: Option<usize> = None;

    for (i, r) in rows.iter().enumerate() {
        if r.effect_time < slice.from_sec || r.effect_time > slice.to_sec {
            continue;
        }
        if !options.all_hits && fold_target(r).is_some() {
            continue;
        }

        let mut present: Vec<&Present> = present_by_hit
            .get(&i)
            .map(|v| v.iter().collect())
            .unwrap_or_default();
        present.sort_by(|a, b| {
            a.slot_index
                .cmp(&b.slot_index)
                .then_with(|| a.mit_effect_time.total_cmp(&b.mit_effect_time))
        });

        let mit_line: String = if !present.is_empty() {
            let labels: Vec<&str> = present.iter().map(|p| p.label.as_str()).collect();
            format!("→ {}", labels.join(", "))
        } else if !covered_hits.contains(&i) && options.show_uncovered {
            "→ _(no mits)_".to_string()
        } else {
            // Covered-but-listed-elsewhere (list_each_mit_once) or uncovered-and-hidden:
            // skip the row entirely. The _(no mits)_ placeholder is gated on genuine
            // uncoverage only, so it can never label a covered hit.
            continue;
        };

        if grouped {
            let ordinal = ordinal_for(r.effect_time, phase_boundaries);
            if Some(ordinal) != last_ordinal {
                if rendered_count > 0 {
                    body_lines.push(String::new());
                }
                let (label, name) = phase_boundaries.get(ordinal - 1).map_or_else(
                    || (format!("P{ordinal}"), format!("Phase {ordinal}")),
                    |b| (b.label.clone(), b.name.clone()),
                );
                body_lines.push(format!("## {label}: {}", escape_markdown(&name)));
                body_lines.push(String::new());
                last_ordinal = Some(ordinal);
            } else if rendered_count > 0 {
                body_lines.push(String::new());
            }
        } else if rendered_count > 0 {
            body_lines.push(String::new());
        }

        let mut fields: Vec<String> = Vec::new();
        if options.show_damage_type {
            fields.push(r.damage_type.clone());
        }
        if options.show_target_pattern {
            fields.push(r.target_pattern.clone());
        }
        if options.show_damage {
            fields.push(format_damage_k(r.base_damage));
        }
        // First shown field uses " — "; the rest use " · ".
        let field_str = if fields.is_empty() {
            String::new()
        } else {
            format!(" — {}", fields.join(" · "))
        };

        let series = r
            .series_note
            .as_deref()
            .map(|n| format!(" {n}"))
            .unwrap_or_default();
        body_lines.push(format!(
            "`{}` **{}**{}{}",
            seconds_to_timecode(r.effect_time),
            escape_markdown(&r.name),
            series,
            field_str
        ));
        body_lines.push(mit_line);
        rendered_count += 1;
    }

    // ── Header ──────────────────────────────────────────────────────────────────
    let mut header_lines: Vec<String> = Vec::new();
    if options.header_title {
        header_lines.push(if boss_name.is_empty() {
            format!("**{}**", escape_markdown(fight_name))
        } else {
            format!(
                "**{} — {}**",
                escape_markdown(fight_name),
                escape_markdown(boss_name)
            )
        });
    }
    // Range is suppressed for a whole-fight slice even if header_range is on:
    // nothing was sliced.
    let whole_fight = slice.from_sec <= 0.0 && slice.to_sec >= *fight_duration_sec;
    if options.header_range && !whole_fight {
        header_lines.push(format!(
            "_Range: {}–{}_",
            seconds_to_timecode(slice.from_sec),
            seconds_to_timecode(slice.to_sec)
        ));
    }
    if options.header_roster {
        let jobs: Vec<&str> = slots.iter().map(|s| s.job.as_str()).collect();
        header_lines.push(format!("Comp: {}", jobs.join(", ")));
    }

    // ── Assemble ──────────────────────────────────────────────────────────────
    let mut out = header_lines;
    if !out.is_empty() {
        out.push(String::new());
    }
    out.push(if rendered_count == 0 {
        "_(no mitigations in this range)_".to_string()
    } else {
        body_lines.join("\n")
    });
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Defaults reproduce the standard digest: Job attribution,
    // damage-type only, all-covered, skip-empties, grouped, title + range on.
    const DEFAULTS: ShareOptions = ShareOptions {
        attribution: ShareAttribution::Job,
        show_damage_type: true,
        show_target_pattern: false,
        show_damage: false,
        show_uncovered: false,
        include_hidden_slots: false,
        list_each_mit_once: false,
        header_title: true,
        header_range: true,
        header_roster: false,
        group_by_phase: true,
        group_mitigation_only: false,
        hide_tank_busters: false,
        all_hits: false,
        show_lead_time: true,
        alias_display: crate::domain::boss_ability_name::AliasDisplay::Alias,
    };

    fn row(effect_time: f64, name: &str) -> ShareRow {
        ShareRow {
            effect_time,
            name: name.to_string(),
            damage_type: "magical".to_string(),
            target_pattern: "raidwide".to_string(),
            base_damage: 0.0,
            series_note: None,
            folds_into: None,
        }
    }
    fn row_x(effect_time: f64, name: &str, damage_type: &str) -> ShareRow {
        ShareRow {
            damage_type: damage_type.to_string(),
            ..row(effect_time, name)
        }
    }
    fn slot(id: &str, job: &str) -> ShareSlot {
        ShareSlot {
            id: id.to_string(),
            job: job.to_string(),
            name_label: None,
        }
    }
    fn slot_l(id: &str, job: &str, label: &str) -> ShareSlot {
        ShareSlot {
            name_label: Some(label.to_string()),
            ..slot(id, job)
        }
    }
    fn mit(slot_id: &str, name: &str, effect_time: f64, duration_sec: f64) -> ShareMit {
        ShareMit {
            slot_id: slot_id.to_string(),
            name: name.to_string(),
            note: String::new(),
            effect_time,
            duration_sec,
        }
    }
    // Default `duration_sec` is 15.
    fn mit15(slot_id: &str, name: &str, effect_time: f64) -> ShareMit {
        mit(slot_id, name, effect_time, 15.0)
    }
    fn input() -> ShareInput {
        ShareInput {
            fight_name: "Test Fight".to_string(),
            boss_name: String::new(),
            fight_duration_sec: 600.0,
            phase_boundaries: vec![],
            slots: vec![],
            rows: vec![],
            mits: vec![],
            slice: ShareSlice {
                from_sec: 0.0,
                to_sec: 600.0,
            },
            options: DEFAULTS,
        }
    }
    fn render(i: ShareInput) -> String {
        render_share_markdown(&i)
    }

    // ─── header ─────────────────────────────────────────────────────────────

    #[test]
    fn renders_the_fight_name_as_a_bold_title() {
        let out = render(ShareInput {
            fight_name: "UCOB Prog".into(),
            ..input()
        });
        assert!(out.contains("**UCOB Prog**"));
    }

    #[test]
    fn appends_the_boss_name_with_an_em_dash_when_set() {
        let out = render(ShareInput {
            fight_name: "UCOB Prog".into(),
            boss_name: "Twintania".into(),
            ..input()
        });
        assert!(out.contains("**UCOB Prog — Twintania**"));
    }

    #[test]
    fn omits_the_boss_name_segment_and_its_em_dash_when_blank() {
        let out = render(ShareInput {
            fight_name: "UCOB Prog".into(),
            ..input()
        });
        assert!(!out.contains(" — "));
    }

    #[test]
    fn shows_the_range_line_for_a_real_slice() {
        let out = render(ShareInput {
            slice: ShareSlice {
                from_sec: 60.0,
                to_sec: 270.0,
            },
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(90.0, "A")],
            mits: vec![mit15("s1", "Rampart", 90.0)],
            ..input()
        });
        assert!(out.contains("_Range: 1:00–4:30_"));
    }

    #[test]
    fn suppresses_the_range_line_for_a_whole_fight_slice() {
        let out = render(ShareInput {
            slice: ShareSlice {
                from_sec: 0.0,
                to_sec: 600.0,
            },
            ..input()
        });
        assert!(!out.contains("_Range:"));
    }

    #[test]
    fn renders_a_comp_roster_line_of_displayed_jobs_when_enabled() {
        let out = render(ShareInput {
            slots: vec![slot("s1", "PLD"), slot("s2", "WAR")],
            rows: vec![row(30.0, "X")],
            mits: vec![mit15("s1", "Rampart", 30.0)],
            options: ShareOptions {
                header_roster: true,
                ..DEFAULTS
            },
            ..input()
        });
        assert!(out.contains("Comp: PLD, WAR"));
    }

    // ─── row format & ability fields ────────────────────────────────────────

    fn base(
        options: ShareOptions,
        target_pattern: Option<&str>,
        base_damage: Option<f64>,
    ) -> String {
        let mut r = row_x(150.0, "Ravensbeak", "physical");
        if let Some(tp) = target_pattern {
            r.target_pattern = tp.to_string();
        }
        if let Some(d) = base_damage {
            r.base_damage = d;
        }
        render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![r],
            mits: vec![mit15("s1", "Rampart", 150.0)],
            options,
            ..input()
        })
    }

    #[test]
    fn formats_a_row_as_m_ss_bold_name_damage_type_with_the_mit_line() {
        let out = base(DEFAULTS, None, None);
        assert!(out.contains("`2:30` **Ravensbeak** — physical"));
        assert!(out.contains("→ Rampart (PLD)"));
    }

    #[test]
    fn adds_the_target_pattern_with_a_middot() {
        let out = base(
            ShareOptions {
                show_target_pattern: true,
                ..DEFAULTS
            },
            Some("targeted"),
            None,
        );
        assert!(out.contains("— physical · targeted"));
    }

    #[test]
    fn formats_damage_with_a_k_suffix() {
        let out = base(
            ShareOptions {
                show_damage: true,
                ..DEFAULTS
            },
            None,
            Some(80000.0),
        );
        assert!(out.contains("· 80k"));
    }

    #[test]
    fn promotes_the_first_shown_field_to_the_em_dash_when_damage_type_is_off() {
        let out = base(
            ShareOptions {
                show_damage_type: false,
                show_target_pattern: true,
                ..DEFAULTS
            },
            Some("targeted"),
            None,
        );
        assert!(out.contains("**Ravensbeak** — targeted"));
    }

    // ─── attribution ────────────────────────────────────────────────────────

    fn attribution_out(attribution: ShareAttribution) -> String {
        render(ShareInput {
            slots: vec![slot("s1", "PLD"), slot_l("s2", "WAR", "Tanky")],
            rows: vec![row(30.0, "Hit")],
            mits: vec![mit15("s1", "Rampart", 30.0), mit15("s2", "Reprisal", 30.0)],
            options: ShareOptions {
                attribution,
                ..DEFAULTS
            },
            ..input()
        })
    }

    #[test]
    fn attribution_job_parenthesizes_the_job() {
        assert!(attribution_out(ShareAttribution::Job).contains("→ Rampart (PLD), Reprisal (WAR)"));
    }

    #[test]
    fn attribution_name_uses_the_label_falling_back_to_job_when_absent() {
        assert!(
            attribution_out(ShareAttribution::Name).contains("→ Rampart (PLD), Reprisal (Tanky)")
        );
    }

    #[test]
    fn attribution_both_job_plus_label_job_only_when_no_label() {
        assert!(attribution_out(ShareAttribution::Both)
            .contains("→ Rampart (PLD), Reprisal (WAR · Tanky)"));
    }

    #[test]
    fn attribution_none_lists_the_mit_names_with_no_parenthetical_attribution() {
        assert!(attribution_out(ShareAttribution::None_).contains("→ Rampart, Reprisal"));
    }

    // ─── presence (list-once vs all-covered) ────────────────────────────────

    fn three_hits(options: ShareOptions) -> String {
        render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "A"), row(33.0, "B"), row(36.0, "C")],
            mits: vec![mit("s1", "Rampart", 30.0, 15.0)], // window 30-45 covers all three
            options,
            ..input()
        })
    }

    #[test]
    fn all_covered_default_lists_the_mit_on_every_covered_hit() {
        assert_eq!(three_hits(DEFAULTS).matches("Rampart").count(), 3);
    }

    #[test]
    fn list_each_once_lists_the_mit_only_on_its_home_hit() {
        let out = three_hits(ShareOptions {
            list_each_mit_once: true,
            ..DEFAULTS
        });
        assert_eq!(out.matches("Rampart").count(), 1);
    }

    #[test]
    fn orders_within_a_hit_by_slot_then_by_press_time() {
        let out = render(ShareInput {
            slots: vec![slot("s1", "PLD"), slot("s2", "WAR")],
            rows: vec![row(30.0, "Hit")],
            // Out of order on input; Rampart pressed before Sheltron, both s1.
            mits: vec![
                mit15("s2", "Reprisal", 30.0),
                mit15("s1", "Sheltron", 28.0),
                mit15("s1", "Rampart", 20.0),
            ],
            ..input()
        });
        assert!(out.contains("→ Rampart (PLD), Sheltron (PLD), Reprisal (WAR)"));
    }

    // ─── uncovered hits ─────────────────────────────────────────────────────

    fn cov_and_naked(options: ShareOptions) -> String {
        render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "Covered"), row(200.0, "Naked")],
            mits: vec![mit("s1", "Rampart", 30.0, 15.0)], // covers 30 only
            options,
            ..input()
        })
    }

    #[test]
    fn skips_empties_by_default() {
        let out = cov_and_naked(DEFAULTS);
        assert!(out.contains("Covered"));
        assert!(!out.contains("Naked"));
    }

    #[test]
    fn renders_a_placeholder_for_uncovered_hits_when_enabled() {
        let out = cov_and_naked(ShareOptions {
            show_uncovered: true,
            ..DEFAULTS
        });
        assert!(out.contains("Naked"));
        assert!(out.contains("→ _(no mits)_"));
    }

    #[test]
    fn never_marks_a_genuinely_covered_hit_as_uncovered_list_once_honesty() {
        let out = render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "A"), row(33.0, "B"), row(36.0, "C")],
            mits: vec![mit("s1", "Rampart", 30.0, 15.0)], // covers all three
            options: ShareOptions {
                list_each_mit_once: true,
                show_uncovered: true,
                ..DEFAULTS
            },
            ..input()
        });
        assert!(!out.contains("_(no mits)_"));
    }

    // ─── slice ──────────────────────────────────────────────────────────────

    #[test]
    fn keeps_only_rows_inside_from_to() {
        let out = render(ShareInput {
            slice: ShareSlice {
                from_sec: 60.0,
                to_sec: 200.0,
            },
            slots: vec![slot("s1", "PLD")],
            rows: vec![
                row(30.0, "Before"),
                row(100.0, "Inside"),
                row(300.0, "After"),
            ],
            mits: vec![mit15("s1", "Rampart", 100.0)],
            ..input()
        });
        assert!(out.contains("Inside"));
        assert!(!out.contains("Before"));
        assert!(!out.contains("After"));
    }

    #[test]
    fn lists_a_mit_pressed_before_the_slice_on_an_in_slice_hit_it_covers() {
        let out = render(ShareInput {
            slice: ShareSlice {
                from_sec: 60.0,
                to_sec: 200.0,
            },
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(70.0, "InsideHit")],
            mits: vec![mit("s1", "Rampart", 50.0, 30.0)], // pressed at 50 (pre-slice), window 50-80 covers 70
            ..input()
        });
        assert!(out.contains("InsideHit"));
        assert!(out.contains("Rampart"));
    }

    // ─── phase grouping ─────────────────────────────────────────────────────

    fn two_phases(options: ShareOptions, from_sec: f64, to_sec: f64) -> String {
        render(ShareInput {
            phase_boundaries: vec![
                PhaseBoundary {
                    start_time: 0.0,
                    label: "P1".into(),
                    name: "Opener".into(),
                },
                PhaseBoundary {
                    start_time: 120.0,
                    label: "P2".into(),
                    name: "Nael".into(),
                },
            ],
            slice: ShareSlice { from_sec, to_sec },
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "Early"), row(150.0, "Late")],
            mits: vec![mit15("s1", "Rampart", 30.0), mit15("s1", "Sheltron", 150.0)],
            options,
            ..input()
        })
    }

    #[test]
    fn an_intermission_header_carries_its_own_label() {
        let out = render(ShareInput {
            phase_boundaries: vec![
                PhaseBoundary {
                    start_time: 0.0,
                    label: "P1".into(),
                    name: "Opener".into(),
                },
                PhaseBoundary {
                    start_time: 120.0,
                    label: "I1".into(),
                    name: "Adds".into(),
                },
            ],
            slice: ShareSlice {
                from_sec: 0.0,
                to_sec: 600.0,
            },
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "Early"), row(150.0, "Late")],
            mits: vec![mit15("s1", "Rampart", 30.0), mit15("s1", "Sheltron", 150.0)],
            options: DEFAULTS,
            ..input()
        });
        assert!(out.contains("## P1: Opener"));
        assert!(out.contains("## I1: Adds"));
    }

    #[test]
    fn emits_a_header_per_phase_that_has_surviving_rows() {
        let out = two_phases(DEFAULTS, 0.0, 600.0);
        assert!(out.contains("## P1: Opener"));
        assert!(out.contains("## P2: Nael"));
    }

    #[test]
    fn drops_an_empty_phase_header() {
        let out = two_phases(DEFAULTS, 120.0, 600.0);
        assert!(!out.contains("## P1: Opener"));
        assert!(out.contains("## P2: Nael"));
    }

    #[test]
    fn renders_a_flat_list_when_grouping_is_off() {
        let out = two_phases(
            ShareOptions {
                group_by_phase: false,
                ..DEFAULTS
            },
            0.0,
            600.0,
        );
        assert!(!out.contains("## "));
    }

    #[test]
    fn renders_a_flat_list_when_there_are_zero_phases_even_with_grouping_on() {
        let out = render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "X")],
            mits: vec![mit15("s1", "Rampart", 30.0)],
            ..input()
        });
        assert!(!out.contains("## "));
    }

    // ─── empty output ───────────────────────────────────────────────────────

    #[test]
    fn emits_a_placeholder_when_no_rows_fall_in_the_slice() {
        let out = render(ShareInput {
            rows: vec![row(500.0, "WayLate")],
            slice: ShareSlice {
                from_sec: 0.0,
                to_sec: 100.0,
            },
            ..input()
        });
        assert!(out.contains("_(no mitigations in this range)_"));
    }

    #[test]
    fn emits_a_placeholder_when_there_are_no_rows_at_all() {
        assert!(render(input()).contains("_(no mitigations in this range)_"));
    }

    // ─── markdown escaping ──────────────────────────────────────────────────

    #[test]
    fn escapes_discord_specials_in_an_ability_name() {
        let out = render(ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "Hit *with* _under_ |pipe|")],
            mits: vec![mit15("s1", "Rampart", 30.0)],
            ..input()
        });
        assert!(out.contains("Hit \\*with\\* \\_under\\_ \\|pipe\\|"));
    }

    #[test]
    fn escapes_a_leading_hash_in_the_fight_name() {
        let out = render(ShareInput {
            fight_name: "#1 Fight".into(),
            ..input()
        });
        assert!(out.contains("\\#1 Fight"));
    }

    #[test]
    fn escapes_specials_in_a_name_label() {
        let out = render(ShareInput {
            slots: vec![slot_l("s1", "PLD", "*VIP*")],
            rows: vec![row(30.0, "Hit")],
            mits: vec![mit15("s1", "Rampart", 30.0)],
            options: ShareOptions {
                attribution: ShareAttribution::Both,
                ..DEFAULTS
            },
            ..input()
        });
        assert!(out.contains("\\*VIP\\*"));
    }

    // ─── worked example ─────────────────────────────────────────────────────

    #[test]
    fn produces_the_default_p2_sliced_digest() {
        let out = render(ShareInput {
            fight_name: "UCOB Prog".into(),
            boss_name: "Twintania".into(),
            phase_boundaries: vec![
                PhaseBoundary {
                    start_time: 0.0,
                    label: "P1".into(),
                    name: "Opener".into(),
                },
                PhaseBoundary {
                    start_time: 60.0,
                    label: "P2".into(),
                    name: "Nael".into(),
                },
                PhaseBoundary {
                    start_time: 270.0,
                    label: "P3".into(),
                    name: "Golden Bahamut".into(),
                },
            ],
            slice: ShareSlice {
                from_sec: 60.0,
                to_sec: 269.0,
            },
            slots: vec![slot("s1", "PLD"), slot("s2", "WAR")],
            rows: vec![
                row_x(150.0, "Ravensbeak", "physical"),
                row_x(162.0, "Iron Chariot", "physical"),
                row_x(168.0, "Thermionic Beam", "magical"),
            ],
            // Short windows: Rampart/Reprisal cover Ravensbeak (150) but not Iron
            // Chariot (162); Reprisal@168 covers Thermionic Beam.
            mits: vec![
                mit("s1", "Rampart", 150.0, 10.0),
                mit("s2", "Reprisal", 150.0, 10.0),
                mit("s2", "Reprisal", 168.0, 10.0),
            ],
            ..input()
        });
        assert!(out.contains("**UCOB Prog — Twintania**"));
        assert!(out.contains("_Range: 1:00–4:29_"));
        assert!(out.contains("## P2: Nael"));
        assert!(out.contains("`2:30` **Ravensbeak** — physical"));
        assert!(out.contains("→ Rampart (PLD), Reprisal (WAR)"));
        assert!(out.contains("`2:48` **Thermionic Beam** — magical"));
        assert!(out.contains("→ Reprisal (WAR)"));
        assert!(!out.contains("Iron Chariot"));
    }

    // ─── byte-exact output + helper edge cases ──────────────────────────────

    #[test]
    fn exact_output_for_a_small_digest() {
        let out = render(ShareInput {
            fight_name: "Fight".into(),
            slots: vec![slot("s1", "PLD")],
            rows: vec![row(30.0, "A"), row(60.0, "B")],
            mits: vec![mit15("s1", "Rampart", 30.0), mit15("s1", "Sheltron", 60.0)],
            ..input()
        });
        assert_eq!(
            out,
            "**Fight**\n\n`0:30` **A** — magical\n→ Rampart (PLD)\n\n`1:00` **B** — magical\n→ Sheltron (PLD)"
        );
    }

    #[test]
    fn escape_markdown_handles_leading_quote_and_backslash() {
        assert_eq!(escape_markdown("> quote"), "\\> quote");
        assert_eq!(escape_markdown("a\\b`c~d"), "a\\\\b\\`c\\~d");
        assert_eq!(escape_markdown("mid # hash"), "mid # hash");
    }

    #[test]
    fn format_damage_k_follows_the_k_suffix_rules() {
        assert_eq!(format_damage_k(999.0), "999");
        assert_eq!(format_damage_k(1000.0), "1k");
        assert_eq!(format_damage_k(81500.0), "81.5k");
        assert_eq!(format_damage_k(81549.0), "81.5k");
        assert_eq!(format_damage_k(80040.0), "80k");
        assert_eq!(format_damage_k(0.0), "0");
    }

    // ─── multi-hit abilities ────────────────────────────────────────────────

    fn series_input(all_hits: bool) -> ShareInput {
        let hit = |t: f64, note: &str, folds_into: Option<usize>| ShareRow {
            series_note: Some(note.to_string()),
            folds_into,
            ..row(t, "Triple")
        };
        ShareInput {
            slots: vec![slot("s1", "PLD")],
            rows: vec![
                hit(10.0, if all_hits { "1/3" } else { "x3 / 3s" }, None),
                hit(13.0, "2/3", Some(0)),
                hit(16.0, "3/3", Some(0)),
            ],
            mits: vec![mit("s1", "Rampart", 14.0, 10.0)],
            options: ShareOptions {
                all_hits,
                ..DEFAULTS
            },
            ..input()
        }
    }

    #[test]
    fn a_series_is_one_entry_with_its_count_and_the_mitigation_of_its_later_hits() {
        let out = render(series_input(false));
        assert_eq!(
            out,
            "**Test Fight**

`0:10` **Triple** x3 / 3s — magical
→ Rampart (PLD)"
        );
    }

    #[test]
    fn all_hits_lists_each_hit_with_the_mitigation_that_covers_it() {
        let out = render(series_input(true));
        // Rampart (14s to 24s) misses the first two hits, which are skipped as uncovered.
        assert_eq!(
            out,
            "**Test Fight**

`0:16` **Triple** 3/3 — magical
→ Rampart (PLD)"
        );
    }
}
