//! The vault state's transitions as plain tests: the gate, unlocking, failure, the status re-read, setup with
//! its key, lock and the secret writes.

use fugue_hostlink::{Secret, VaultFailure, VaultStatus};

use super::*;

fn status(state: &str) -> VaultStatus {
    VaultStatus { state: state.into(), ..Default::default() }
}

fn failure(code: &str) -> VaultFailure {
    VaultFailure::code(code)
}

/// The next call number, as the link takes them: strictly rising.
fn seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(100);
    N.fetch_add(1, Ordering::Relaxed)
}

fn at(revision: u64, state: &str) -> VaultStatus {
    VaultStatus { state: state.into(), revision, incarnation: "inc".into(), ..Default::default() }
}

fn locked() -> VaultState {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("locked")));
    state
}

#[test]
fn the_gate_follows_the_host_and_fails_closed() {
    let mut state = VaultState::default();
    assert_eq!(state.gate(), Gate::Loading);
    state.apply_status(seq(), Ok(status("not_configured")));
    assert_eq!(state.gate(), Gate::Setup);
    state.apply_status(seq(), Ok(status("locked")));
    assert_eq!(state.gate(), Gate::Unlock);
    state.apply_status(seq(), Ok(status("some_future_state")));
    assert_eq!((state.phase, state.gate()), (Phase::Unknown, Gate::Failure));
    state.apply_status(seq(), Ok(status("unlocked")));
    assert_eq!(state.gate(), Gate::Open);
}

#[test]
fn locked_to_unlocking_to_unlocked() {
    let mut state = locked();
    assert!(state.begin(Op::Unlock));
    assert!(state.is_busy(Op::Unlock));
    assert_eq!(state.gate(), Gate::Unlock, "the form stays up while the call runs");
    assert!(!state.begin(Op::Unlock), "a second write is refused while one runs");
    assert!(state.finish_status_write(Op::Unlock, seq(), Ok(status("unlocked"))));
    assert_eq!((state.phase, state.busy, state.gate()), (Phase::Unlocked, None, Gate::Open));
    assert_eq!(state.last_known, Phase::Unlocked);
}

#[test]
fn a_failed_unlock_stays_locked_words_the_failure_and_keeps_the_wait() {
    let mut state = locked();
    state.begin(Op::UnlockWithRecovery);
    let refused = VaultFailure { code: "vault.rate_limited".into(), retry_after_seconds: 30 };
    assert!(!state.finish_status_write(Op::UnlockWithRecovery, seq(), Err(refused)));
    assert_eq!((state.phase, state.busy, state.gate(), state.retry_after_seconds), (Phase::Locked, None, Gate::Unlock, 30));
    assert_eq!(state.failure_of(&[Op::UnlockWithRecovery]), Some("Too many attempts. Wait 30s before retrying."));
    assert_eq!(state.failure_of(&[Op::Unlock]), None, "a failure belongs to its own form");
    state.begin(Op::Unlock);
    assert!(state.failure.is_none(), "a new write clears the last failure");
    state.finish_status_write(Op::Unlock, seq(), Err(failure("vault.invalid_passphrase")));
    assert_eq!(state.failure_of(&[Op::Unlock]), Some("Invalid passphrase or recovery key."));
}

#[test]
fn an_event_driven_re_read_moves_the_phase_and_the_list() {
    let mut state = locked();
    state.apply_status(seq(), Ok(status("unlocked")));
    assert_eq!(state.gate(), Gate::Open);
    let secret = Secret { secret_id: "s1".into(), name: "TOKEN".into(), ..Default::default() };
    state.apply_secrets(seq(), Ok(vec![secret]));
    assert!(state.secrets_loaded);
    assert_eq!(state.secrets.len(), 1);
    state.apply_status(seq(), Ok(status("locked")));
    assert_eq!(state.gate(), Gate::Unlock, "a lock from elsewhere takes the app back to the gate");
    assert_eq!(state.secrets.len(), 1, "the list stays readable while locked");
    assert!(!state.can_mutate_secrets());
}

#[test]
fn a_read_that_fails_is_unknown_and_an_unlocked_status_keeps_the_app() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!((state.phase, state.gate()), (Phase::Unknown, Gate::Failure));
    assert_eq!(state.status_error.as_deref(), Some("The host is not reachable. Try again."));
    state.apply_status(seq(), Ok(status("unlocked")));
    assert!(state.status_error.is_none());
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(state.gate(), Gate::Open, "the last status the host gave was unlocked");
    assert!(!state.can_mutate_secrets(), "but nothing is written while the status is unknown");
    state.apply_status(seq(), Ok(status("locked")));
    assert_eq!(state.gate(), Gate::Unlock);
}

#[test]
fn setup_shows_the_key_once_before_the_app_opens() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("not_configured")));
    assert!(state.begin(Op::Setup));
    assert!(state.finish_setup(seq(), Ok(status("unlocked")), true));
    assert!(state.recovery_pending);
    assert_eq!(state.gate(), Gate::RecoveryKey, "unlocked, but the key comes first");
    state.apply_status(seq(), Ok(status("unlocked")));
    assert_eq!(state.gate(), Gate::RecoveryKey, "a re-read does not skip it");
    state.close_recovery();
    assert_eq!(state.gate(), Gate::Open);
}

#[test]
fn a_setup_that_fails_stays_on_the_setup_screen() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("not_configured")));
    state.begin(Op::Setup);
    assert!(!state.finish_setup(seq(), Err(failure("invalid_argument")), false));
    assert_eq!((state.gate(), state.busy), (Gate::Setup, None));
    assert!(state.failure_of(&[Op::Setup]).is_some_and(|m| m.contains("did not accept")));
}

#[test]
fn a_setup_without_a_readable_key_does_not_open_the_app_until_the_user_is_told() {
    let mut state = VaultState::default();
    state.begin(Op::Setup);
    assert!(!state.finish_setup(seq(), Ok(status("unlocked")), false));
    assert_eq!(state.gate(), Gate::KeyUnavailable);
    state.apply_status(seq(), Ok(status("unlocked")));
    assert_eq!(state.gate(), Gate::KeyUnavailable, "a re-read does not skip it");
    state.close_recovery();
    assert_eq!(state.gate(), Gate::Open);
}

#[test]
fn lock_takes_the_app_back_to_the_gate_and_a_failed_lock_keeps_it_open() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("unlocked")));
    state.begin(Op::Lock);
    assert!(!state.finish_status_write(Op::Lock, seq(), Err(failure("unavailable"))));
    assert_eq!((state.gate(), state.failure_of(&[Op::Lock])), (Gate::Open, Some("The host is not reachable. Try again.")));
    state.begin(Op::Lock);
    assert!(state.finish_status_write(Op::Lock, seq(), Ok(status("locked"))));
    assert_eq!(state.gate(), Gate::Unlock);
}

#[test]
fn secret_writes_end_with_their_own_failure() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("unlocked")));
    assert!(state.can_mutate_secrets());
    state.begin(Op::PutSecret);
    assert!(!state.finish_secret_write(Op::PutSecret, Err(failure("secrets.invalid_name"))));
    assert_eq!(state.failure_of(&[Op::PutSecret]), Some("The host does not accept this name."));
    state.begin(Op::DeleteSecret);
    assert!(state.finish_secret_write(Op::DeleteSecret, Ok(())));
    assert_eq!((state.busy, state.failure.is_none()), (None, true));
}

#[test]
fn a_write_that_never_left_the_app_says_the_host_is_unreachable() {
    let mut state = locked();
    state.begin(Op::Unlock);
    state.fail_to_send(Op::Unlock);
    assert_eq!(state.busy, None);
    assert_eq!(state.failure_of(&[Op::Unlock]), Some("The host is not reachable. Try again."));
}

#[test]
fn a_locked_vault_stays_closed_when_the_link_is_lost() {
    // A lost link answers every read with `unavailable`.
    let mut state = locked();
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(state.gate(), Gate::Failure, "closed, and it never reads as open");
    let mut fresh = VaultState::default();
    fresh.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(fresh.gate(), Gate::Failure);
}

#[test]
fn unlocked_then_locked_then_a_read_error_stays_closed() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(status("unlocked")));
    state.apply_status(seq(), Ok(status("locked")));
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(state.last_known, Phase::Locked);
    assert_eq!(state.gate(), Gate::Failure);
}

#[test]
fn a_late_answer_to_an_older_read_does_not_undo_a_lock() {
    let mut state = VaultState::default();
    let (older, newer) = (seq(), seq());
    assert!(state.apply_status(newer, Ok(at(6, "locked"))));
    assert!(!state.apply_status(older, Ok(at(5, "unlocked"))), "the older revision is dropped");
    assert_eq!((state.phase, state.gate()), (Phase::Locked, Gate::Unlock));
    assert!(!state.apply_status(older, Err(failure("unavailable"))), "so is an older failure");
    assert_eq!(state.phase, Phase::Locked);
}

#[test]
fn a_lower_revision_of_the_same_incarnation_is_stale_and_a_new_incarnation_is_not() {
    let mut state = VaultState::default();
    assert!(state.apply_status(seq(), Ok(at(5, "locked"))));
    assert!(!state.apply_status(seq(), Ok(at(4, "unlocked"))), "even when it was asked for later");
    assert_eq!(state.phase, Phase::Locked);
    assert!(state.apply_status(seq(), Ok(at(5, "locked"))), "the same revision is the same state");
    let restarted = VaultStatus { incarnation: "other".into(), ..at(1, "unlocked") };
    assert!(state.apply_status(seq(), Ok(restarted)), "a restarted host starts its count again");
    assert_eq!(state.phase, Phase::Unlocked);
}

#[test]
fn a_late_secret_list_does_not_replace_a_newer_one() {
    let mut state = VaultState::default();
    let (older, newer) = (seq(), seq());
    let one = Secret { secret_id: "s1".into(), ..Default::default() };
    assert!(state.apply_secrets(newer, Ok(vec![one.clone(), one])));
    assert!(!state.apply_secrets(older, Ok(Vec::new())));
    assert_eq!(state.secrets.len(), 2);
}

#[test]
fn a_lock_answer_after_a_newer_issued_unlocked_read_is_still_locked() {
    let mut state = VaultState::default();
    assert!(state.apply_status(seq(), Ok(at(5, "unlocked"))));
    let (lock, read) = (seq(), seq());
    // The read was issued later but the host served it before the lock: unlocked at revision 5.
    assert!(state.apply_status(read, Ok(at(5, "unlocked"))));
    // The lock answer carries revision 6 and arrives last.
    assert!(state.apply_status(lock, Ok(at(6, "locked"))));
    assert_eq!(state.phase, Phase::Locked);
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(state.gate(), Gate::Failure);
}

#[test]
fn a_lock_answer_after_a_newer_issued_failed_read_is_gated() {
    let mut state = VaultState::default();
    assert!(state.apply_status(seq(), Ok(at(5, "unlocked"))));
    let (lock, read) = (seq(), seq());
    assert!(state.apply_status(read, Err(failure("unavailable"))));
    assert_eq!(state.gate(), Gate::Open, "the last status was unlocked");
    assert!(state.apply_status(lock, Ok(at(6, "locked"))));
    assert_eq!(state.last_known, Phase::Locked);
    assert_eq!(state.gate(), Gate::Unlock);
}

#[test]
fn a_failure_older_than_an_applied_status_is_dropped_and_a_new_incarnation_needs_a_newer_call() {
    let mut state = VaultState::default();
    let (older, newer) = (seq(), seq());
    assert!(state.apply_status(newer, Ok(at(5, "locked"))));
    assert!(!state.apply_status(older, Err(failure("unavailable"))));
    assert_eq!(state.gate(), Gate::Unlock);
    let restarted = VaultStatus { incarnation: "other".into(), ..at(1, "unlocked") };
    assert!(!state.apply_status(older, Ok(restarted)), "another incarnation cannot be ordered, so the older call loses");
}

#[test]
fn a_reconnect_forgets_the_old_unlocked_and_a_failing_read_stays_closed() {
    let mut state = VaultState::default();
    state.apply_status(seq(), Ok(at(5, "unlocked")));
    assert_eq!(state.gate(), Gate::Open);
    state.reconnected();
    assert_eq!(state.gate(), Gate::Loading);
    state.apply_status(seq(), Err(failure("unavailable")));
    assert_eq!(state.gate(), Gate::Failure);
    // A host that is reachable again answers, from a new incarnation.
    let restarted = VaultStatus { incarnation: "other".into(), ..at(1, "locked") };
    assert!(state.apply_status(seq(), Ok(restarted)));
    assert_eq!(state.gate(), Gate::Unlock);
}
