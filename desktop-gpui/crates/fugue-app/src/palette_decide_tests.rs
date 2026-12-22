//! The palette's gate decisions and cache key (FUG-431).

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

fn locked() -> Facts {
    Facts { gated: true, ..open() }
}

fn is_nothing(allowed: Allowed) -> bool {
    matches!(allowed, Allowed::Nothing)
}

#[test]
fn both_chords_open_their_overlay_when_unlocked() {
    assert_eq!(opening(Mode::Commands, &open(), false), Opening::Open(Mode::Commands));
    assert_eq!(opening(Mode::QuickOpen, &open(), false), Opening::Open(Mode::QuickOpen));
}

#[test]
fn a_composition_swallows_both_chords() {
    assert_eq!(opening(Mode::Commands, &open(), true), Opening::Ignored);
    assert_eq!(opening(Mode::QuickOpen, &open(), true), Opening::Ignored);
}

#[test]
fn quick_open_is_not_opened_behind_the_gate_the_command_palette_is() {
    assert_eq!(opening(Mode::QuickOpen, &locked(), false), Opening::Open(Mode::Commands));
    assert_eq!(opening(Mode::Commands, &locked(), false), Opening::Open(Mode::Commands));
}

#[test]
fn a_session_or_workspace_pick_is_refused_once_the_vault_locks() {
    // Picked while open, applied after the vault locked in between: the facts are the ones at the pick.
    let (session, workspace) = (Pick::Session("s1".into()), Pick::Workspace("w1".into()));
    assert!(matches!(allowed(&session, &open()), Allowed::Session));
    assert!(matches!(allowed(&workspace, &open()), Allowed::Workspace));
    assert!(is_nothing(allowed(&session, &locked())));
    assert!(is_nothing(allowed(&workspace, &locked())));
}

#[test]
fn a_command_pick_after_the_lock_runs_only_the_appearance_commands() {
    for spec in &crate::palette_commands::COMMANDS {
        let after = allowed(&Pick::Command(spec.id), &locked());
        let appearance = ["toggle-theme", "zoom-in", "zoom-out", "actual-size"].contains(&spec.id);
        assert_eq!(!is_nothing(after), appearance, "{} after the lock", spec.id);
    }
}

#[test]
fn a_command_that_became_unavailable_does_nothing() {
    let facts = Facts { can_close: false, ..open() };
    assert!(is_nothing(allowed(&Pick::Command("close-slot"), &facts)));
    assert!(is_nothing(allowed(&Pick::Command("no-such-command"), &open())));
}

#[test]
fn the_list_is_kept_while_nothing_it_was_built_from_changed() {
    let key = ListKey::new(Mode::QuickOpen, "ab", open(), 7);
    assert_eq!(key, ListKey::new(Mode::QuickOpen, "ab", open(), 7));
}

#[test]
fn any_input_of_the_list_rebuilds_it() {
    let key = ListKey::new(Mode::QuickOpen, "ab", open(), 7);
    assert_ne!(key, ListKey::new(Mode::Commands, "ab", open(), 7));
    assert_ne!(key, ListKey::new(Mode::QuickOpen, "abc", open(), 7));
    assert_ne!(key, ListKey::new(Mode::QuickOpen, "ab", locked(), 7));
    assert_ne!(key, ListKey::new(Mode::QuickOpen, "ab", open(), 8));
}

#[test]
fn a_command_list_ignores_the_sidebar_tree() {
    assert_eq!(ListKey::new(Mode::Commands, "", open(), 1), ListKey::new(Mode::Commands, "", open(), 2));
}
