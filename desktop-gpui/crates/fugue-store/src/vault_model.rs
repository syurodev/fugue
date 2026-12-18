//! The vault state and every transition on it, ported from `desktop/src/renderer/data/vaultHooks.ts`,
//! `startupGate.ts` and the pending flags of `VaultGate.tsx`. It holds no GPUI and no hostlink call, so each
//! rule is a plain test. The client only shows what the host reports: a phase is never guessed, and a state
//! the client does not know fails closed (`Phase::Unknown`).
//!
//! It never holds a secret: a passphrase or a secret value is moved to the link by the store and gone before
//! any state changes. The recovery key is held by the store entity, outside this state, for as long as its
//! panel is open.

use fugue_hostlink::{Secret, VaultFailure, VaultStatus, STATE_LOCKED, STATE_NOT_CONFIGURED, STATE_UNLOCKED};

use crate::vault_errors::{read_words, words};

/// The host's vault states; `Loading` before the first answer, `Unknown` when a read failed or the host named a
/// state this client does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Loading,
    NotConfigured,
    Locked,
    Unlocked,
    Unknown,
}

impl Phase {
    fn of(state: &str) -> Self {
        match state {
            STATE_NOT_CONFIGURED => Self::NotConfigured,
            STATE_LOCKED => Self::Locked,
            STATE_UNLOCKED => Self::Unlocked,
            _ => Self::Unknown,
        }
    }
}

/// A vault write. One at a time: a second is refused while one is in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Setup,
    Unlock,
    UnlockWithRecovery,
    Lock,
    PutSecret,
    DeleteSecret,
}

/// A failed write, with the safe sentence for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub op: Op,
    pub message: String,
}

/// Which screen stands in front of the app (`resolveGateScreen`). Everything but a known `unlocked` fails
/// closed, with one exception: a host that stops answering after the vault was seen unlocked keeps the app
/// open, whose own banners say the connection is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Loading,
    Setup,
    RecoveryKey,
    Unlock,
    Failure,
    Open,
}

#[derive(Clone, Debug)]
pub struct VaultState {
    pub phase: Phase,
    /// The wait after too many failed unlocks, from the status or from the refusal.
    pub retry_after_seconds: u64,
    /// Set while the last read of the status failed.
    pub status_error: Option<String>,
    /// The vault was seen unlocked since the app opened.
    pub held_unlocked: bool,
    pub busy: Option<Op>,
    pub failure: Option<Failed>,
    /// A setup returned a recovery key the user has not confirmed yet.
    pub recovery_pending: bool,
    pub secrets: Vec<Secret>,
    pub secrets_loaded: bool,
    pub secrets_error: Option<String>,
}

impl Default for VaultState {
    fn default() -> Self {
        Self {
            phase: Phase::Loading,
            retry_after_seconds: 0,
            status_error: None,
            held_unlocked: false,
            busy: None,
            failure: None,
            recovery_pending: false,
            secrets: Vec::new(),
            secrets_loaded: false,
            secrets_error: None,
        }
    }
}

impl VaultState {
    pub fn gate(&self) -> Gate {
        // The key is shown once, before the app, even though the vault is already unlocked by then.
        if self.recovery_pending {
            return Gate::RecoveryKey;
        }
        if self.status_error.is_some() {
            return if self.held_unlocked { Gate::Open } else { Gate::Failure };
        }
        match self.phase {
            Phase::Loading => Gate::Loading,
            Phase::Unlocked => Gate::Open,
            Phase::Locked => Gate::Unlock,
            Phase::NotConfigured => Gate::Setup,
            Phase::Unknown => Gate::Failure,
        }
    }

    /// Secrets change only when the host said `unlocked`; every other phase fails closed.
    pub fn can_mutate_secrets(&self) -> bool {
        self.phase == Phase::Unlocked && self.status_error.is_none()
    }

    /// The failure of `op`, if that is the last write and it failed.
    pub fn failure_of(&self, ops: &[Op]) -> Option<&str> {
        self.failure.as_ref().filter(|f| ops.contains(&f.op)).map(|f| f.message.as_str())
    }

    pub fn is_busy(&self, op: Op) -> bool {
        self.busy == Some(op)
    }

    /// Claims the one write slot. False while another write runs. Clears the last failure.
    pub fn begin(&mut self, op: Op) -> bool {
        if self.busy.is_some() {
            return false;
        }
        self.busy = Some(op);
        self.failure = None;
        true
    }

    /// The write could not leave the app: nothing was sent.
    pub fn fail_to_send(&mut self, op: Op) {
        self.finish(op, Some("unavailable"), 0);
    }

    fn finish(&mut self, op: Op, failure: Option<&str>, retry_after_seconds: u64) {
        self.busy = None;
        self.failure = failure.map(|code| Failed { op, message: words(op, code, retry_after_seconds) });
        if failure.is_some() && retry_after_seconds > 0 {
            self.retry_after_seconds = retry_after_seconds;
        }
    }

    /// A read of the status answered or failed.
    pub fn apply_status(&mut self, result: Result<VaultStatus, VaultFailure>) {
        match result {
            Ok(status) => {
                self.phase = Phase::of(&status.state);
                self.retry_after_seconds = status.retry_after_seconds;
                self.status_error = None;
                if self.phase == Phase::Unlocked {
                    self.held_unlocked = true;
                }
            }
            Err(failure) => {
                self.phase = Phase::Unknown;
                self.status_error = Some(read_words("vault status", &failure.code));
            }
        }
    }

    pub fn apply_secrets(&mut self, result: Result<Vec<Secret>, VaultFailure>) {
        match result {
            Ok(secrets) => {
                self.secrets = secrets;
                self.secrets_loaded = true;
                self.secrets_error = None;
            }
            Err(failure) => self.secrets_error = Some(read_words("secret list", &failure.code)),
        }
    }

    /// The answer to a setup. True when the vault was created and its key is to be shown.
    pub fn finish_setup(&mut self, result: Result<VaultStatus, VaultFailure>, has_key: bool) -> bool {
        match result {
            Ok(status) => {
                self.apply_status(Ok(status));
                self.busy = None;
                self.failure = None;
                self.recovery_pending = has_key;
                if !has_key {
                    // The vault exists now; without its key there is nothing to show and nothing to confirm.
                    self.failure =
                        Some(Failed { op: Op::Setup, message: "The vault was created, but its recovery key could not be read.".into() });
                }
                has_key
            }
            Err(failure) => {
                self.finish(Op::Setup, Some(&failure.code), failure.retry_after_seconds);
                false
            }
        }
    }

    /// The answer to an unlock (`Op::Unlock` or `Op::UnlockWithRecovery`) or a lock.
    pub fn finish_status_write(&mut self, op: Op, result: Result<VaultStatus, VaultFailure>) -> bool {
        match result {
            Ok(status) => {
                self.apply_status(Ok(status));
                self.finish(op, None, 0);
                true
            }
            Err(failure) => {
                self.finish(op, Some(&failure.code), failure.retry_after_seconds);
                false
            }
        }
    }

    /// The answer to a put or a delete (the host's answer to a put is the secret, which the list read replaces).
    pub fn finish_secret_write(&mut self, op: Op, result: Result<(), VaultFailure>) -> bool {
        match result {
            Ok(()) => {
                self.finish(op, None, 0);
                true
            }
            Err(failure) => {
                self.finish(op, Some(&failure.code), failure.retry_after_seconds);
                false
            }
        }
    }

    /// The user confirmed the recovery key.
    pub fn close_recovery(&mut self) {
        self.recovery_pending = false;
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }
}

#[cfg(test)]
#[path = "vault_model_tests.rs"]
mod tests;
