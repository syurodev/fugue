//! Tests of the workspace-configuration state: what a write is made on, what blocks it, and how a stale hash ends.

use fugue_hostlink::{PendingPolicy, RawToml};

use super::*;

fn summary(id: &str) -> WorkspaceSummary {
    WorkspaceSummary { id: id.into(), name: id.to_uppercase(), config_revision: 1, pending_policy_confirmation: false, missing_roots: 0 }
}

fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

fn detail(id: &str, hash: &str) -> WorkspaceDetail {
    WorkspaceDetail {
        id: id.into(),
        name: id.to_uppercase(),
        config_hash: hash.into(),
        config_revision: 1,
        raw_toml: RawToml::default(),
        config_error: None,
        pending: None,
    }
}

/// A detail that carries a pending change, built the way the host's answer is: through the wire type.
fn pending_with(id: &str, hash: &str, changes: Vec<(String, String)>) -> WorkspaceDetail {
    use fugue_hostlink::pb::workspace as pb;
    let policy_diff = changes.into_iter().map(|(key, new_value)| pb::PolicyDiffEntry { key, old_value: "old".into(), new_value }).collect();
    let wire =
        pb::Workspace { id: id.into(), config_hash: hash.into(), pending_policy_confirmation: true, policy_diff, ..Default::default() };
    WorkspaceDetail::try_from(wire).unwrap()
}

fn pending_detail(id: &str, hash: &str) -> WorkspaceDetail {
    pending_with(id, hash, vec![("tools.shell".into(), "allow".into())])
}

fn hash_of(state: &WorkspaceConfigState) -> String {
    state.pending().map(|p| p.hash().to_owned()).unwrap_or_default()
}

fn open(ids: &[&str]) -> WorkspaceConfigState {
    let mut state = WorkspaceConfigState::default();
    let reads = state.apply_list(1, Ok(ids.iter().map(|id| summary(id)).collect()));
    assert_eq!(reads, [Read::Detail(ids[0].into()), Read::Effective(ids[0].into())]);
    state
}

fn with_detail(ids: &[&str], d: WorkspaceDetail) -> WorkspaceConfigState {
    let mut state = open(ids);
    assert!(state.apply_detail(1, &d.id.clone(), Ok(Box::new(d))));
    state
}

#[test]
fn the_screen_opens_on_the_first_workspace_and_keeps_a_chosen_one_that_still_exists() {
    let ids = [summary("a"), summary("b")];
    assert_eq!(resolve_workspace_id(None, &ids), Some("a"));
    assert_eq!(resolve_workspace_id(Some("b"), &ids), Some("b"));
    assert_eq!(resolve_workspace_id(Some("gone"), &ids), Some("a"));
    assert_eq!(resolve_workspace_id(Some("b"), &[]), None);
    let mut state = open(&["a", "b"]);
    assert!(state.select("b").len() == 2 && state.selected.as_deref() == Some("b"));
    assert!(state.apply_list(2, Ok(vec![summary("a"), summary("b")])).is_empty(), "a list that still has it moves nothing");
    assert_eq!(state.apply_list(3, Ok(vec![summary("a")])), [Read::Detail("a".into()), Read::Effective("a".into())]);
    assert!(state.apply_list(4, Ok(vec![])).is_empty() && state.selected.is_none());
}

#[test]
fn choosing_a_workspace_clears_what_was_shown_of_the_last_and_an_unknown_one_is_refused() {
    let mut state = with_detail(&["a", "b"], detail("a", "h"));
    state.issues = Some(vec![]);
    assert!(state.select("nope").is_empty());
    state.select("b");
    assert!(state.detail.is_none() && state.issues.is_none() && state.effective.is_none());
}

#[test]
fn an_answer_for_another_workspace_or_an_older_read_is_dropped() {
    let mut state = open(&["a", "b"]);
    assert!(!state.apply_detail(5, "b", Ok(Box::new(detail("b", "x")))));
    assert!(state.apply_detail(5, "a", Ok(Box::new(detail("a", "h5")))));
    assert!(!state.apply_detail(4, "a", Ok(Box::new(detail("a", "h4")))));
    assert_eq!(state.detail.as_ref().map(|d| d.config_hash.as_str()), Some("h5"));
    assert!(!state.apply_effective(1, "b", Ok(EffectiveConfig::default())));
}

#[test]
fn a_failed_detail_read_leaves_nothing_to_write_on() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    assert!(state.apply_detail(2, "a", Err(failure("unavailable"))));
    assert!(state.detail.is_none() && state.detail_error.is_some());
    assert!(state.begin_save("x = 1").is_none());
    assert!(state.begin_validate("x = 1").is_none());
}

#[test]
fn a_save_names_the_hash_of_the_detail_it_was_loaded_on_and_one_runs_at_a_time() {
    let mut state = with_detail(&["a"], detail("a", "h1"));
    let plan = state.begin_save("x = 1").unwrap();
    assert_eq!((plan.workspace_id.as_str(), plan.expected_hash.as_str()), ("a", "h1"));
    assert!(state.is_busy(Op::Save) && state.begin_save("x = 2").is_none() && state.begin_decide(Op::Confirm, &hash_of(&state)).is_none());
    assert!(state.select("a").is_empty(), "no switching while a write runs");
}

#[test]
fn a_saved_text_replaces_the_detail_clears_the_issues_and_asks_for_the_effective_config_and_the_list() {
    let mut state = with_detail(&["a"], detail("a", "h1"));
    let generation = state.generation;
    state.begin_save("x = 1").unwrap();
    let (ok, reads) = state.finish_save("a", Ok(SaveOutcome::Saved(Box::new(detail("a", "h2")))));
    assert!(ok && state.busy.is_none() && state.failure.is_none());
    assert_eq!(reads, [Read::Effective("a".into()), Read::List]);
    assert_eq!(state.detail.as_ref().map(|d| d.config_hash.as_str()), Some("h2"));
    assert_eq!(state.issues, Some(vec![]));
    assert!(state.generation > generation);
}

#[test]
fn a_text_the_host_found_issues_in_is_not_stored_and_is_not_a_failure() {
    let mut state = with_detail(&["a"], detail("a", "h1"));
    state.begin_save("x =").unwrap();
    let issue = ConfigIssue { key: "x".into(), line: 1, column: 3, message: "invalid configuration".into() };
    let (ok, reads) = state.finish_save("a", Ok(SaveOutcome::Invalid(vec![issue.clone()])));
    assert!(!ok && reads.is_empty() && state.busy.is_none() && state.failure.is_none());
    assert_eq!(state.issues, Some(vec![issue]));
    assert_eq!(state.detail.as_ref().map(|d| d.config_hash.as_str()), Some("h1"));
}

#[test]
fn a_stale_hash_never_overwrites_it_says_so_and_reads_the_current_configuration() {
    let mut state = with_detail(&["a"], detail("a", "h1"));
    state.begin_save("x = 1").unwrap();
    let (ok, reads) = state.finish_save("a", Err(failure("workspace.config_changed")));
    assert!(!ok);
    assert_eq!(reads, [Read::Detail("a".into()), Read::Effective("a".into())]);
    let failed = state.failure.as_ref().unwrap();
    assert!(failed.stale && failed.op == Op::Save && failed.message.contains("changed somewhere else"));
    assert_eq!(state.detail.as_ref().map(|d| d.config_hash.as_str()), Some("h1"), "the old detail stays until the read answers");
    assert!(state.busy.is_none());
}

#[test]
fn a_save_is_refused_while_a_policy_change_waits_for_the_owner() {
    let mut state = with_detail(&["a"], pending_detail("a", "h9"));
    assert!(state.begin_save("x = 1").is_none() && state.busy.is_none());
    assert!(state.begin_validate("x = 1").is_some(), "checking a text changes nothing");
}

#[test]
fn a_text_over_the_cap_is_refused_with_its_own_sentence_before_anything_is_sent() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    assert!(state.begin_save(&"a".repeat(MAX_SAVE_BYTES + 1)).is_none());
    assert!(state.busy.is_none());
    assert!(state.failure.as_ref().is_some_and(|f| f.message.contains("too large")));
    assert!(state.begin_validate(&"a".repeat(MAX_SAVE_BYTES + 1)).is_none());
    assert!(state.validate_error.as_deref().is_some_and(|m| m.contains("too large")) && !state.validating);
    assert!(state.begin_save(&"a".repeat(MAX_SAVE_BYTES)).is_some());
}

#[test]
fn a_decision_names_the_change_as_it_was_read_and_nothing_else() {
    let mut state = with_detail(&["a"], pending_detail("a", "h9"));
    let (id, pending) = state.begin_decide(Op::Confirm, &hash_of(&state)).unwrap();
    assert_eq!((id.as_str(), pending.hash()), ("a", "h9"));
    assert!(state.begin_decide(Op::Reject, &hash_of(&state)).is_none(), "one answer at a time");
    let (ok, reads) = state.finish_decide("a", Decision::Confirm, Ok(Box::new(detail("a", "h10"))));
    assert!(ok && state.pending().is_none() && reads == [Read::Effective("a".into()), Read::List]);
}

#[test]
fn there_is_nothing_to_confirm_or_reject_without_a_pending_change_and_a_save_is_not_a_decision() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    assert!(state.begin_decide(Op::Confirm, &hash_of(&state)).is_none() && state.begin_decide(Op::Reject, &hash_of(&state)).is_none());
    let mut pending = with_detail(&["a"], pending_detail("a", "h9"));
    assert!(pending.begin_decide(Op::Save, &hash_of(&pending)).is_none() && pending.busy.is_none());
}

#[test]
fn a_decision_on_a_change_that_moved_on_is_stale_and_the_current_one_is_read() {
    let mut state = with_detail(&["a"], pending_detail("a", "h9"));
    state.begin_decide(Op::Reject, &hash_of(&state)).unwrap();
    let (ok, reads) = state.finish_decide("a", Decision::Reject, Err(failure("workspace.config_changed")));
    assert!(!ok && reads == [Read::Detail("a".into()), Read::Effective("a".into())]);
    assert!(state.failure.as_ref().is_some_and(|f| f.stale && f.op == Op::Reject));
    assert!(state.pending().is_some_and(|p: &PendingPolicy| p.hash() == "h9"), "the old change stays on show until the read answers");
}

#[test]
fn an_answer_that_nobody_is_waiting_for_changes_nothing() {
    let mut state = with_detail(&["a"], detail("a", "h1"));
    let (ok, reads) = state.finish_save("a", Ok(SaveOutcome::Saved(Box::new(detail("a", "h2")))));
    assert!(!ok && reads.is_empty());
    assert_eq!(state.detail.as_ref().map(|d| d.config_hash.as_str()), Some("h1"));
    state.begin_save("x").unwrap();
    assert!(!state.finish_save("other", Err(failure("unavailable"))).0);
    assert!(state.is_busy(Op::Save));
}

#[test]
fn a_write_that_cannot_leave_the_app_fails_and_frees_the_slot() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    state.begin_save("x").unwrap();
    state.fail_to_send();
    assert!(state.busy.is_none());
    assert_eq!(state.failure.as_ref().map(|f| f.message.as_str()), Some("The host is not reachable. Try again."));
    assert!(state.begin_validate("x").is_some());
    state.fail_validate_to_send();
    assert!(!state.validating && state.validate_error.is_some());
}

#[test]
fn a_validation_answer_for_the_open_workspace_is_shown_and_an_older_one_is_not() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    assert_eq!(state.begin_validate("x = 1").as_deref(), Some("a"));
    assert!(state.begin_validate("x = 2").is_none(), "one at a time");
    assert!(state.apply_validated(8, "a", Ok(vec![])));
    assert_eq!(state.issues, Some(vec![]));
    assert!(!state.apply_validated(7, "a", Err(failure("unavailable"))));
    assert!(state.issues.is_some() && state.validate_error.is_none());
}

#[test]
fn coming_back_reads_the_list_and_the_open_workspace_and_forgets_a_write_that_cannot_answer() {
    let mut state = with_detail(&["a"], detail("a", "h"));
    state.begin_save("x").unwrap();
    let reads = state.reconnected();
    assert_eq!(reads, [Read::List, Read::Detail("a".into()), Read::Effective("a".into())]);
    assert!(state.busy.is_none());
    assert_eq!(WorkspaceConfigState::default().reconnected(), [Read::List]);
}

#[test]
fn a_failed_list_read_keeps_the_last_list_and_says_so() {
    let mut state = open(&["a"]);
    assert!(state.apply_list(2, Err(failure("unavailable"))).is_empty());
    assert_eq!(state.workspaces.len(), 1);
    assert_eq!(state.list_error.as_deref(), Some("The host is not reachable. Try again."));
}

#[test]
fn a_change_with_a_cut_value_cannot_be_confirmed_but_can_be_rejected() {
    let long = format!("{}rm -rf", "x".repeat(2000));
    let mut state = with_detail(&["a"], pending_with("a", "h9", vec![("tools.shell".into(), long)]));
    assert!(!state.can_confirm() && state.begin_decide(Op::Confirm, &hash_of(&state)).is_none() && state.busy.is_none());
    let (id, pending) = state.begin_decide(Op::Reject, &hash_of(&state)).unwrap();
    assert_eq!((id.as_str(), pending.hash()), ("a", "h9"));
}

#[test]
fn more_changes_than_are_listed_cannot_be_confirmed_but_can_be_rejected() {
    let many = (0..300).map(|i| (format!("k{i}"), "v".to_owned())).collect();
    let mut state = with_detail(&["a"], pending_with("a", "h9", many));
    assert!(!state.can_confirm() && state.begin_decide(Op::Confirm, &hash_of(&state)).is_none());
    assert!(state.begin_decide(Op::Reject, &hash_of(&state)).is_some());
}

#[test]
fn a_pending_change_with_nothing_listed_cannot_be_confirmed() {
    let mut state = with_detail(&["a"], pending_with("a", "h9", Vec::new()));
    assert!(state.begin_decide(Op::Confirm, &hash_of(&state)).is_none() && state.begin_decide(Op::Reject, &hash_of(&state)).is_some());
}

#[test]
fn a_short_clean_change_is_confirmable() {
    let mut state = with_detail(&["a"], pending_detail("a", "h9"));
    assert!(state.can_confirm());
    assert!(state.begin_decide(Op::Confirm, &hash_of(&state)).is_some());
    assert!(!state.can_confirm(), "not while the answer is out");
}
