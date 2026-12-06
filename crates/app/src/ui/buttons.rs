//! The data of every plain button kind.
//!
//! `ButtonKind` names a button style (or the family of buttons that share one rule
//! set) and [`ButtonKind::style`] returns its values: colours of the rest / hover /
//! active / disabled states, padding and font size in rem, weight, radius, border,
//! size, uppercase and letter-spacing. [`super::controls::AppButton`] renders them
//! with `ButtonLook::Kind(..)`.
//!
//! Colours are theme tokens. None of these kinds has a transition, so states switch
//! instantly.

use super::theme::*;

/// The two control sizes of the app.
///
/// `Regular` is 28px high with 0.85rem text (modals, form submit rows, home and
/// wizard); `Compact` is 24px high with 0.72rem text (editor toolbars, sidebars, inline
/// rows and popovers). For [`ButtonKind::IconButton`] the square is 24px (`Regular`,
/// toolbars) or 20px (`Compact`, rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    Regular,
    Compact,
}

impl ButtonSize {
    pub const fn height(self) -> f32 {
        match self {
            ButtonSize::Regular => CONTROL_HEIGHT_REGULAR,
            ButtonSize::Compact => CONTROL_HEIGHT_COMPACT,
        }
    }

    /// Font size in rem.
    pub const fn font(self) -> f32 {
        match self {
            ButtonSize::Regular => 0.85,
            ButtonSize::Compact => 0.72,
        }
    }

    /// Horizontal padding in rem.
    pub const fn pad_x(self) -> f32 {
        match self {
            ButtonSize::Regular => 0.9,
            ButtonSize::Compact => 0.6,
        }
    }
}

/// One visual state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Skin {
    pub bg: Token,
    pub border: Token,
    pub fg: Token,
}

const fn skin(bg: Token, border: Token, fg: Token) -> Skin {
    Skin { bg, border, fg }
}

/// Every value of a button kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KindStyle {
    /// Short description of where the button is used.
    pub description: &'static str,
    pub rest: Skin,
    pub hover: Skin,
    pub active: Skin,
    pub disabled: Skin,
    /// Opacity while disabled (1.0 = the kind styles disabled with colours).
    pub disabled_opacity: f32,
    /// Whether hover colours still apply while disabled.
    pub hover_when_disabled: bool,
    /// Not-allowed cursor while disabled (else the pointer cursor).
    pub not_allowed_when_disabled: bool,
    /// Padding in rem.
    pub pad_x: f32,
    pub pad_y: f32,
    /// Font size in rem.
    pub font: f32,
    pub weight: u16,
    /// Unitless line height; 0.0 is the font's normal height (see `theme::line_normal`).
    pub line_height: f32,
    /// Corner radius in px.
    pub radius: f32,
    /// Border width in px (0 for none).
    pub border_w: f32,
    pub dashed: bool,
    pub underline: bool,
    /// Uppercase text with this letter spacing (em).
    pub upper_tracking: Option<f32>,
    /// Fixed width / height / min-width in px; `full_width` fills the parent's width.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub min_width: Option<f32>,
    pub full_width: bool,
    /// Static spread shadow (no offset or blur): colour and spread.
    pub ring: Option<(Token, f32)>,
    /// Icon size in px (the default is 15).
    pub icon_px: Option<f32>,
}

const BASE: KindStyle = KindStyle {
    description: "",
    rest: skin(CLEAR, CLEAR, TEXT),
    hover: skin(CLEAR, CLEAR, TEXT),
    active: skin(CLEAR, CLEAR, TEXT),
    disabled: skin(CLEAR, CLEAR, TEXT),
    disabled_opacity: 1.0,
    hover_when_disabled: false,
    not_allowed_when_disabled: true,
    pad_x: 0.0,
    pad_y: 0.0,
    font: 1.0,
    weight: 400,
    line_height: 0.0,
    radius: 0.0,
    border_w: 0.0,
    dashed: false,
    underline: false,
    upper_tracking: None,
    width: None,
    height: None,
    min_width: None,
    full_width: false,
    ring: None,
    icon_px: None,
};

const fn primary(size: ButtonSize) -> KindStyle {
    KindStyle {
        description: "Primary button",
        rest: skin(ACCENT, CLEAR, TEXT_ON_ACCENT),
        hover: skin(ACCENT, CLEAR, TEXT_ON_ACCENT),
        active: skin(ACCENT, CLEAR, TEXT_ON_ACCENT),
        disabled: skin(BG_DISABLED, CLEAR, TEXT_ON_DISABLED),
        pad_x: size.pad_x(),
        font: size.font(),
        height: Some(size.height()),
        weight: 600,
        radius: 4.0,
        border_w: 1.0,
        ..BASE
    }
}

const fn secondary(size: ButtonSize) -> KindStyle {
    KindStyle {
        description: "Secondary button",
        rest: skin(BG_BUTTON, BORDER_BUTTON, TEXT_LINK),
        hover: skin(BG_BUTTON_HOVER, BORDER_BUTTON_HOVER, TEXT_MENU_HOVER),
        active: skin(BG_BUTTON_ACTIVE, BORDER_BUTTON_HOVER, TEXT_MENU_HOVER),
        disabled: skin(BG_BUTTON_DISABLED, BORDER, TEXT_DISABLED),
        ..primary(size)
    }
}

const fn danger(size: ButtonSize) -> KindStyle {
    KindStyle {
        description: "Danger button",
        rest: skin(DANGER_FILL, DANGER_FILL_BORDER, DANGER_FILL_TEXT),
        hover: skin(DANGER_FILL_HOVER, DANGER_FILL_BORDER, DANGER_FILL_TEXT),
        active: skin(DANGER_FILL_HOVER, DANGER_FILL_BORDER, DANGER_FILL_TEXT),
        ..primary(size)
    }
}

const fn link(size: ButtonSize) -> KindStyle {
    KindStyle {
        description: "Link button",
        rest: skin(CLEAR, CLEAR, TEXT_LINK),
        hover: skin(CLEAR, CLEAR, TEXT_LINK),
        active: skin(CLEAR, CLEAR, TEXT_LINK),
        // Only the update-notice modal disables a link button.
        disabled: skin(CLEAR, CLEAR, TEXT_LINK_DISABLED),
        font: size.font(),
        underline: true,
        ..BASE
    }
}

const HEADER_LINK: KindStyle = KindStyle {
    description: "Panel header link",
    rest: skin(BG_BUTTON, BORDER_BUTTON, TEXT_LINK),
    hover: skin(BG_BUTTON_HOVER, BORDER_BUTTON_HOVER, TEXT_MENU_HOVER),
    active: skin(BG_BUTTON_ACTIVE, BORDER_BUTTON_HOVER, TEXT_MENU_HOVER),
    disabled: skin(BG_BUTTON, BORDER_BUTTON, TEXT_LINK),
    pad_x: 0.5,
    pad_y: 0.2,
    font: 0.72,
    line_height: 1.1,
    radius: 4.0,
    border_w: 1.0,
    ..BASE
};

const DASHED_ADD: KindStyle = KindStyle {
    description: "Dashed add button",
    rest: skin(CLEAR, SELECTION_BORDER, TEXT_LINK),
    hover: skin(BG_SELECTED, SELECTION_BORDER, TEXT_LINK),
    active: skin(BG_SELECTED, SELECTION_BORDER, TEXT_LINK),
    disabled: skin(CLEAR, SELECTION_BORDER, TEXT_LINK),
    pad_x: 0.35,
    pad_y: 0.35,
    font: 0.8,
    radius: 4.0,
    border_w: 1.0,
    dashed: true,
    full_width: true,
    ..BASE
};

const fn icon_button(size: ButtonSize) -> KindStyle {
    let side = match size {
        ButtonSize::Regular => 24.0,
        ButtonSize::Compact => 20.0,
    };
    KindStyle {
        description: "Icon button",
        rest: skin(BG_FIELD, BORDER_CHEVRON, TEXT_LABEL),
        hover: skin(GRID_PICKER_ITEM_HOVER, BORDER_CHEVRON_HOVER, TEXT_STRONG),
        active: skin(GRID_PICKER_ITEM_HOVER, BORDER_CHEVRON_HOVER, TEXT_STRONG),
        disabled: skin(BG_FIELD, BORDER_CHEVRON, TEXT_LABEL),
        font: 0.85,
        line_height: 1.0,
        radius: 3.0,
        border_w: 1.0,
        width: Some(side),
        height: Some(side),
        not_allowed_when_disabled: false,
        icon_px: Some(14.0),
        ..BASE
    }
}

const CLOSE_GLYPH: KindStyle = KindStyle {
    description: "Close glyph of modals, popovers and inspectors",
    rest: skin(CLEAR, CLEAR, TEXT_MUTED),
    hover: skin(CLEAR, CLEAR, TEXT_STRONG),
    active: skin(CLEAR, CLEAR, TEXT_STRONG),
    disabled: skin(CLEAR, CLEAR, TEXT_MUTED),
    disabled_opacity: 0.45,
    pad_x: 0.25,
    font: 1.1,
    line_height: 1.0,
    ..BASE
};

const DELETE_GLYPH: KindStyle = KindStyle {
    description: "Row delete / remove / clear glyph",
    rest: skin(CLEAR, CLEAR, TEXT_FAINT),
    hover: skin(DANGER_BG, CLEAR, DANGER_TEXT),
    active: skin(DANGER_BG, CLEAR, DANGER_TEXT),
    disabled: skin(CLEAR, CLEAR, GLYPH_DISABLED),
    pad_x: 0.35,
    pad_y: 0.2,
    font: 1.0,
    line_height: 1.0,
    radius: 2.0,
    not_allowed_when_disabled: false,
    ..BASE
};

/// A button kind (see the module docs).
///
/// The semantic kinds come first. The kinds after `SlotVisibility`'s group of
/// specials are the older names of the semantic kinds and resolve to the same styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Accent submit button.
    Primary(ButtonSize),
    /// Neutral button of the same geometry as `Primary`.
    Secondary(ButtonSize),
    /// Destructive confirm button.
    Danger(ButtonSize),
    /// Underlined text button ("Cancel", "Back", "Reset").
    Link(ButtonSize),
    /// Panel header link (0.72rem).
    HeaderLink,
    /// Full-width dashed "+ Add ..." button.
    DashedAdd,
    /// Square bordered icon button.
    IconButton(ButtonSize),
    /// The unbordered close x of modals, popovers and inspectors.
    CloseGlyph,
    /// The unbordered row delete / remove / clear x.
    DeleteGlyph,
    /// Zoom readout.
    ZoomReadout,
    /// Clear-timeline button (uppercase, tracked).
    ClearTimelineButton,
    /// Slot visibility toggle.
    SlotVisibility,
    // Older names of the semantic kinds.
    /// `Primary(Regular)`.
    FormPrimary,
    /// `Primary(Regular)`.
    HelpPrimary,
    /// `Primary(Regular)`.
    SharePrimary,
    /// The wizard's Create button: `Primary(Regular)`, 220px wide, with a ring.
    WizardCreate,
    /// `Danger(Regular)`.
    DangerConfirm,
    /// `Link(Regular)`.
    LinkButton,
}

impl ButtonKind {
    /// Every kind, for galleries and tests.
    #[cfg(test)]
    pub const ALL: [ButtonKind; 23] = [
        ButtonKind::Primary(ButtonSize::Regular),
        ButtonKind::Primary(ButtonSize::Compact),
        ButtonKind::Secondary(ButtonSize::Regular),
        ButtonKind::Secondary(ButtonSize::Compact),
        ButtonKind::Danger(ButtonSize::Regular),
        ButtonKind::Danger(ButtonSize::Compact),
        ButtonKind::Link(ButtonSize::Regular),
        ButtonKind::Link(ButtonSize::Compact),
        ButtonKind::HeaderLink,
        ButtonKind::DashedAdd,
        ButtonKind::IconButton(ButtonSize::Regular),
        ButtonKind::IconButton(ButtonSize::Compact),
        ButtonKind::CloseGlyph,
        ButtonKind::DeleteGlyph,
        ButtonKind::ZoomReadout,
        ButtonKind::ClearTimelineButton,
        ButtonKind::SlotVisibility,
        ButtonKind::FormPrimary,
        ButtonKind::HelpPrimary,
        ButtonKind::SharePrimary,
        ButtonKind::WizardCreate,
        ButtonKind::DangerConfirm,
        ButtonKind::LinkButton,
    ];

    /// The values of the kind.
    pub const fn style(self) -> KindStyle {
        use ButtonSize::Regular;
        match self {
            ButtonKind::Primary(size) => primary(size),
            ButtonKind::Secondary(size) => secondary(size),
            ButtonKind::Danger(size) => danger(size),
            ButtonKind::Link(size) => link(size),
            ButtonKind::HeaderLink => HEADER_LINK,
            ButtonKind::DashedAdd => DASHED_ADD,
            ButtonKind::IconButton(size) => icon_button(size),
            ButtonKind::CloseGlyph => CLOSE_GLYPH,
            ButtonKind::DeleteGlyph => DELETE_GLYPH,
            ButtonKind::FormPrimary | ButtonKind::HelpPrimary | ButtonKind::SharePrimary => {
                primary(Regular)
            }
            ButtonKind::WizardCreate => KindStyle {
                description: "Wizard Create button",
                // Hover brightens the colours by 8%.
                hover: skin(ACCENT_BRIGHT, CLEAR, TEXT_ON_ACCENT_HOVER),
                active: skin(ACCENT_BRIGHT, CLEAR, TEXT_ON_ACCENT_HOVER),
                rest: skin(ACCENT, CLEAR, TEXT_ON_ACCENT_STRONG),
                disabled: skin(ACCENT, CLEAR, TEXT_ON_ACCENT_STRONG),
                weight: 700,
                width: Some(220.0),
                ring: Some((ACCENT_RING, 4.0)),
                not_allowed_when_disabled: false,
                ..primary(Regular)
            },
            ButtonKind::DangerConfirm => danger(Regular),
            ButtonKind::LinkButton => link(Regular),
            ButtonKind::ZoomReadout => KindStyle {
                description: "Zoom readout",
                rest: skin(CLEAR, CLEAR, TEXT_CAPTION),
                hover: skin(BG_BUTTON, BORDER_FIELD, TEXT_TOGGLE),
                active: skin(BG_BUTTON, BORDER_FIELD, TEXT_TOGGLE),
                disabled: skin(CLEAR, CLEAR, TEXT_CAPTION),
                pad_x: 0.5,
                font: 0.72,
                radius: 3.0,
                border_w: 1.0,
                height: Some(24.0),
                min_width: Some(72.0),
                hover_when_disabled: true,
                not_allowed_when_disabled: false,
                ..BASE
            },
            ButtonKind::ClearTimelineButton => KindStyle {
                description: "Clear-timeline button",
                rest: skin(BG_BUTTON, BORDER_STRONG, TEXT_TOGGLE),
                hover: skin(DANGER_BG, DANGER_BORDER, DANGER_TEXT),
                active: skin(DANGER_BG, DANGER_BORDER, DANGER_TEXT),
                disabled: skin(BG_BUTTON_DISABLED, BORDER, TEXT_DISABLED),
                pad_x: 0.7,
                font: 0.72,
                weight: 600,
                radius: 3.0,
                border_w: 1.0,
                height: Some(24.0),
                upper_tracking: Some(0.04),
                ..BASE
            },
            ButtonKind::SlotVisibility => KindStyle {
                description: "Slot visibility toggle",
                rest: skin(SLOT_TOGGLE_BG, SLOT_TOGGLE_BORDER, TEXT_ON_ROLE),
                hover: skin(SLOT_TOGGLE_BG_HOVER, SLOT_TOGGLE_BORDER, TEXT_ON_ROLE),
                active: skin(SLOT_TOGGLE_BG_HOVER, SLOT_TOGGLE_BORDER, TEXT_ON_ROLE),
                disabled: skin(SLOT_TOGGLE_BG, SLOT_TOGGLE_BORDER, TEXT_ON_ROLE),
                pad_x: 0.4,
                pad_y: 0.15,
                font: 0.65,
                weight: 600,
                radius: 3.0,
                border_w: 1.0,
                upper_tracking: Some(0.04),
                hover_when_disabled: true,
                ..BASE
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_description_and_sane_values() {
        for kind in ButtonKind::ALL {
            let s = kind.style();
            assert!(!s.description.is_empty(), "{kind:?}");
            assert!(s.font > 0.0 && s.line_height >= 0.0, "{kind:?}");
        }
        // Spot checks.
        let primary = ButtonKind::Primary(ButtonSize::Regular).style();
        assert_eq!(primary.rest.bg.dark(), 0x44aa88ff);
        assert_eq!(primary.height, Some(28.0));
        assert_eq!(primary.disabled.bg.dark(), 0x333333ff);
        assert_eq!(
            ButtonKind::DangerConfirm.style().hover.border.dark(),
            0x884444ff
        );
        assert_eq!(
            ButtonKind::IconButton(ButtonSize::Regular).style().width,
            Some(24.0)
        );
        assert_eq!(
            ButtonKind::Secondary(ButtonSize::Compact).style().height,
            Some(24.0)
        );
    }
}
