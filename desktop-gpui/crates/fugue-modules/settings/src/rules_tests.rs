use fugue_store::{Preferences, PreferencesState};

use super::*;

fn preferences(document: &str) -> PreferencesState {
    let mut state = PreferencesState::default();
    state.loaded = Some(Preferences::decode(1, document.as_bytes()));
    state
}

fn facts() -> EditorFacts {
    EditorFacts { has_detail: true, pending: false, busy: false, validating: false, selected: true, text_len: 10 }
}

#[test]
fn a_higher_schema_document_shows_the_banner_and_locks_the_appearance_control() {
    let newer = preferences(r#"{"schema_version": 9}"#);
    assert_eq!(higher_schema_notice(&newer), Some(HIGHER_SCHEMA_NOTICE));
    assert!(!appearance_enabled(&newer));
}

#[test]
fn a_writable_document_has_no_banner_and_an_enabled_control() {
    let ours = preferences(r#"{"schema_version": 1, "theme_mode": "dark"}"#);
    assert_eq!(higher_schema_notice(&ours), None);
    assert!(appearance_enabled(&ours));
    assert!(!appearance_enabled(&PreferencesState::default()), "nothing is read yet: nothing is writable");
}

#[test]
fn confirm_follows_the_store_and_a_cut_change_says_only_reject_is_open() {
    let whole = policy_actions(true, true, true);
    assert_eq!(whole, PolicyActions { confirm: true, reject: true, hint: None });

    let cut = policy_actions(false, false, true);
    assert!(!cut.confirm);
    assert!(cut.reject, "reject always works while no write runs");
    assert_eq!(cut.hint, Some(CONFIRM_BLOCKED));
}

#[test]
fn a_running_write_turns_both_answers_off_without_a_hint() {
    let busy = policy_actions(false, true, false);
    assert_eq!(busy, PolicyActions { confirm: false, reject: false, hint: None });
}

#[test]
fn save_is_off_while_a_policy_change_is_pending() {
    let actions = editor_actions(&EditorFacts { pending: true, ..facts() });
    assert!(!actions.save);
    assert_eq!(actions.hint, Some(SAVE_BLOCKED_BY_PENDING));
}

#[test]
fn save_is_off_while_busy_validating_or_without_a_detail() {
    assert!(editor_actions(&facts()).save);
    for off in
        [EditorFacts { busy: true, ..facts() }, EditorFacts { validating: true, ..facts() }, EditorFacts { has_detail: false, ..facts() }]
    {
        assert!(!editor_actions(&off).save);
    }
    assert!(!editor_actions(&EditorFacts { busy: true, ..facts() }).reload, "no reload while a write runs");
}

#[test]
fn save_is_off_over_the_cap_and_at_the_cap_it_is_on() {
    assert!(editor_actions(&EditorFacts { text_len: MAX_SAVE_BYTES, ..facts() }).save);
    let over = editor_actions(&EditorFacts { text_len: MAX_SAVE_BYTES + 1, ..facts() });
    assert!(!over.save);
    assert_eq!(over.hint, Some(SAVE_OVER_CAP));
}

#[test]
fn a_draft_survives_the_reload_after_a_stale_conflict() {
    let baseline = Fingerprint::of("a = 1\n");
    let draft = Fingerprint::of("a = 2\n");
    let host_now = Fingerprint::of("a = 3\n");
    assert_eq!(editor_sync(draft, baseline, host_now, false), EditorSync::Keep);
}

#[test]
fn a_refused_reload_leaves_the_editor_alone_and_a_clean_editor_follows_the_host() {
    let baseline = Fingerprint::of("a = 1\n");
    let host_now = Fingerprint::of("a = 3\n");
    assert_eq!(editor_sync(baseline, baseline, host_now, false), EditorSync::Replace);
    // The user's explicit Reload is the only thing that discards a draft.
    let draft = Fingerprint::of("a = 2\n");
    assert_eq!(editor_sync(draft, baseline, host_now, true), EditorSync::Replace);
}

#[test]
fn a_saved_text_is_adopted_not_rewritten() {
    let baseline = Fingerprint::of("a = 1\n");
    let saved = Fingerprint::of("a = 2\n");
    assert_eq!(editor_sync(saved, baseline, saved, false), EditorSync::Adopt);
}

#[test]
fn the_connection_pill_reads_by_state() {
    assert_eq!(link_status(&LinkState::Connected { host_version: "1".into() }), ("Connected", Level::Success));
    assert_eq!(link_status(&LinkState::Connecting).1, Level::Warning);
    assert_eq!(link_status(&LinkState::NotRunning).1, Level::Danger);
}
