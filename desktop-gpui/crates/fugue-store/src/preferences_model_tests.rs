//! Tests of the preferences state: what blocks a write, what a write keeps, and how a conflict ends.

use super::*;

fn stored(revision: u64, json: &str) -> Preferences {
    Preferences::decode(revision, json.as_bytes())
}

fn loaded(json: &str) -> PreferencesState {
    let mut state = PreferencesState::default();
    assert!(state.apply_loaded(1, Ok(stored(4, json))));
    state
}

fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

#[test]
fn nothing_can_be_written_before_the_first_read() {
    let mut state = PreferencesState::default();
    assert!(state.is_loading() && !state.can_write());
    assert!(state.begin_save(ThemeMode::Dark).is_none());
}

#[test]
fn a_save_is_made_on_the_document_on_show_and_a_second_one_waits_for_it() {
    let mut state = loaded(r#"{"schema_version":1,"theme_mode":"light","ui_scale":1.25}"#);
    let base = state.begin_save(ThemeMode::Dark).unwrap();
    assert_eq!(base.revision, 4);
    assert!(state.is_saving() && state.begin_save(ThemeMode::System).is_none());
    assert!(state.finish_save(Ok(5)));
    let now = state.loaded.as_ref().unwrap();
    assert_eq!((now.revision, now.theme_mode), (5, ThemeMode::Dark));
    assert!(state.can_write() && state.failure.is_none());
}

#[test]
fn choosing_the_theme_already_stored_sends_nothing() {
    let mut state = loaded(r#"{"theme_mode":"dark"}"#);
    assert!(state.begin_save(ThemeMode::Dark).is_none());
    assert!(!state.is_saving());
}

#[test]
fn a_newer_schema_or_an_unreadable_document_is_never_written() {
    let mut newer = loaded(r#"{"schema_version":2,"theme_mode":"dark"}"#);
    assert!(newer.higher_schema() && !newer.can_write());
    assert!(newer.begin_save(ThemeMode::Light).is_none());
    let mut broken = loaded("not json");
    assert!(!broken.higher_schema() && !broken.can_write());
    assert!(broken.begin_save(ThemeMode::Light).is_none());
}

#[test]
fn a_conflict_keeps_the_document_says_to_choose_again_and_is_told_apart() {
    let mut state = loaded(r#"{"theme_mode":"light"}"#);
    state.begin_save(ThemeMode::Dark).unwrap();
    let answer = Err(failure(PREFERENCES_CONFLICT));
    assert!(PreferencesState::is_conflict(&answer));
    assert!(!state.finish_save(answer));
    assert_eq!(state.theme_mode(), Some(ThemeMode::Light));
    assert!(state.failure.as_deref().is_some_and(|m| m.contains("changed somewhere else")));
    assert!(state.can_write());
    assert!(!PreferencesState::is_conflict(&Err(failure("unavailable"))));
    assert!(!PreferencesState::is_conflict(&Ok(1)));
}

#[test]
fn a_new_attempt_clears_the_last_failure() {
    let mut state = loaded(r#"{"theme_mode":"light"}"#);
    state.begin_save(ThemeMode::Dark).unwrap();
    state.fail_to_send();
    assert!(state.failure.is_some());
    state.begin_save(ThemeMode::Dark).unwrap();
    assert!(state.failure.is_none());
}

#[test]
fn a_failed_read_blocks_writes_until_one_succeeds_and_keeps_the_old_document_on_show() {
    let mut state = loaded(r#"{"theme_mode":"light"}"#);
    assert!(state.apply_loaded(2, Err(failure("unavailable"))));
    assert_eq!(state.load_error.as_deref(), Some("The host is not reachable. Try again."));
    assert!(!state.can_write() && state.theme_mode() == Some(ThemeMode::Light));
    assert!(state.begin_save(ThemeMode::Dark).is_none());
    assert!(state.apply_loaded(3, Ok(stored(6, r#"{"theme_mode":"dark"}"#))));
    assert!(state.can_write() && state.load_error.is_none());
}

#[test]
fn a_late_answer_to_an_older_read_is_dropped() {
    let mut state = PreferencesState::default();
    assert!(state.apply_loaded(5, Ok(stored(9, r#"{"theme_mode":"dark"}"#))));
    assert!(!state.apply_loaded(4, Ok(stored(2, r#"{"theme_mode":"light"}"#))));
    assert!(!state.apply_loaded(4, Err(failure("unavailable"))));
    assert_eq!((state.theme_mode(), state.loaded.as_ref().map(|p| p.revision)), (Some(ThemeMode::Dark), Some(9)));
}

#[test]
fn an_answer_with_no_write_in_flight_changes_nothing() {
    let mut state = loaded(r#"{"theme_mode":"light"}"#);
    assert!(!state.finish_save(Ok(9)));
    assert_eq!(state.loaded.as_ref().map(|p| p.revision), Some(4));
}

#[test]
fn a_background_scale_write_keeps_the_failure_of_a_theme_write() {
    let mut state = loaded(r#"{"theme_mode":"light"}"#);
    state.begin_save(ThemeMode::Dark).unwrap();
    state.fail_to_send();
    let failure = state.failure.clone();
    state.want_scale(1.25);
    state.begin_scale_save().unwrap();
    assert_eq!(state.failure, failure);
    assert!(state.finish_save(Ok(5)));
    assert_eq!(state.failure, failure);
}
