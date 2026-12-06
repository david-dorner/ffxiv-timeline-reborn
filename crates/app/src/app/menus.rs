//! The menus (File / Edit / Settings / Help) and the menu-bar right slot (the deferred
//! "Update available" button and the GitHub icon button).
//!
//! The callbacks read the shared state when they run, so the menus only need rebuilding
//! when one of the flags in [`MenuFlags`] changes.

use gpui::{prelude::*, px, AnyElement, App, Window};
use gpui_component::h_flex;

use ffxiv_timeline_core::{
    domain::types::DEFAULT_PRE_PULL_SEC,
    prefs::appearance::{AppearancePreference, APPEARANCE_OPTIONS},
};

use super::{
    file_ops,
    state::{AppState, ModalKind},
};
use crate::ui::{
    icons::IconName,
    menubar::{Menu, MenuBarIconButton, MenuBarUpdateButton, MenuChoice, MenuEntry},
};

/// The state the menu enabled-rules depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuFlags {
    pub has_timeline: bool,
    /// A timeline is open or the setup wizard shows: File > Home has somewhere to go back from.
    pub can_go_home: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// A placement is selected: Cut and Copy have something to take.
    pub has_selection: bool,
    /// Something was copied: Paste has something to add.
    pub has_clipboard: bool,
    /// `metadata.pre_pull_duration_sec` is set and positive.
    pub has_pre_pull: bool,
    /// An update is deferred: the right slot shows the "Update available" button.
    pub update_deferred: bool,
    /// The Settings > Appearance choice.
    pub appearance: AppearancePreference,
}

impl MenuFlags {
    pub fn read(state: &AppState) -> Self {
        let timeline = state.timeline();
        Self {
            has_timeline: timeline.is_some(),
            can_go_home: timeline.is_some() || state.wizard_open(),
            can_undo: state.can_undo(),
            can_redo: state.can_redo(),
            has_selection: state.selected_instance().is_some(),
            has_clipboard: state.has_clipboard(),
            has_pre_pull: timeline
                .as_ref()
                .is_some_and(|t| t.metadata.pre_pull_duration_sec.unwrap_or(0.0) > 0.0),
            update_deferred: state.update_deferred(),
            appearance: state.appearance(),
        }
    }
}

fn open_modal(kind: ModalKind) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| {
        AppState::get(cx).update(cx, |s, cx| s.open_modal(kind, cx));
    }
}

pub fn build_menus(f: MenuFlags) -> Vec<Menu> {
    let no_timeline = !f.has_timeline;
    vec![
        Menu::new(
            "File",
            vec![
                MenuEntry::item("Home", file_ops::go_home).disabled(!f.can_go_home),
                MenuEntry::separator(),
                MenuEntry::item("New Timeline…", file_ops::new_timeline).shortcut("Ctrl+N"),
                MenuEntry::item("Open File…", file_ops::open_timeline).shortcut("Ctrl+O"),
                MenuEntry::separator(),
                MenuEntry::item("Save", file_ops::save_timeline)
                    .shortcut("Ctrl+S")
                    .disabled(no_timeline),
                MenuEntry::item("Save As…", file_ops::save_timeline_as)
                    .shortcut("Ctrl+Shift+S")
                    .disabled(no_timeline),
                MenuEntry::separator(),
                MenuEntry::item("Exit", file_ops::exit_app),
            ],
        ),
        Menu::new(
            "Edit",
            vec![
                MenuEntry::item("Undo", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.undo(cx);
                    });
                })
                .shortcut("Ctrl+Z")
                .disabled(!f.can_undo),
                MenuEntry::item("Redo", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.redo(cx);
                    });
                })
                .shortcut("Ctrl+Y")
                .disabled(!f.can_redo),
                MenuEntry::separator(),
                MenuEntry::item("Cut", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| s.cut_selected(cx));
                })
                .shortcut("Ctrl+X")
                .disabled(!f.has_selection),
                MenuEntry::item("Copy", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.copy_selected(cx);
                    });
                })
                .shortcut("Ctrl+C")
                .disabled(!f.has_selection),
                MenuEntry::item("Paste", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| s.paste_clipboard(cx));
                })
                .shortcut("Ctrl+V")
                .disabled(!f.has_clipboard),
                MenuEntry::separator(),
                MenuEntry::item("Add Phase", open_modal(ModalKind::AddPhase)).disabled(no_timeline),
                // Menu = discovery; daily use is the Start field on the boss lane label.
                // Seeds a default-size pre-pull section; inert once one exists.
                MenuEntry::item("Add Pre-pull Section", |_, cx| {
                    AppState::get(cx).update(cx, |s, cx| {
                        s.edit(cx, |store, _| {
                            store.set_pre_pull_duration(DEFAULT_PRE_PULL_SEC)
                        });
                    });
                })
                .disabled(no_timeline || f.has_pre_pull),
                MenuEntry::item("Clear Timeline", open_modal(ModalKind::ClearTimeline))
                    .disabled(no_timeline),
                MenuEntry::separator(),
                MenuEntry::item("Import Boss Abilities…", file_ops::import_boss_abilities)
                    .disabled(no_timeline),
                MenuEntry::item("Export Boss Abilities…", file_ops::export_boss_abilities)
                    .disabled(no_timeline),
                MenuEntry::separator(),
                MenuEntry::item("Share…", open_modal(ModalKind::Share)).disabled(no_timeline),
            ],
        ),
        Menu::new(
            "Settings",
            vec![
                MenuEntry::item("Job HP Defaults…", open_modal(ModalKind::JobDefaults)),
                MenuEntry::item("Ability Colors…", open_modal(ModalKind::AbilityColors)),
                MenuEntry::item("Mitigation Layout…", open_modal(ModalKind::MitLaneLayout)),
                MenuEntry::item("Preferences…", open_modal(ModalKind::AppSettings)),
                MenuEntry::separator(),
                MenuEntry::choice(
                    "Appearance",
                    APPEARANCE_OPTIONS
                        .iter()
                        .map(|(value, label)| {
                            let value = *value;
                            MenuChoice::new(*label, f.appearance == value, move |_, cx| {
                                AppState::get(cx).update(cx, |s, cx| s.set_appearance(value, cx));
                            })
                        })
                        .collect(),
                ),
            ],
        ),
        Menu::new(
            "Help",
            vec![
                MenuEntry::item("Keyboard Shortcuts", open_modal(ModalKind::HelpShortcuts)),
                MenuEntry::item("Mitigation Reference", open_modal(ModalKind::MitReference)),
                MenuEntry::item("View on GitHub", file_ops::open_github),
                MenuEntry::item("About", open_modal(ModalKind::HelpAbout)),
            ],
        ),
    ]
}

/// The menu-bar right slot: the "Update available" button while an update is deferred, then
/// the GitHub icon button. `update_deferred` is read from the state when the bar paints.
pub fn right_slot(_window: &mut Window, cx: &mut App) -> AnyElement {
    let deferred = AppState::get(cx).read(cx).update_deferred();
    h_flex()
        .items_center()
        .when(deferred, |d| {
            d.child(
                MenuBarUpdateButton::new("menu-update", "Update available")
                    .tooltip("A new version is ready to install")
                    .on_click(|_, _, cx| {
                        AppState::get(cx).update(cx, |s, cx| s.open_update_notice(cx));
                    }),
            )
        })
        .child(
            MenuBarIconButton::new("menu-github")
                .tooltip("View on GitHub")
                .icon(IconName::Octocat, px(18.))
                .on_click(|_, window, cx| file_ops::open_github(window, cx)),
        )
        .into_any_element()
}
