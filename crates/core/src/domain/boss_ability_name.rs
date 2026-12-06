//! How a boss ability's name is shown, given its optional alias.

/// Which of an ability's names the UI and the exports show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AliasDisplay {
    /// The official name only.
    Official,
    /// The alias, or the official name when there is none.
    #[default]
    Alias,
    /// "Alias (Official)".
    AliasWithOfficial,
    /// "Official (Alias)".
    OfficialWithAlias,
}

/// The display name of an ability under `mode`. A missing or blank alias always
/// falls back to the official name.
pub fn display_name(name: &str, alias: Option<&str>, mode: AliasDisplay) -> String {
    let Some(alias) = alias.map(str::trim).filter(|a| !a.is_empty()) else {
        return name.to_string();
    };
    match mode {
        AliasDisplay::Official => name.to_string(),
        AliasDisplay::Alias => alias.to_string(),
        AliasDisplay::AliasWithOfficial => format!("{alias} ({name})"),
        AliasDisplay::OfficialWithAlias => format!("{name} ({alias})"),
    }
}

/// The name a row or marker shows: its own `label` when it has a non-blank one, else
/// the ability's display name under `mode`.
pub fn labelled_name(
    label: Option<&str>,
    name: &str,
    alias: Option<&str>,
    mode: AliasDisplay,
) -> String {
    match label.map(str::trim).filter(|l| !l.is_empty()) {
        Some(label) => label.to_string(),
        None => display_name(name, alias, mode),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_wins_over_the_alias_and_the_name() {
        let m = AliasDisplay::Alias;
        assert_eq!(
            labelled_name(Some(" Third "), "Pulse", Some("P"), m),
            "Third"
        );
        assert_eq!(labelled_name(Some("  "), "Pulse", Some("P"), m), "P");
        assert_eq!(labelled_name(None, "Pulse", None, m), "Pulse");
    }

    #[test]
    fn each_mode_formats_the_two_names() {
        let n = "Hyperstellar Annihilation";
        let a = Some("Hyper");
        assert_eq!(display_name(n, a, AliasDisplay::Official), n);
        assert_eq!(display_name(n, a, AliasDisplay::Alias), "Hyper");
        assert_eq!(
            display_name(n, a, AliasDisplay::AliasWithOfficial),
            "Hyper (Hyperstellar Annihilation)"
        );
        assert_eq!(
            display_name(n, a, AliasDisplay::OfficialWithAlias),
            "Hyperstellar Annihilation (Hyper)"
        );
    }

    #[test]
    fn a_missing_or_blank_alias_falls_back_to_the_name() {
        for mode in [
            AliasDisplay::Official,
            AliasDisplay::Alias,
            AliasDisplay::AliasWithOfficial,
            AliasDisplay::OfficialWithAlias,
        ] {
            assert_eq!(display_name("Boom", None, mode), "Boom");
            assert_eq!(display_name("Boom", Some(""), mode), "Boom");
            assert_eq!(display_name("Boom", Some("   "), mode), "Boom");
        }
    }

    #[test]
    fn the_alias_is_trimmed() {
        assert_eq!(
            display_name("Boom", Some("  B "), AliasDisplay::OfficialWithAlias),
            "Boom (B)"
        );
    }

    #[test]
    fn the_default_mode_is_alias() {
        assert_eq!(AliasDisplay::default(), AliasDisplay::Alias);
    }
}
