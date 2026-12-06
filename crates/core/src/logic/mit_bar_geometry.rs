//! Pure pixel geometry for the mit-bar render.
//! Inputs are pre-resolved scalars (caller does the domain lookups); outputs are
//! widths and offsets the view uses directly.
//!
//! Three entry points:
//!   - [`compute_bar_geometry`]: the parent bar (active length, held extension,
//!     cooldown tail, tier overlays, conditional-marker anchor).
//!   - [`compute_effect_rows`]: the effect rows inside the active length, one band per
//!     effect span of the cast and one shared bottom row for its gated children, with
//!     the marks (caps, ticks, result blocks) that say how each effect ended.
//!   - [`child_icon_left_px`]: where a gated child's icon sits on its parent bar.

use crate::domain::effects::{EffectSpan, SpanEnd, SpanTickKind};
use crate::domain::types::{EffectKind, MitigationType};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarTierGeometry {
    /// Source-tier identity: the tier's `offset_seconds` in the type definition.
    /// Stable across zoom changes; serves as the view key.
    pub offset_sec: f64,
    pub left_px: f64,
    pub width_px: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarGeometry {
    /// Bar left, in pixels from the lane origin.
    pub left_px: f64,
    /// Visible active length: the part of the bar that drives Coverage.
    pub duration_px: f64,
    /// Headroom past the held value, out to the type's maximum (Passage of Arms).
    /// 0 when N/A.
    pub held_extension_px: f64,
    /// Faded tail from the end of the active band (and held headroom) out to the
    /// effective cooldown.
    pub cooldown_tail_px: f64,
    /// Inner shading marking a shorter child exec zone (Divine Caress on
    /// Temperance). `None` => don't render the inner band.
    pub zone_inner_px: Option<f64>,
    /// Tier overlays, pre-clipped to the visible active band.
    pub tiers: Vec<BarTierGeometry>,
    /// Distance from the bar's right edge to the right edge of the visible active
    /// band: anchors the conditional-bonus marker so it sits flush against active
    /// regardless of which extensions are present.
    pub right_of_active_px: f64,
}

#[derive(Clone, Debug)]
pub struct ComputeBarGeometryArgs<'a> {
    /// Render-time effect time (drag override already applied by caller).
    pub effect_time: f64,
    /// The mit type.
    pub ty: &'a MitigationType,
    pub px_per_sec: f64,
    pub lane_duration_sec: f64,
    /// Lane left-edge time: 0 normally (`None`), negative when a Pre-pull section
    /// extends the track left of the pull. Offsets `left_px` only: widths are
    /// durations.
    pub lane_start_sec: Option<f64>,
    /// Result of `effective_cooldown_seconds()`: pre-resolved by caller.
    pub effective_cd_sec: f64,
    /// The instance state's `dispelled_at`: pre-resolved by caller.
    pub dispelled_at: Option<f64>,
    /// How long the cast's effects run from the cast: where the last effect span
    /// ends, or the held value while it is dragged; the window's length for a cast
    /// that has no effect span. Pre-resolved by caller.
    pub active_sec: f64,
    /// `get_gated_children_of(type.id)`: pre-resolved by caller.
    pub child_types: &'a [&'a MitigationType],
}

pub fn compute_bar_geometry(args: &ComputeBarGeometryArgs<'_>) -> BarGeometry {
    let ComputeBarGeometryArgs {
        effect_time,
        ty,
        px_per_sec,
        lane_duration_sec,
        effective_cd_sec,
        dispelled_at,
        active_sec,
        child_types,
        ..
    } = *args;

    let is_held_ability = ty.min_duration_seconds.is_some();

    // A gated child's execution zone is where the child may be cast, not something
    // the parent keeps running: it adds nothing to the bar.
    let child_type_with_shorter_zone = child_types.iter().find(|ct| {
        ct.execution_zone_seconds
            .is_some_and(|z| z < ty.duration_seconds)
    });

    // A bar near the end of the fight may legally extend past it; clip widths so
    // nothing renders past lane_duration_sec.
    let remaining_sec = (lane_duration_sec - effect_time).max(0.0);

    // Dispel-clip: when a consumes_many consumer (or held-truncation) shortens this
    // instance's active, the visible band ends at the dispel time and the cooldown
    // tail backfills the freed span. Total bar footprint is unchanged.
    let effective_active_sec = match dispelled_at {
        None => active_sec,
        Some(end) => active_sec.min(end - effect_time).max(0.0),
    };
    let visible_active_sec = effective_active_sec.min(remaining_sec);

    // Held extension: extensible headroom for held abilities. Hidden once at max,
    // once dispelled, and for any non-held ability.
    let held_extension_sec = if is_held_ability && dispelled_at.is_none() {
        (ty.duration_seconds - active_sec).max(0.0)
    } else {
        0.0
    };
    let visible_held_extension_sec = held_extension_sec
        .min(remaining_sec - visible_active_sec)
        .max(0.0);

    // Cooldown tail starts right after the active band (and the held headroom):
    // the bar's total length is the effective cooldown.
    let cooldown_tail_sec = (effective_cd_sec - effective_active_sec - held_extension_sec).max(0.0);
    let visible_cooldown_tail_sec = cooldown_tail_sec
        .min(remaining_sec - visible_active_sec - visible_held_extension_sec)
        .max(0.0);

    let duration_px = visible_active_sec * px_per_sec;
    let held_extension_px = visible_held_extension_sec * px_per_sec;
    let cooldown_tail_px = visible_cooldown_tail_sec * px_per_sec;

    let mut tiers: Vec<BarTierGeometry> = Vec::new();
    for tier in ty.tiers.as_deref().unwrap_or(&[]) {
        let tier_width_sec = tier
            .duration_seconds
            .min(visible_active_sec - tier.offset_seconds)
            .max(0.0);
        if tier_width_sec <= 0.0 {
            continue;
        }
        tiers.push(BarTierGeometry {
            offset_sec: tier.offset_seconds,
            left_px: tier.offset_seconds * px_per_sec,
            width_px: tier_width_sec * px_per_sec,
        });
    }

    let zone_inner_px = child_type_with_shorter_zone
        .map(|ct| ct.execution_zone_seconds.unwrap_or(0.0) * px_per_sec);

    BarGeometry {
        left_px: (effect_time - args.lane_start_sec.unwrap_or(0.0)) * px_per_sec,
        duration_px,
        held_extension_px,
        cooldown_tail_px,
        zone_inner_px,
        tiers,
        right_of_active_px: cooldown_tail_px + held_extension_px,
    }
}

/// Icon position inside the parent bar: the left edge of the child's effect second.
pub fn child_icon_left_px(child_effect_time: f64, parent_effect_time: f64, px_per_sec: f64) -> f64 {
    (child_effect_time - parent_effect_time) * px_per_sec
}

// ── Effect rows ────────────────────────────────────────────────────────────

/// How far a time may lie outside a span and still count as on it.
const SLACK_SEC: f64 = 1e-6;
/// A bar from this height up has room for three rows of at least 9 px: a row is never
/// drawn lower than that.
const THREE_ROWS_FROM_BAR_PX: f64 = 27.0;
/// The weakest a fill gets after the stacks of a renewing barrier are used.
const STACK_FLOOR: f64 = 0.45;
/// The weakest a party barrier is drawn while some holder still has it.
const HOLDER_FLOOR: f64 = 0.30;

/// How a piece of an effect row is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceLook {
    /// A percentage mitigation or a plain window.
    Mitigation,
    /// A barrier.
    Barrier,
    /// A heal over time or a heal that waits for an HP threshold, once active.
    Regen,
    /// An effect that waits for its trigger.
    Armed,
    /// The part of a window a later cast extended.
    Extension,
}

impl PieceLook {
    /// The look of the active part of an effect of this kind.
    pub fn of_kind(kind: EffectKind) -> Self {
        match kind {
            EffectKind::Mitigation | EffectKind::Window => PieceLook::Mitigation,
            EffectKind::Barrier => PieceLook::Barrier,
            EffectKind::Regen | EffectKind::PendingHeal => PieceLook::Regen,
        }
    }
}

/// The look that stands for a whole span (a swatch in a list): an effect that only
/// ever waited for its trigger is armed, any other is drawn as its kind.
pub fn span_look(span: &EffectSpan) -> PieceLook {
    match span.armed_until {
        Some(armed) if armed >= span.end - SLACK_SEC => PieceLook::Armed,
        _ => PieceLook::of_kind(span.kind),
    }
}

/// Which spans a piece or mark belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanRef {
    /// `None`: a span of the cast itself; `Some(i)`: of its i-th gated child.
    pub child: Option<usize>,
    /// Index into that owner's spans.
    pub span: usize,
}

/// The box of one effect row, in pixels from the top of the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectRowBox {
    pub top_px: f64,
    pub height_px: f64,
}

/// A stretch of one effect row drawn one way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectPiece {
    pub row: usize,
    pub of: SpanRef,
    pub look: PieceLook,
    /// Pixels from the cast.
    pub left_px: f64,
    pub width_px: f64,
    /// Multiplier of the fill's strength, 0..=1.
    pub strength: f64,
}

/// What a mark on an effect row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// The right end of a barrier that hits used up.
    AbsorbedCap,
    /// The right end of a barrier a spreading cast took over.
    HandOverTo,
    /// The left end of a barrier taken over from another cast.
    HandOverFrom,
    /// A shield of a renewing barrier broke, or some holders lost a party barrier.
    BreakTick,
    /// A hit used one stack of a hit counter.
    StackTick,
    /// The trigger that started an effect fired here.
    TriggerTick,
    /// A pending heal went off.
    ResultBlock,
}

/// A mark on an effect row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectMark {
    pub kind: MarkKind,
    pub row: usize,
    pub of: SpanRef,
    /// Pixels from the cast, the mark's left edge.
    pub left_px: f64,
    pub width_px: f64,
    /// Fight-clock second of the mark.
    pub at: f64,
    /// Stacks left after a tick, when the mark is one.
    pub stacks_left: Option<u8>,
    /// The row and the stretch after the tick have room for the number of stacks.
    pub show_number: bool,
}

/// The effect rows of one bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectGeometry {
    pub rows: Vec<EffectRowBox>,
    pub pieces: Vec<EffectPiece>,
    pub marks: Vec<EffectMark>,
    /// Right end of the right-most piece, in pixels from the cast.
    pub end_px: f64,
}

/// A gated child's spans, moved by `shift_sec` (a child that is being dragged).
#[derive(Clone, Copy, Debug)]
pub struct ChildSpans<'a> {
    pub spans: &'a [EffectSpan],
    pub shift_sec: f64,
}

#[derive(Clone, Debug)]
pub struct EffectRowsArgs<'a> {
    /// Fight-clock second the spans are measured from: the cast's effect time.
    pub cast_time: f64,
    pub spans: &'a [EffectSpan],
    pub children: &'a [ChildSpans<'a>],
    pub px_per_sec: f64,
    /// Nothing is drawn past this second.
    pub lane_end_sec: f64,
    /// The bar's height in pixels.
    pub bar_height_px: f64,
    /// Where the cast's icon ends, in pixels from the cast.
    pub icon_right_px: f64,
}

/// How many effect rows a bar of this height holds: a row is never lower than 9 px.
pub fn max_effect_rows(bar_height_px: f64) -> usize {
    if bar_height_px >= THREE_ROWS_FROM_BAR_PX {
        3
    } else {
        2
    }
}

/// One stretch of a span: seconds, look and strength.
struct Stretch {
    from: f64,
    to: f64,
    look: PieceLook,
    strength: f64,
}

/// Strength of a renewing barrier or hit counter after its ticks up to `t`.
fn stack_strength(span: &EffectSpan, t: f64) -> f64 {
    let Some(total) = span.ticks.first().map(|k| f64::from(k.left) + 1.0) else {
        return 1.0;
    };
    match span.ticks.iter().rev().find(|k| k.at <= t + SLACK_SEC) {
        Some(k) => STACK_FLOOR + (1.0 - STACK_FLOOR) * f64::from(k.left) / total,
        None => 1.0,
    }
}

/// Strength of a party barrier while only some holders still have it.
fn holder_strength(span: &EffectSpan, t: f64) -> f64 {
    if span.holders.len() < 2 {
        return 1.0;
    }
    let left = span
        .holders
        .iter()
        .filter(|h| h.end > t + SLACK_SEC)
        .count();
    (left as f64 / span.holders.len() as f64).max(HOLDER_FLOOR)
}

/// The stretches a span is drawn in: the part that waits for its trigger, then the
/// active part, split where its strength or look changes.
fn stretches(span: &EffectSpan) -> Vec<Stretch> {
    let mut out = Vec::new();
    if span.end <= span.start {
        return out;
    }
    let mut active_from = span.start;
    if let Some(armed) = span.armed_until {
        let armed = armed.clamp(span.start, span.end);
        if armed > span.start {
            out.push(Stretch {
                from: span.start,
                to: armed,
                look: PieceLook::Armed,
                strength: 1.0,
            });
        }
        active_from = armed;
    }
    if active_from >= span.end {
        return out;
    }
    let mut cuts: Vec<f64> = span
        .ticks
        .iter()
        .map(|k| k.at)
        .chain(span.holders.iter().map(|h| h.end))
        .chain(span.extended_from)
        .filter(|t| *t > active_from + SLACK_SEC && *t < span.end - SLACK_SEC)
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|b, a| (*b - *a).abs() <= SLACK_SEC);
    let base = PieceLook::of_kind(span.kind);
    let mut from = active_from;
    for to in cuts.into_iter().chain(std::iter::once(span.end)) {
        let look = if span.extended_from.is_some_and(|x| from >= x - SLACK_SEC) {
            PieceLook::Extension
        } else {
            base
        };
        let strength = stack_strength(span, from) * holder_strength(span, from);
        match out.last_mut() {
            Some(last)
                if last.look == look
                    && (last.strength - strength).abs() < 1e-9
                    && (last.to - from).abs() <= SLACK_SEC =>
            {
                last.to = to;
            }
            _ => out.push(Stretch {
                from,
                to,
                look,
                strength,
            }),
        }
        from = to;
    }
    out
}

/// The effect rows of one bar: where every effect of the cast and of its gated
/// children starts and ends, and the marks that say how it ended.
///
/// The cast's spans take one row each, in span order, up to the number of rows the
/// bar holds ([`max_effect_rows`]); further spans share the last row, where an
/// earlier one wins an overlap. When a gated child has spans, the bottom row is
/// theirs and the cast's own spans get one row fewer. A child's armed part is not
/// drawn, and a later span of a child fills only where the earlier one ended.
pub fn compute_effect_rows(args: &EffectRowsArgs<'_>) -> EffectGeometry {
    let EffectRowsArgs {
        cast_time,
        spans,
        children,
        px_per_sec,
        lane_end_sec,
        bar_height_px,
        icon_right_px,
    } = *args;
    let children_have_spans = children.iter().any(|c| !c.spans.is_empty());
    if spans.is_empty() && !children_have_spans {
        return EffectGeometry::default();
    }
    let max_rows = max_effect_rows(bar_height_px);
    let own_max = if children_have_spans {
        (max_rows - 1).max(1)
    } else {
        max_rows
    };
    let own_rows = spans.len().min(own_max);
    let rows_total = own_rows + usize::from(children_have_spans);
    let child_row = rows_total - 1;

    let n = rows_total as f64;
    let rows: Vec<EffectRowBox> = (0..rows_total)
        .map(|i| {
            let top = (i as f64 * bar_height_px / n).round();
            let bottom = ((i + 1) as f64 * bar_height_px / n).round();
            // Neighbouring rows share a border line.
            let top = if i == 0 { top } else { top - 1.0 };
            EffectRowBox {
                top_px: top,
                height_px: bottom - top,
            }
        })
        .collect();

    let x = |t: f64| (t - cast_time) * px_per_sec;
    let mut geo = EffectGeometry {
        rows,
        ..EffectGeometry::default()
    };
    // Per row, the second up to which an earlier piece already covers it.
    let mut covered = vec![f64::NEG_INFINITY; rows_total];

    let mut add_span = |geo: &mut EffectGeometry,
                        of: SpanRef,
                        span: &EffectSpan,
                        shift: f64,
                        row: usize,
                        skip_armed: bool| {
        let row_h = geo.rows[row].height_px;
        let mut drawn_to = f64::NEG_INFINITY;
        for s in stretches(span) {
            if skip_armed && s.look == PieceLook::Armed {
                continue;
            }
            let from = (s.from + shift).max(covered[row]);
            let to = (s.to + shift).min(lane_end_sec);
            if to <= from + SLACK_SEC {
                continue;
            }
            covered[row] = covered[row].max(to);
            drawn_to = drawn_to.max(to);
            geo.pieces.push(EffectPiece {
                row,
                of,
                look: s.look,
                left_px: x(from),
                width_px: (to - from) * px_per_sec,
                strength: s.strength,
            });
        }
        if drawn_to == f64::NEG_INFINITY {
            return;
        }
        geo.end_px = geo.end_px.max(x(drawn_to));
        marks_of(
            geo,
            of,
            span,
            shift,
            row,
            row_h,
            (px_per_sec, icon_right_px, cast_time, lane_end_sec),
            skip_armed,
        );
    };
    for (i, span) in spans.iter().enumerate() {
        let of = SpanRef {
            child: None,
            span: i,
        };
        add_span(
            &mut geo,
            of,
            span,
            0.0,
            i.min(own_rows.saturating_sub(1)),
            false,
        );
    }
    for (c, child) in children.iter().enumerate() {
        for (i, span) in child.spans.iter().enumerate() {
            let of = SpanRef {
                child: Some(c),
                span: i,
            };
            add_span(&mut geo, of, span, child.shift_sec, child_row, true);
        }
    }
    geo.pieces
        .sort_by(|a, b| a.row.cmp(&b.row).then(a.left_px.total_cmp(&b.left_px)));
    geo
}

/// The marks of one span: how it ended and what happened inside it.
#[allow(clippy::too_many_arguments)]
fn marks_of(
    geo: &mut EffectGeometry,
    of: SpanRef,
    span: &EffectSpan,
    shift: f64,
    row: usize,
    row_h: f64,
    (px_per_sec, icon_right_px, cast_time, lane_end_sec): (f64, f64, f64, f64),
    skip_armed: bool,
) {
    let x = |t: f64| (t - cast_time) * px_per_sec;
    let (start, end) = (span.start + shift, span.end + shift);
    let inside = |t: f64| t >= start - SLACK_SEC && t <= end.min(lane_end_sec) + SLACK_SEC;
    let cap_w = (row_h - 3.0).clamp(6.0, 12.0) + 4.0;
    let mark = |kind, left_px, width_px, at, stacks_left, show_number| EffectMark {
        kind,
        row,
        of,
        left_px,
        width_px,
        at,
        stacks_left,
        show_number,
    };

    if end <= lane_end_sec + SLACK_SEC {
        if span.kind == EffectKind::Barrier && span.cause == SpanEnd::Absorbed {
            geo.marks.push(mark(
                MarkKind::AbsorbedCap,
                x(end) - 3.0,
                3.0,
                end,
                None,
                false,
            ));
        }
        if span.continues_on.is_some() {
            geo.marks.push(mark(
                MarkKind::HandOverTo,
                x(end) - cap_w,
                cap_w,
                end,
                None,
                false,
            ));
        }
        if span.kind == EffectKind::PendingHeal
            && matches!(span.cause, SpanEnd::Triggered | SpanEnd::Expired)
        {
            let w = px_per_sec.max(8.0);
            geo.marks
                .push(mark(MarkKind::ResultBlock, x(end) - w, w, end, None, false));
        }
    }
    if span.continued_from.is_some() {
        let left = x(start).max(icon_right_px);
        geo.marks.push(mark(
            MarkKind::HandOverFrom,
            left,
            cap_w,
            start,
            None,
            false,
        ));
    }
    if let Some(armed) = span.armed_until.map(|a| a + shift) {
        if !skip_armed && armed > start + SLACK_SEC && armed < end - SLACK_SEC && inside(armed) {
            geo.marks.push(mark(
                MarkKind::TriggerTick,
                x(armed) - 1.0,
                2.0,
                armed,
                None,
                false,
            ));
        }
    }

    // Ticks, with the room each has before the next one or the end.
    let tick_ends: Vec<f64> = span
        .ticks
        .iter()
        .map(|k| k.at + shift)
        .skip(1)
        .chain(std::iter::once(end))
        .collect();
    for (k, until) in span.ticks.iter().zip(tick_ends) {
        let at = k.at + shift;
        if !inside(at) {
            continue;
        }
        let kind = match k.kind {
            SpanTickKind::ShieldBroke => MarkKind::BreakTick,
            SpanTickKind::StackUsed => MarkKind::StackTick,
        };
        let room = (until.min(lane_end_sec) - at) * px_per_sec;
        geo.marks.push(mark(
            kind,
            x(at) - 1.0,
            2.0,
            at,
            Some(k.left),
            row_h >= 14.0 && room >= 14.0,
        ));
    }
    // Holders that lost a party barrier before the last one did.
    if span.kind == EffectKind::Barrier && span.holders.len() > 1 {
        let mut seconds: Vec<f64> = span
            .holders
            .iter()
            .filter(|h| h.cause == SpanEnd::Absorbed && h.end < span.end - SLACK_SEC)
            .map(|h| h.end + shift)
            .collect();
        seconds.sort_by(f64::total_cmp);
        seconds.dedup_by(|b, a| (*b - *a).abs() <= SLACK_SEC);
        for at in seconds {
            let on_a_tick = span
                .ticks
                .iter()
                .any(|k| (k.at + shift - at).abs() <= SLACK_SEC);
            if inside(at) && !on_a_tick {
                geo.marks
                    .push(mark(MarkKind::BreakTick, x(at) - 1.0, 2.0, at, None, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::effects::{HolderSpan, SpanTick};
    use crate::domain::types::{MitPerType, Tier};

    // ─── Fixtures ───────────────────────────────────────────────────────────

    // Minimal valid MitigationType: only the fields geometry reads matter; the rest
    // stay at safe defaults (cooldown 30, duration 10) so the factory can be
    // specialized per-test.
    fn mit_type(id: &str) -> MitigationType {
        MitigationType {
            id: id.to_string(),
            name: id.to_string(),
            cooldown_seconds: 30.0,
            duration_seconds: 10.0,
            wiki_url: "https://example.com".to_string(),
            ..MitigationType::base()
        }
    }

    // px_per_sec = 10 keeps the math trivial: 1s == 10px.
    const PX: f64 = 10.0;

    fn bar_args<'a>(
        ty: &'a MitigationType,
        children: &'a [&'a MitigationType],
    ) -> ComputeBarGeometryArgs<'a> {
        ComputeBarGeometryArgs {
            effect_time: 0.0,
            ty,
            px_per_sec: PX,
            lane_duration_sec: 600.0,
            lane_start_sec: None,
            effective_cd_sec: ty.cooldown_seconds,
            dispelled_at: None,
            active_sec: ty.duration_seconds,
            child_types: children,
        }
    }

    fn held_type() -> MitigationType {
        MitigationType {
            duration_seconds: 23.0,
            min_duration_seconds: Some(5.0),
            cooldown_seconds: 120.0,
            ..mit_type("test.held")
        }
    }

    // ─── Parent bar ─────────────────────────────────────────────────────────

    #[test]
    fn normal_bar_active_band_plus_cooldown_tail_no_extensions() {
        let ty = mit_type("test.normal");
        let geo = compute_bar_geometry(&bar_args(&ty, &[]));
        assert_eq!(geo.left_px, 0.0);
        assert_eq!(geo.duration_px, 100.0); // 10s x 10
        assert_eq!(geo.held_extension_px, 0.0);
        assert_eq!(geo.cooldown_tail_px, 200.0); // (30 - 10) x 10
        assert_eq!(geo.zone_inner_px, None);
        assert_eq!(geo.tiers, vec![]);
        assert_eq!(geo.right_of_active_px, 200.0);
    }

    #[test]
    fn lane_edge_clip_widths_clip_to_remaining_seconds() {
        let ty = mit_type("test.normal");
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effect_time: 95.0,
            lane_duration_sec: 100.0,
            ..bar_args(&ty, &[])
        });
        assert_eq!(geo.left_px, 950.0);
        assert_eq!(geo.duration_px, 50.0); // min(10s, 5s) x 10
        assert_eq!(geo.cooldown_tail_px, 0.0); // nothing left after the active band
    }

    #[test]
    fn held_ability_at_min_duration_held_extension_px_fills_headroom_up_to_max() {
        let held = held_type();
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            active_sec: 5.0,
            effective_cd_sec: 120.0,
            ..bar_args(&held, &[])
        });
        assert_eq!(geo.duration_px, 50.0); // 5s active
        assert_eq!(geo.held_extension_px, 180.0); // 23 - 5 = 18s
        assert_eq!(geo.cooldown_tail_px, 970.0); // 120 - 23 = 97s
    }

    #[test]
    fn held_ability_at_max_duration_held_extension_px_is_0() {
        let held = held_type();
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            active_sec: 23.0,
            effective_cd_sec: 120.0,
            ..bar_args(&held, &[])
        });
        assert_eq!(geo.duration_px, 230.0);
        assert_eq!(geo.held_extension_px, 0.0);
        assert_eq!(geo.cooldown_tail_px, 970.0);
    }

    #[test]
    fn a_child_zone_past_the_active_end_adds_nothing_to_the_bar() {
        let parent = MitigationType {
            duration_seconds: 20.0,
            cooldown_seconds: 120.0,
            ..mit_type("test.zone-parent")
        };
        let sun_sign = MitigationType {
            duration_seconds: 15.0,
            execution_zone_seconds: Some(30.0),
            ..mit_type("test.sun-sign")
        };
        let children = [&sun_sign];
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 120.0,
            active_sec: 20.0,
            ..bar_args(&parent, &children)
        });
        assert_eq!(geo.duration_px, 200.0); // 20s active
        assert_eq!(geo.cooldown_tail_px, 1000.0); // 120 - 20 = 100s: the recast starts at the active end
        assert_eq!(geo.duration_px + geo.cooldown_tail_px, 1200.0); // the bar is the cooldown long
        assert_eq!(geo.zone_inner_px, None);
    }

    #[test]
    fn zone_inner_divine_caress_on_temperance_zone_inner_px_defined_when_child_zone_lt_parent() {
        let parent = MitigationType {
            duration_seconds: 20.0,
            cooldown_seconds: 120.0,
            ..mit_type("test.zone-parent")
        };
        let divine_caress = MitigationType {
            duration_seconds: 8.0,
            execution_zone_seconds: Some(10.0),
            ..mit_type("test.divine-caress")
        };
        let children = [&divine_caress];
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 120.0,
            active_sec: 20.0,
            ..bar_args(&parent, &children)
        });
        assert_eq!(geo.zone_inner_px, Some(100.0)); // 10s x 10
    }

    #[test]
    fn a_bar_is_as_long_as_its_effects_and_the_tail_backfills() {
        // A GCD barrier that the next cast replaced after 5 s, a shield used up at 12.
        let adloquium = MitigationType {
            duration_seconds: 30.0,
            cooldown_seconds: 2.5,
            gcd: true,
            ..mit_type("test.adloquium")
        };
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 2.5,
            active_sec: 5.0,
            ..bar_args(&adloquium, &[])
        });
        assert_eq!(geo.duration_px, 5.0 * PX);
        assert_eq!(geo.cooldown_tail_px, 0.0);
        assert_eq!(geo.right_of_active_px, 0.0);

        let shield = MitigationType {
            duration_seconds: 30.0,
            cooldown_seconds: 60.0,
            ..mit_type("test.shield")
        };
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 60.0,
            active_sec: 12.0,
            ..bar_args(&shield, &[])
        });
        assert_eq!(geo.duration_px, 120.0);
        assert_eq!(geo.cooldown_tail_px, 480.0); // 60 - 12: the footprint stays the recast
    }

    #[test]
    fn a_dispel_clips_the_band() {
        let ty = mit_type("test.both");
        let clipped = |dispelled_at, active_sec| {
            compute_bar_geometry(&ComputeBarGeometryArgs {
                dispelled_at,
                active_sec,
                ..bar_args(&ty, &[])
            })
            .duration_px
        };
        assert_eq!(clipped(Some(8.0), 10.0), 80.0);
        assert_eq!(clipped(Some(3.0), 4.0), 30.0);
        assert_eq!(clipped(None, 4.0), 40.0);
        // An effect that ends at or before the cast leaves no band.
        assert_eq!(clipped(None, 0.0), 0.0);
    }

    #[test]
    fn dispel_clip_active_band_truncates_cooldown_tail_backfills_the_freed_span() {
        let coat = MitigationType {
            duration_seconds: 10.0,
            cooldown_seconds: 120.0,
            ..mit_type("test.coat")
        };
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 120.0,
            active_sec: 10.0,
            dispelled_at: Some(8.0),
            ..bar_args(&coat, &[])
        });
        assert_eq!(geo.duration_px, 80.0); // 8s active (dispelled at t=8)
        assert_eq!(geo.cooldown_tail_px, 1120.0); // 120 - 8 = 112s: total footprint preserved
        assert_eq!(geo.duration_px + geo.cooldown_tail_px, 1200.0); // effective_cd_sec x px_per_sec
    }

    #[test]
    fn dispel_cancels_held_extension_held_extension_px_is_0_even_on_held_abilities() {
        let held = held_type();
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 120.0,
            active_sec: 10.0,
            dispelled_at: Some(8.0),
            ..bar_args(&held, &[])
        });
        assert_eq!(geo.duration_px, 80.0); // dispelled mid-hold
        assert_eq!(geo.held_extension_px, 0.0); // dispel kills the extension
    }

    #[test]
    fn right_of_active_px_invariant_sum_of_cooldown_tail_and_held_ext() {
        // Synthetic combo: held ability with a gated child whose exec zone exceeds
        // duration. No real ability today combines both, but the invariant must hold.
        let held_zoned = MitigationType {
            duration_seconds: 20.0,
            min_duration_seconds: Some(10.0),
            cooldown_seconds: 120.0,
            ..mit_type("test.held-zoned")
        };
        let zone_child = MitigationType {
            duration_seconds: 10.0,
            execution_zone_seconds: Some(30.0),
            ..mit_type("test.zone-child")
        };
        let children = [&zone_child];
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            effective_cd_sec: 120.0,
            active_sec: 15.0,
            ..bar_args(&held_zoned, &children)
        });
        // The tail starts after 15 s active + 5 s headroom: 120 - 20 = 100s.
        assert_eq!(geo.held_extension_px, 50.0); // (20 - 15) x 10
        assert_eq!(geo.cooldown_tail_px, 1000.0);
        assert_eq!(
            geo.right_of_active_px,
            geo.cooldown_tail_px + geo.held_extension_px
        );
        assert_eq!(geo.right_of_active_px, 1050.0);
    }

    #[test]
    fn tier_overlay_clipping_straddling_tier_clips_to_visible_active_tier_past_active_is_skipped() {
        let tiered = MitigationType {
            duration_seconds: 8.0,
            cooldown_seconds: 30.0,
            tiers: Some(vec![
                Tier {
                    offset_seconds: 0.0,
                    duration_seconds: 4.0,
                    mitigation_per_type: MitPerType::with_all(10.0),
                },
                Tier {
                    offset_seconds: 6.0,
                    duration_seconds: 5.0,
                    mitigation_per_type: MitPerType::with_all(5.0),
                }, // straddles
                Tier {
                    offset_seconds: 10.0,
                    duration_seconds: 2.0,
                    mitigation_per_type: MitPerType::with_all(5.0),
                }, // fully past
            ]),
            ..mit_type("test.tiered")
        };
        let geo = compute_bar_geometry(&ComputeBarGeometryArgs {
            active_sec: 8.0,
            effective_cd_sec: 30.0,
            ..bar_args(&tiered, &[])
        });
        assert_eq!(
            geo.tiers,
            vec![
                BarTierGeometry {
                    offset_sec: 0.0,
                    left_px: 0.0,
                    width_px: 40.0
                }, // tier 1, full
                BarTierGeometry {
                    offset_sec: 6.0,
                    left_px: 60.0,
                    width_px: 20.0
                }, // tier 2 clipped from 5s to 2s
            ]
        );
    }

    #[test]
    fn a_child_icon_sits_on_its_cast_second() {
        assert_eq!(child_icon_left_px(5.0, 0.0, PX), 50.0); // (5 - 0) x 10
        assert_eq!(child_icon_left_px(85.0, 80.0, PX), 50.0);
    }

    // ─── Effect rows ────────────────────────────────────────────────────────

    fn span(kind: EffectKind, name: &str, start: f64, end: f64) -> EffectSpan {
        EffectSpan {
            kind,
            name: name.to_string(),
            main: false,
            start,
            end,
            armed_until: None,
            cause: SpanEnd::Natural,
            ended_by: None,
            holders: Vec::new(),
            continues_on: None,
            continued_from: None,
            extended_from: None,
            ticks: Vec::new(),
            counts: false,
        }
    }

    fn holders(ends: &[(f64, SpanEnd)]) -> Vec<HolderSpan> {
        ends.iter()
            .enumerate()
            .map(|(slot_index, (end, cause))| HolderSpan {
                slot_index,
                end: *end,
                cause: *cause,
            })
            .collect()
    }

    fn rows_args<'a>(spans: &'a [EffectSpan], bar_height_px: f64) -> EffectRowsArgs<'a> {
        EffectRowsArgs {
            cast_time: 0.0,
            spans,
            children: &[],
            px_per_sec: PX,
            lane_end_sec: 600.0,
            bar_height_px,
            icon_right_px: 17.0,
        }
    }

    fn row_heights(geo: &EffectGeometry) -> Vec<(f64, f64)> {
        geo.rows.iter().map(|r| (r.top_px, r.height_px)).collect()
    }

    #[test]
    fn rows_split_the_bar_evenly_and_share_a_border_line() {
        let two = [
            span(EffectKind::Barrier, "Shield", 0.0, 8.0),
            span(EffectKind::Regen, "Regen", 0.0, 15.0),
        ];
        // Icon size 24: bar 26 px, two rows of 13.
        assert_eq!(
            row_heights(&compute_effect_rows(&rows_args(&two, 26.0))),
            vec![(0.0, 13.0), (12.0, 14.0)]
        );
        // Icon size 16: bar 18 px, two rows of 9.
        assert_eq!(
            row_heights(&compute_effect_rows(&rows_args(&two, 18.0))),
            vec![(0.0, 9.0), (8.0, 10.0)]
        );
        let one = [span(EffectKind::Mitigation, "Rampart", 0.0, 20.0)];
        assert_eq!(
            row_heights(&compute_effect_rows(&rows_args(&one, 26.0))),
            vec![(0.0, 26.0)]
        );
    }

    #[test]
    fn three_rows_only_from_icon_size_25_and_a_third_span_shares_the_last_row() {
        let three = [
            span(EffectKind::Mitigation, "A", 0.0, 5.0),
            span(EffectKind::Barrier, "B", 0.0, 8.0),
            span(EffectKind::Regen, "C", 4.0, 12.0),
        ];
        assert_eq!(max_effect_rows(26.0), 2);
        assert_eq!(max_effect_rows(27.0), 3);
        let geo = compute_effect_rows(&rows_args(&three, 27.0));
        assert_eq!(geo.rows.len(), 3);
        assert_eq!(geo.rows[0].height_px, 9.0);
        // At 24 the third span shares the second row and an earlier span wins an overlap.
        let geo = compute_effect_rows(&rows_args(&three, 26.0));
        assert_eq!(geo.rows.len(), 2);
        let second: Vec<(PieceLook, f64, f64)> = geo
            .pieces
            .iter()
            .filter(|p| p.row == 1)
            .map(|p| (p.look, p.left_px, p.width_px))
            .collect();
        // B runs 0..8 (80 px); C would start at 4 but only fills from 8 to 12.
        assert_eq!(
            second,
            vec![
                (PieceLook::Barrier, 0.0, 80.0),
                (PieceLook::Regen, 80.0, 40.0)
            ]
        );
    }

    #[test]
    fn shake_it_off_is_a_barrier_row_to_its_end_over_a_regen_row() {
        // The shield is used up at 8 with the cast at 4: 0..4 px from the cast.
        let mut barrier = span(EffectKind::Barrier, "Shake It Off", 4.0, 8.0);
        barrier.cause = SpanEnd::Absorbed;
        let regen = span(EffectKind::Regen, "Shake It Off regen", 4.0, 19.0);
        let spans = [barrier, regen];
        let geo = compute_effect_rows(&EffectRowsArgs {
            cast_time: 4.0,
            ..rows_args(&spans, 26.0)
        });
        let pieces: Vec<(usize, PieceLook, f64, f64)> = geo
            .pieces
            .iter()
            .map(|p| (p.row, p.look, p.left_px, p.width_px))
            .collect();
        assert_eq!(
            pieces,
            vec![
                (0, PieceLook::Barrier, 0.0, 40.0),
                (1, PieceLook::Regen, 0.0, 150.0)
            ]
        );
        assert_eq!(geo.end_px, 150.0);
        // The used-up barrier ends in a cap at its right edge.
        let caps: Vec<_> = geo
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::AbsorbedCap)
            .map(|m| (m.row, m.left_px, m.width_px))
            .collect();
        assert_eq!(caps, vec![(0, 37.0, 3.0)]);
    }

    #[test]
    fn an_armed_effect_waits_then_runs_from_its_trigger() {
        // Riddle of Earth at 0: main 0..10, Earth's Resolve armed to 4, running to 19.
        let main = span(EffectKind::Mitigation, "Riddle of Earth", 0.0, 10.0);
        let mut regen = span(EffectKind::Regen, "Earth's Resolve", 0.0, 19.0);
        regen.armed_until = Some(4.0);
        let spans = [main, regen];
        let geo = compute_effect_rows(&rows_args(&spans, 26.0));
        let second: Vec<(PieceLook, f64, f64)> = geo
            .pieces
            .iter()
            .filter(|p| p.row == 1)
            .map(|p| (p.look, p.left_px, p.width_px))
            .collect();
        assert_eq!(
            second,
            vec![
                (PieceLook::Armed, 0.0, 40.0),
                (PieceLook::Regen, 40.0, 150.0)
            ]
        );
        let tick: Vec<_> = geo
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::TriggerTick)
            .map(|m| (m.row, m.left_px, m.at))
            .collect();
        assert_eq!(tick, vec![(1, 39.0, 4.0)]);

        // Never triggered: the armed row runs the 10 s only, with no trigger tick.
        let mut waiting = span(EffectKind::Regen, "Earth's Resolve", 0.0, 10.0);
        waiting.armed_until = Some(10.0);
        waiting.cause = SpanEnd::NotTriggered;
        let spans = [waiting];
        let geo = compute_effect_rows(&rows_args(&spans, 26.0));
        assert_eq!(geo.pieces.len(), 1);
        assert_eq!(geo.pieces[0].look, PieceLook::Armed);
        assert_eq!(geo.pieces[0].width_px, 100.0);
        assert!(geo.marks.is_empty());
    }

    #[test]
    fn a_pending_heal_ends_in_a_result_block_wherever_it_resolved() {
        let mut heal = span(EffectKind::PendingHeal, "Excogitation", 0.0, 20.0);
        heal.armed_until = Some(20.0);
        heal.cause = SpanEnd::Triggered;
        let spans = [heal.clone()];
        let geo = compute_effect_rows(&rows_args(&spans, 26.0));
        let blocks: Vec<_> = geo
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::ResultBlock)
            .map(|m| (m.left_px, m.width_px, m.at))
            .collect();
        // Wide as a second, at least 8 px; its right edge is the end.
        assert_eq!(blocks, vec![(190.0, 10.0, 20.0)]);
        heal.cause = SpanEnd::Expired;
        heal.end = 45.0;
        heal.armed_until = Some(45.0);
        let geo = compute_effect_rows(&EffectRowsArgs {
            px_per_sec: 4.0,
            ..rows_args(&[heal], 26.0)
        });
        let block = geo
            .marks
            .iter()
            .find(|m| m.kind == MarkKind::ResultBlock)
            .unwrap();
        assert_eq!((block.left_px, block.width_px), (172.0, 8.0));
    }

    #[test]
    fn a_renewing_barrier_gets_weaker_after_each_break_and_ticks_where_it_broke() {
        // Six shields: ticks at 1 and 3 leave 4 and 3 renewals of 5.
        let mut panhaima = span(EffectKind::Barrier, "Panhaima's Soma", 0.0, 8.0);
        panhaima.ticks = vec![
            SpanTick {
                at: 1.0,
                kind: SpanTickKind::ShieldBroke,
                left: 4,
            },
            SpanTick {
                at: 3.0,
                kind: SpanTickKind::ShieldBroke,
                left: 3,
            },
        ];
        let spans = [panhaima];
        let geo = compute_effect_rows(&rows_args(&spans, 26.0));
        let strengths: Vec<(f64, f64)> = geo
            .pieces
            .iter()
            .map(|p| (p.left_px, (p.strength * 1000.0).round() / 1000.0))
            .collect();
        // 0.45 + 0.55 * left / 5
        assert_eq!(strengths, vec![(0.0, 1.0), (10.0, 0.89), (30.0, 0.78)]);
        let ticks: Vec<_> = geo
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::BreakTick)
            .map(|m| (m.left_px, m.stacks_left, m.show_number))
            .collect();
        // The first tick has 20 px to the next one, the last 50 px to the end.
        assert_eq!(ticks, vec![(9.0, Some(4), true), (29.0, Some(3), true)]);
    }

    #[test]
    fn a_hit_counter_ticks_per_stack() {
        let mut bell = span(EffectKind::Window, "Liturgy of the Bell", 0.0, 6.0);
        bell.cause = SpanEnd::Triggered;
        bell.ticks = (0..5)
            .map(|i| SpanTick {
                at: 1.0 + f64::from(i),
                kind: SpanTickKind::StackUsed,
                left: 4 - i as u8,
            })
            .collect();
        let spans = [bell];
        let geo = compute_effect_rows(&rows_args(&spans, 26.0));
        let stacks: Vec<_> = geo
            .marks
            .iter()
            .filter(|m| m.kind == MarkKind::StackTick)
            .map(|m| m.stacks_left)
            .collect();
        assert_eq!(stacks, vec![Some(4), Some(3), Some(2), Some(1), Some(0)]);
        // At 10 px a second a stretch between two stacks is 10 px: no room for a number.
        assert!(geo.marks.iter().all(|m| !m.show_number));
    }

    #[test]
    fn a_party_barrier_steps_down_as_holders_lose_it() {
        // Consolation: six holders absorbed it at 10, two tanks keep it to 32.
        let mut veil = span(EffectKind::Barrier, "Seraphic Veil", 2.0, 32.0);
        veil.holders = holders(&[
            (32.0, SpanEnd::Natural),
            (32.0, SpanEnd::Natural),
            (10.0, SpanEnd::Absorbed),
            (10.0, SpanEnd::Absorbed),
            (10.0, SpanEnd::Absorbed),
            (10.0, SpanEnd::Absorbed),
            (10.0, SpanEnd::Absorbed),
            (10.0, SpanEnd::Absorbed),
        ]);
        let spans = [veil];
        let geo = compute_effect_rows(&EffectRowsArgs {
            cast_time: 2.0,
            ..rows_args(&spans, 26.0)
        });
        let pieces: Vec<(f64, f64, f64)> = geo
            .pieces
            .iter()
            .map(|p| (p.left_px, p.width_px, p.strength))
            .collect();
        // 2 of 8 holders is 0.25, floored at 0.30.
        assert_eq!(pieces, vec![(0.0, 80.0, 1.0), (80.0, 220.0, 0.30)]);
        // A break tick where the six lost it, and no cap (it did not end there).
        let kinds: Vec<_> = geo.marks.iter().map(|m| (m.kind, m.left_px)).collect();
        assert_eq!(kinds, vec![(MarkKind::BreakTick, 79.0)]);
    }

    #[test]
    fn a_barrier_taken_over_ends_in_a_hand_over_cap_and_continues_in_another() {
        // Adloquium 0..20 spread at 20; Deployment Tactics holds 20..30.
        let mut galvanize = span(EffectKind::Barrier, "Galvanize", 0.0, 20.0);
        galvanize.cause = SpanEnd::Spread;
        galvanize.continues_on = Some("deploy".to_string());
        let geo = compute_effect_rows(&rows_args(&[galvanize], 26.0));
        let cap = geo
            .marks
            .iter()
            .find(|m| m.kind == MarkKind::HandOverTo)
            .unwrap();
        // Row 26 px high: the arrow is 12 px, the block 16, at the right end.
        assert_eq!((cap.left_px, cap.width_px), (184.0, 16.0));

        let mut received = span(EffectKind::Barrier, "Galvanize", 20.0, 30.0);
        received.continued_from = Some("adloquium".to_string());
        let geo = compute_effect_rows(&EffectRowsArgs {
            cast_time: 20.0,
            ..rows_args(&[received], 26.0)
        });
        let cap = geo
            .marks
            .iter()
            .find(|m| m.kind == MarkKind::HandOverFrom)
            .unwrap();
        // Directly right of the icon, not under it.
        assert_eq!(cap.left_px, 17.0);
    }

    #[test]
    fn a_hand_over_mark_starts_at_the_edge_of_a_flush_left_icon() {
        // A 26 px bar holds a 24 px icon at its left edge: the mark sits right of it.
        let mut received = span(EffectKind::Barrier, "Galvanize", 0.0, 10.0);
        received.continued_from = Some("adloquium".to_string());
        let geo = compute_effect_rows(&EffectRowsArgs {
            icon_right_px: 24.0,
            ..rows_args(&[received], 26.0)
        });
        let cap = geo
            .marks
            .iter()
            .find(|m| m.kind == MarkKind::HandOverFrom)
            .unwrap();
        assert_eq!(cap.left_px, 24.0);
    }

    #[test]
    fn a_hand_over_arrow_is_never_as_tall_as_its_row() {
        let mut galvanize = span(EffectKind::Barrier, "Galvanize", 0.0, 20.0);
        galvanize.continues_on = Some("deploy".to_string());
        let spans = [galvanize.clone(), span(EffectKind::Regen, "R", 0.0, 5.0)];
        // Icon size 16: two rows of 9, the arrow is 6 px.
        let geo = compute_effect_rows(&rows_args(&spans, 18.0));
        let cap = geo
            .marks
            .iter()
            .find(|m| m.kind == MarkKind::HandOverTo)
            .unwrap();
        assert_eq!(cap.width_px, 10.0);
    }

    #[test]
    fn an_extended_window_is_drawn_fainter_after_where_it_was_extended() {
        let mut horoscope = span(EffectKind::Mitigation, "Horoscope", 0.0, 35.0);
        horoscope.extended_from = Some(10.0);
        let geo = compute_effect_rows(&rows_args(&[horoscope], 26.0));
        let pieces: Vec<(PieceLook, f64, f64)> = geo
            .pieces
            .iter()
            .map(|p| (p.look, p.left_px, p.width_px))
            .collect();
        assert_eq!(
            pieces,
            vec![
                (PieceLook::Mitigation, 0.0, 100.0),
                (PieceLook::Extension, 100.0, 250.0)
            ]
        );
    }

    #[test]
    fn a_death_trigger_is_armed_until_it_fires() {
        // Armed for 4 s, then Walking Dead to 14.
        let mut dead = span(EffectKind::Window, "Walking Dead", 0.0, 14.0);
        dead.armed_until = Some(4.0);
        let geo = compute_effect_rows(&rows_args(&[dead], 26.0));
        let looks: Vec<_> = geo.pieces.iter().map(|p| (p.look, p.width_px)).collect();
        assert_eq!(
            looks,
            vec![(PieceLook::Armed, 40.0), (PieceLook::Mitigation, 100.0)]
        );
    }

    #[test]
    fn effects_are_cut_at_the_end_of_the_lane() {
        let regen = span(EffectKind::Regen, "R", 95.0, 110.0);
        let geo = compute_effect_rows(&EffectRowsArgs {
            cast_time: 95.0,
            lane_end_sec: 100.0,
            ..rows_args(&[regen], 26.0)
        });
        assert_eq!(geo.pieces[0].width_px, 50.0);
        assert_eq!(geo.end_px, 50.0);
    }

    #[test]
    fn children_share_the_bottom_row_and_the_casts_own_rows_shrink() {
        // Summon Seraph's window, Consolation's two veils in the bottom row.
        let window = span(EffectKind::Window, "Summon Seraph", 0.0, 22.0);
        let first = span(EffectKind::Barrier, "Seraphic Veil", 1.0, 3.0);
        let second = span(EffectKind::Barrier, "Seraphic Veil", 3.0, 12.0);
        let spans = [window];
        let kids = [
            ChildSpans {
                spans: std::slice::from_ref(&first),
                shift_sec: 0.0,
            },
            ChildSpans {
                spans: std::slice::from_ref(&second),
                shift_sec: 0.0,
            },
        ];
        let geo = compute_effect_rows(&EffectRowsArgs {
            children: &kids,
            ..rows_args(&spans, 26.0)
        });
        assert_eq!(geo.rows.len(), 2);
        let bottom: Vec<(Option<usize>, f64, f64)> = geo
            .pieces
            .iter()
            .filter(|p| p.row == 1)
            .map(|p| (p.of.child, p.left_px, p.width_px))
            .collect();
        assert_eq!(bottom, vec![(Some(0), 10.0, 20.0), (Some(1), 30.0, 90.0)]);
        // The window keeps the top row and its full length.
        let top = geo.pieces.iter().find(|p| p.row == 0).unwrap();
        assert_eq!(top.width_px, 220.0);
        // A child that is dragged moves its pieces by the shift.
        let moved = [ChildSpans {
            spans: std::slice::from_ref(&first),
            shift_sec: 2.0,
        }];
        let geo = compute_effect_rows(&EffectRowsArgs {
            children: &moved,
            ..rows_args(&spans, 26.0)
        });
        let piece = geo.pieces.iter().find(|p| p.row == 1).unwrap();
        assert_eq!(piece.left_px, 30.0);
    }

    #[test]
    fn a_childs_armed_part_is_not_drawn() {
        let mut aura = span(EffectKind::Regen, "Divine Aura", 5.0, 23.0);
        aura.armed_until = Some(8.0);
        let kids = [ChildSpans {
            spans: std::slice::from_ref(&aura),
            shift_sec: 0.0,
        }];
        let geo = compute_effect_rows(&EffectRowsArgs {
            children: &kids,
            ..rows_args(&[], 26.0)
        });
        assert_eq!(geo.rows.len(), 1);
        assert_eq!(geo.pieces.len(), 1);
        assert_eq!(geo.pieces[0].look, PieceLook::Regen);
        assert_eq!(geo.pieces[0].left_px, 80.0);
    }

    #[test]
    fn no_spans_no_rows() {
        let geo = compute_effect_rows(&rows_args(&[], 26.0));
        assert_eq!(geo, EffectGeometry::default());
    }

    #[test]
    fn the_look_of_an_effect_follows_its_kind() {
        assert_eq!(
            PieceLook::of_kind(EffectKind::Window),
            PieceLook::Mitigation
        );
        assert_eq!(PieceLook::of_kind(EffectKind::Barrier), PieceLook::Barrier);
        assert_eq!(
            PieceLook::of_kind(EffectKind::PendingHeal),
            PieceLook::Regen
        );
    }
}
