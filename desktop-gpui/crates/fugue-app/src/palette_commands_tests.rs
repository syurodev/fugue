//! The command registry's predicates (FUG-431) as plain tests.

use std::collections::HashSet;

use super::*;

fn open() -> Facts {
    Facts {
        gated: false,
        live: true,
        sidebar_open: true,
        can_new_session: true,
        can_split_right: true,
        can_close: true,
        can_maximize: true,
        maximized: false,
    }
}

fn ids(facts: &Facts) -> Vec<&'static str> {
    listed(facts).into_iter().map(|(spec, _, _)| spec.id).collect()
}

#[test]
fn ids_are_unique_and_every_command_has_a_title_group_and_hint_text() {
    let ids: HashSet<_> = COMMANDS.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), COMMANDS.len());
    for spec in &COMMANDS {
        assert!(!(spec.title)(&open()).is_empty() && !spec.group.is_empty(), "{}", spec.id);
        assert!(spec.shortcut.is_none_or(|s| !s.is_empty()));
    }
}

#[test]
fn an_unlocked_app_lists_every_command_in_registry_order() {
    // The "Open" commands of the modules with no view yet are left out.
    let unbuilt = ["open-tasks", "open-teams", "open-ssh", "open-database", "open-api", "open-argocd"];
    let all: Vec<_> = COMMANDS.iter().map(|c| c.id).filter(|id| !unbuilt.contains(id)).collect();
    assert_eq!(ids(&open()), all);
    assert!(listed(&open()).iter().all(|(_, _, a)| *a == Availability::Ready));
}

#[test]
fn behind_the_vault_gate_only_the_appearance_commands_are_listed() {
    // The theme and the text size touch nothing the vault guards, and reading the gate may need them.
    let appearance = ["toggle-theme", "zoom-in", "zoom-out", "actual-size"];
    let locked = Facts { gated: true, ..open() };
    assert_eq!(ids(&locked), appearance);
    for spec in &COMMANDS {
        let ok = runnable(spec.id, &locked).is_some();
        assert_eq!(ok, appearance.contains(&spec.id), "{} while locked", spec.id);
    }
}

#[test]
fn a_command_the_grid_refuses_is_greyed_with_its_reason_and_does_not_run() {
    let facts = Facts { can_split_right: false, can_close: false, can_maximize: false, can_new_session: false, live: false, ..open() };
    let off: Vec<_> = listed(&facts)
        .into_iter()
        .filter_map(|(spec, _, a)| match a {
            Availability::Off(reason) => Some((spec.id, reason)),
            _ => None,
        })
        .collect();
    let off_ids: Vec<_> = off.iter().map(|(id, _)| *id).collect();
    assert_eq!(off_ids, ["new-session", "split-right", "close-slot", "toggle-maximize", "open-settings"]);
    assert!(off.iter().all(|(_, reason)| !reason.is_empty()));
    assert!(runnable("split-right", &facts).is_none());
    assert!(runnable("layout-2x2", &facts).is_some(), "presets always run");
}

#[test]
fn titles_follow_the_state_they_toggle() {
    let title = |id: &str, facts: &Facts| COMMANDS.iter().find(|c| c.id == id).map(|c| (c.title)(facts));
    assert_eq!(title("toggle-maximize", &open()), Some("Maximize slot"));
    assert_eq!(title("toggle-maximize", &Facts { maximized: true, ..open() }), Some("Restore slot"));
    assert_eq!(title("toggle-sidebar", &open()), Some("Hide sidebar"));
    assert_eq!(title("toggle-sidebar", &Facts { sidebar_open: false, ..open() }), Some("Show sidebar"));
}

#[test]
fn an_unknown_id_never_runs() {
    assert!(runnable("rm-rf", &open()).is_none());
}
