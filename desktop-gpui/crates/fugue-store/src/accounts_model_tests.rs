//! The cases of `accountsModel.test.ts`, one test per Electron `it`.

use fugue_hostlink::{Account, LoginProgress};

use super::*;

pub(crate) fn account(vendor: &str, overrides: impl FnOnce(&mut Account)) -> Account {
    let mut a = Account {
        vendor: vendor.into(),
        state: "ok".into(),
        login: LOGIN_LOGGED_IN.into(),
        quota_known: true,
        quota_gate: 0.85,
        cli: "installed".into(),
        checked_at: "2026-12-02T10:00:00Z".into(),
        check_outcome: "ok".into(),
        ..Account::default()
    };
    overrides(&mut a);
    a
}

fn progress(vendor: &str, login_id: &str, state: &str, prompt: &str) -> LoginProgress {
    LoginProgress { vendor: vendor.into(), login_id: login_id.into(), state: state.into(), prompt: prompt.into() }
}

fn failure(code: &str, message: &str) -> LoginFailure {
    LoginFailure { code: code.into(), message: message.into() }
}

fn vendors(state: &AccountsState) -> Vec<&str> {
    state.list().map(|a| a.vendor.as_str()).collect()
}

fn ms(rfc: &str) -> i64 {
    parse_rfc3339_ms(rfc).unwrap_or_default()
}

#[test]
fn normalizes_account_states_and_sanitizes_quota_gates() {
    assert_eq!(AccountState::parse("ok"), AccountState::Ok);
    assert_eq!(AccountState::parse("paused"), AccountState::Paused);
    assert_eq!(AccountState::parse("needs_login"), AccountState::NeedsLogin);
    assert_eq!(AccountState::parse("weird"), AccountState::Unknown);
    assert_eq!(sanitize_quota_gate(f64::NAN), 0.0);
    assert_eq!(sanitize_quota_gate(-0.2), 0.0);
    assert_eq!(sanitize_quota_gate(0.0), 0.0);
    assert_eq!(sanitize_quota_gate(0.7), 0.7);
    assert_eq!(sanitize_quota_gate(1.5), 1.0);
}

#[test]
fn reconciles_snapshots_incremental_updates_staleness_and_incarnation_resets() {
    let now = ms("2026-12-02T10:02:00Z");
    assert!(AccountsState::default().is_stale(now, STALE_AFTER_MS));

    let mut state = AccountsState::default();
    state.apply_snapshot(
        "inc-1",
        vec![
            account("claude", |a| {
                a.checked_at = "2026-12-02T10:01:30Z".into();
                a.quota_gate = 0.72;
            }),
            account("codex", |a| a.state = "paused".into()),
            account("agy", |a| {
                a.state = "needs_login".into();
                a.checked_at = "2026-12-02T09:58:00Z".into();
            }),
        ],
    );
    assert!(state.has_snapshot);
    assert_eq!(vendors(&state), ["claude", "codex", "agy"]);
    assert_eq!(state.accounts["claude"].quota_gate, 0.72);
    assert_eq!(state.needs_attention(), 2);
    assert_eq!(state.newest_check_ms(), Some(ms("2026-12-02T10:01:30Z")));
    assert!(!state.is_stale(now, STALE_AFTER_MS));
    assert!(state.is_stale(ms("2026-12-02T10:02:31Z"), STALE_AFTER_MS));

    state.apply_account_changed(account("codex", |_| {}));
    assert_eq!(state.needs_attention(), 1);

    state.begin_start_login("agy");
    assert!(state.logins["agy"].is_active());
    state.apply_snapshot("inc-2", vec![account("claude", |_| {})]);
    assert_eq!(state.incarnation, "inc-2");
    assert!(state.logins.is_empty());
    assert_eq!(vendors(&state), ["claude"]);
}

#[test]
fn tracks_check_all_and_per_vendor_checks_independently() {
    let mut state = AccountsState::default();
    state.apply_snapshot("inc-1", vec![account("claude", |_| {}), account("codex", |_| {})]);
    state.begin_check(&[]);
    assert!(state.refreshing);
    state.finish_check(&[], Ok(vec![account("claude", |_| {}), account("codex", |_| {})]));
    assert!(!state.refreshing);

    let codex = vec!["codex".to_owned()];
    state.begin_check(&codex);
    assert!(!state.refreshing);
    assert!(state.checking.contains("codex"));
    assert!(!state.checking.contains("claude"));
    state.finish_check(&codex, Err("timed out".into()));
    assert!(!state.checking.contains("codex"));
    assert_eq!(state.list_error.as_deref(), Some("timed out"));
}

#[test]
fn reuses_the_command_id_across_transient_submit_retries_and_clears_it_on_accept_definite_error_or_change() {
    let mut state = AccountsState::default();
    state.begin_start_login("claude");
    state.finish_start_login("claude", Ok("login-claude-1".into()));

    assert_eq!(state.begin_submit_code("claude", "cmd-1"), "cmd-1");
    assert!(state.logins["claude"].submitting_code);

    assert!(!state.finish_submit_code("claude", Some(failure("unavailable", "host busy"))), "a transient failure keeps the field");
    assert!(!state.logins["claude"].code_sent);
    assert_eq!(state.logins["claude"].code_error, "host busy");
    assert_eq!(state.begin_submit_code("claude", "cmd-2"), "cmd-1");
    assert!(!state.finish_submit_code("claude", Some(failure("deadline_exceeded", "timeout"))));
    assert_eq!(state.begin_submit_code("claude", "cmd-3"), "cmd-1");

    assert!(state.finish_submit_code("claude", Some(failure("invalid_argument", "must be ASCII"))), "a definite refusal spends the field");
    assert_eq!(state.begin_submit_code("claude", "cmd-4"), "cmd-4");

    assert!(state.finish_submit_code("claude", None));
    let entry = &state.logins["claude"];
    assert!(entry.code_sent);
    assert_eq!(entry.code_error, "");
    assert_eq!(entry.pending_code_command_id, "");

    state.apply_login_progress(&progress("claude", "login-claude-1", LOGIN_STATE_WAITING, "still running"));
    assert!(state.logins["claude"].code_sent);

    state.begin_submit_code("claude", "cmd-5");
    state.finish_submit_code("claude", Some(failure("unavailable", "err")));
    assert_eq!(state.logins["claude"].pending_code_command_id, "cmd-5");

    state.apply_login_progress(&progress("claude", "login-claude-2", LOGIN_STATE_STARTED, ""));
    assert_eq!(state.logins["claude"].pending_code_command_id, "");
    assert!(!state.logins["claude"].code_sent);

    state.begin_submit_code("claude", "cmd-6");
    state.finish_submit_code("claude", Some(failure("unavailable", "err")));
    state.apply_login_progress(&progress("claude", "login-claude-2", LOGIN_STATE_FAILED, "bad code"));
    assert_eq!(state.logins["claude"].pending_code_command_id, "");
    assert!(!state.logins["claude"].is_active());
}

#[test]
fn handles_unsupported_login_already_exists_cancel_not_found_snapshot_cleanup_and_dismiss() {
    let mut state = AccountsState::default();
    state.begin_start_login("agy");
    state.finish_start_login("agy", Err(failure("failed_precondition", "no login command")));
    assert_eq!(state.logins["agy"].state, LOGIN_STATE_UNSUPPORTED);
    state.dismiss_login("agy");
    assert!(!state.logins.contains_key("agy"));

    state.begin_start_login("codex");
    state.finish_start_login("codex", Ok("login-codex-1".into()));
    state.begin_cancel_login("codex");
    assert!(state.logins["codex"].cancelling);
    state.finish_cancel_login("codex", Some(failure("not_found", "already stopped")));
    assert!(!state.logins.contains_key("codex"));

    state.apply_login_snapshot(
        "inc-1",
        vec![progress("claude", "l1", LOGIN_STATE_WAITING, "wait"), progress("codex", "l2", LOGIN_STATE_SUCCEEDED, "")],
    );
    state.apply_login_snapshot("inc-1", Vec::new());
    assert!(!state.logins.contains_key("claude"));
    assert_eq!(state.logins["codex"].state, LOGIN_STATE_SUCCEEDED);
}

#[test]
fn a_running_login_is_not_started_twice_and_a_running_one_is_not_dismissed() {
    let mut state = AccountsState::default();
    state.begin_start_login("claude");
    state.finish_start_login("claude", Ok("l1".into()));
    state.begin_start_login("claude");
    assert_eq!(state.logins["claude"].login_id, "l1");
    state.dismiss_login("claude");
    assert!(state.logins.contains_key("claude"));
}
