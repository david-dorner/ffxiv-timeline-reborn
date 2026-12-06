//! Per-column width and visibility of the Simple Timeline View's fixed columns
//! (Time, Ability, Type, Damage). The live grid and the image export both resolve
//! their widths through [`ColumnLayout::resolve`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::view_state::{COLUMN_WIDTH_MAX, COLUMN_WIDTH_MIN};

/// Narrowest and widest a fixed column can be dragged, in px.
pub const FIXED_COLUMN_MIN_PX: f32 = 28.0;
pub const FIXED_COLUMN_MAX_PX: f32 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixedColumn {
    Time,
    Ability,
    Type,
    Damage,
}

impl FixedColumn {
    /// In display order.
    pub const ALL: [FixedColumn; 4] = [
        FixedColumn::Time,
        FixedColumn::Ability,
        FixedColumn::Type,
        FixedColumn::Damage,
    ];

    /// The header text.
    pub fn label(self) -> &'static str {
        match self {
            FixedColumn::Time => "Time",
            FixedColumn::Ability => "Ability",
            FixedColumn::Type => "Type",
            FixedColumn::Damage => "Damage",
        }
    }

    /// Every column but Ability can be hidden: a row without a name says nothing.
    pub fn can_hide(self) -> bool {
        self != FixedColumn::Ability
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// User choices for the fixed columns. The default is every column shown at its
/// automatic width.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColumnLayout {
    /// A dragged width per column; `None` keeps the automatic one.
    #[serde(default)]
    widths: [Option<f32>; 4],
    #[serde(default)]
    hidden: [bool; 4],
    /// A dragged width (px, the Slot column's content width) per roster slot id.
    #[serde(default)]
    slot_widths: BTreeMap<String, f32>,
}

impl ColumnLayout {
    /// The default layout, usable in a `const`.
    pub const fn new() -> Self {
        Self {
            widths: [None; 4],
            hidden: [false; 4],
            slot_widths: BTreeMap::new(),
        }
    }

    /// The layout with every width back inside its allowed range (a hand-edited or old
    /// settings file); a width that is not a finite number is dropped.
    pub fn sanitized(mut self) -> Self {
        for w in &mut self.widths {
            *w = w
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(FIXED_COLUMN_MIN_PX, FIXED_COLUMN_MAX_PX).round());
        }
        self.slot_widths.retain(|_, v| v.is_finite());
        for v in self.slot_widths.values_mut() {
            *v = v
                .clamp(COLUMN_WIDTH_MIN as f32, COLUMN_WIDTH_MAX as f32)
                .round();
        }
        self
    }

    /// Sets a dragged width, clamped to the allowed range; a non-finite value is ignored.
    pub fn set_width(&mut self, col: FixedColumn, px: f32) {
        if px.is_finite() {
            self.widths[col.index()] =
                Some(px.clamp(FIXED_COLUMN_MIN_PX, FIXED_COLUMN_MAX_PX).round());
        }
    }

    /// Sets one Slot column's dragged content width, clamped to the Slot width range; a
    /// non-finite value is ignored.
    pub fn set_slot_width(&mut self, slot_id: &str, px: f32) {
        if px.is_finite() {
            let px = px.clamp(COLUMN_WIDTH_MIN as f32, COLUMN_WIDTH_MAX as f32);
            self.slot_widths.insert(slot_id.to_owned(), px.round());
        }
    }

    /// Forgets the dragged widths of slots `keep` rejects, so the settings file does
    /// not collect the ids of every plan ever resized.
    pub fn retain_slots(&mut self, keep: impl Fn(&str) -> bool) {
        self.slot_widths.retain(|id, _| keep(id));
    }

    /// The content width of a Slot column: its dragged width, else `default_px`.
    pub fn slot_width(&self, slot_id: &str, default_px: f32) -> f32 {
        self.slot_widths.get(slot_id).copied().unwrap_or(default_px)
    }

    /// Back to the automatic width.
    pub fn reset_width(&mut self, col: FixedColumn) {
        self.widths[col.index()] = None;
    }

    /// Hides or shows a column; returns false (and does nothing) for one that cannot hide.
    pub fn set_hidden(&mut self, col: FixedColumn, hidden: bool) -> bool {
        if hidden && !col.can_hide() {
            return false;
        }
        self.hidden[col.index()] = hidden;
        true
    }

    pub fn is_hidden(&self, col: FixedColumn) -> bool {
        self.hidden[col.index()]
    }

    /// The columns shown, in display order.
    pub fn visible(&self) -> Vec<FixedColumn> {
        FixedColumn::ALL
            .into_iter()
            .filter(|c| !self.is_hidden(*c))
            .collect()
    }

    /// The width to draw `col` at, given its automatic (measured) width: `None` when
    /// hidden, else the dragged width, else the automatic one, both clamped.
    pub fn resolve(&self, col: FixedColumn, auto_px: f32) -> Option<f32> {
        if self.is_hidden(col) {
            return None;
        }
        let px = self.widths[col.index()].unwrap_or(auto_px);
        Some(px.clamp(FIXED_COLUMN_MIN_PX, FIXED_COLUMN_MAX_PX))
    }

    /// Whether anything differs from the default.
    pub fn is_default(&self) -> bool {
        *self == ColumnLayout::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shows_everything_at_the_automatic_width() {
        let l = ColumnLayout::default();
        assert!(l.is_default());
        assert_eq!(l.visible().len(), 4);
        assert_eq!(l.resolve(FixedColumn::Time, 60.0), Some(60.0));
    }

    #[test]
    fn dragged_widths_clamp_and_reset() {
        let mut l = ColumnLayout::default();
        l.set_width(FixedColumn::Type, 5.0);
        assert_eq!(
            l.resolve(FixedColumn::Type, 80.0),
            Some(FIXED_COLUMN_MIN_PX)
        );
        l.set_width(FixedColumn::Type, 9999.0);
        assert_eq!(
            l.resolve(FixedColumn::Type, 80.0),
            Some(FIXED_COLUMN_MAX_PX)
        );
        l.set_width(FixedColumn::Type, f32::NAN);
        assert_eq!(
            l.resolve(FixedColumn::Type, 80.0),
            Some(FIXED_COLUMN_MAX_PX)
        );
        l.reset_width(FixedColumn::Type);
        assert_eq!(l.resolve(FixedColumn::Type, 80.0), Some(80.0));
        // An automatic width outside the range is clamped too.
        assert_eq!(l.resolve(FixedColumn::Time, 1.0), Some(FIXED_COLUMN_MIN_PX));
    }

    #[test]
    fn retain_slots_drops_widths_of_unknown_slots() {
        let mut c = ColumnLayout::default();
        c.set_slot_width("a", 200.0);
        c.set_slot_width("b", 220.0);
        c.retain_slots(|id| id == "a");
        assert_eq!(c.slot_width("a", 1.0), 200.0);
        assert_eq!(c.slot_width("b", 1.0), 1.0);
    }

    #[test]
    fn slot_widths_are_per_slot_clamped_and_reset_with_the_layout() {
        let mut l = ColumnLayout::default();
        assert_eq!(l.slot_width("a", 90.0), 90.0);
        l.set_slot_width("a", 130.4);
        l.set_slot_width("b", 5.0);
        l.set_slot_width("c", f32::NAN);
        assert_eq!(l.slot_width("a", 90.0), 130.0);
        assert_eq!(l.slot_width("b", 90.0), COLUMN_WIDTH_MIN as f32);
        assert_eq!(l.slot_width("c", 90.0), 90.0);
        assert!(!l.is_default());
        let back: ColumnLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert!(ColumnLayout::default().is_default());
    }

    #[test]
    fn hidden_columns_resolve_to_none_and_ability_stays() {
        let mut l = ColumnLayout::default();
        assert!(l.set_hidden(FixedColumn::Damage, true));
        assert!(!l.set_hidden(FixedColumn::Ability, true));
        assert_eq!(l.resolve(FixedColumn::Damage, 70.0), None);
        assert_eq!(
            l.visible(),
            vec![FixedColumn::Time, FixedColumn::Ability, FixedColumn::Type]
        );
        assert!(l.set_hidden(FixedColumn::Damage, false));
        assert!(l.is_default());
    }

    #[test]
    fn round_trips_through_json_and_reads_an_empty_object() {
        let mut l = ColumnLayout::default();
        l.set_width(FixedColumn::Ability, 200.0);
        l.set_hidden(FixedColumn::Type, true);
        let back: ColumnLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert!(serde_json::from_str::<ColumnLayout>("{}")
            .unwrap()
            .is_default());
    }
}
