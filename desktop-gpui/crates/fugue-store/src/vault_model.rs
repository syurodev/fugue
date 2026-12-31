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
/// closed, with one exception: a host that stops answering while the last status the host gave was `unlocked`
/// keeps the app open, whose own banners say the connection is down. A lock the host reported takes that
/// exception away. The gate does not look at the connection: a lost link with a locked vault is still closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Loading,
    Setup,
    RecoveryKey,
    Unlock,
    /// A setup made the vault but no recovery key could be shown: the user is told so before the app opens.
    KeyUnavailable,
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
    /// The phase of the last status read that succeeded. A failed read leaves it alone.
    pub last_known: Phase,
    /// The call number, incarnation and revision of the newest status applied; older ones are dropped.
    status_seq: u64,
    status_incarnation: String,
    status_revision: u64,
    secrets_seq: u64,
    pub busy: Option<Op>,
    pub failure: Option<Failed>,
    /// A setup returned a recovery key the user has not confirmed yet.
    pub recovery_pending: bool,
    /// A setup succeeded and the host sent no key the client could show; the user has not been told yet.
    pub recovery_missing: bool,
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
            last_known: Phase::Loading,
            status_seq: 0,
            status_incarnation: String::new(),
            status_revision: 0,
            secrets_seq: 0,
            busy: None,
            failure: None,
            recovery_pending: false,
            recovery_missing: false,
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
        if self.recovery_missing {
            return Gate::KeyUnavailable;
        }
        if self.status_error.is_some() {
            return if self.last_known == Phase::Unlocked { Gate::Open } else { Gate::Failure };
        }
        match self.phase {
            Phase::Loading => Gate::Loading,
            Phase::Unlocked => Gate::Open,
            Phase::Locked => Gate::Unlock,
            Phase::NotConfigured => Gate::Setup,
            Phase::Unknown => Gate::Failure,
        }
    }

    /// Changes with every change of the vault's state the host told of, also a lock and an unlock drawn by no frame.
    pub fn epoch(&self) -> (String, u64) {
        (self.status_incarnation.clone(), self.status_revision)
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

    /// A read of the status answered or failed. `seq` is the number the call took when it started.
    ///
    /// A status is ordered by what the host says: within one incarnation the revision rises with every change of
    /// state, so a status is applied when its revision is not lower than the applied one, whatever call it
    /// answers (a lock's answer can arrive after a read that was started later but served earlier). A status of
    /// another incarnation has no revision to compare, so only an answer to a newer call than the newest applied
    /// is taken. A failure is applied only when its call is newer than every status applied so far, and a later
    /// status with a revision that is not lower clears it. Returns whether the answer was applied.
    pub fn apply_status(&mut self, seq: u64, result: Result<VaultStatus, VaultFailure>) -> bool {
        match result {
            Ok(status) => {
                let same = status.incarnation == self.status_incarnation;
                if same && status.revision < self.status_revision || !same && seq <= self.status_seq {
                    return false;
                }
                self.status_seq = self.status_seq.max(seq);
                self.phase = Phase::of(&status.state);
                self.last_known = self.phase;
                self.retry_after_seconds = status.retry_after_seconds;
                self.status_incarnation = status.incarnation;
                self.status_revision = status.revision;
                self.status_error = None;
            }
            Err(failure) => {
                if seq <= self.status_seq {
                    return false;
                }
                self.status_seq = seq;
                self.phase = Phase::Unknown;
                self.status_error = Some(read_words("vault status", &failure.code));
            }
        }
        true
    }

    /// The link came back after it was down, possibly to a host that restarted: what the old connection knew of
    /// the vault is forgotten, so the gate shows the check until the first read answers, and a failing read
    /// leaves it closed.
    pub fn reconnected(&mut self) {
        self.phase = Phase::Loading;
        self.last_known = Phase::Loading;
        self.status_error = None;
    }

    /// The secret list, with the same ordering rule: an answer to an older read than the newest applied is dropped.
    pub fn apply_secrets(&mut self, seq: u64, result: Result<Vec<Secret>, VaultFailure>) -> bool {
        if seq < self.secrets_seq {
            return false;
        }
        self.secrets_seq = seq;
        match result {
            Ok(secrets) => {
                self.secrets = secrets;
                self.secrets_loaded = true;
                self.secrets_error = None;
            }
            Err(failure) => self.secrets_error = Some(read_words("secret list", &failure.code)),
        }
        true
    }

    /// The answer to a setup. True when the vault was created and its key is to be shown. A vault created without
    /// a key to show keeps the gate on `KeyUnavailable` until the user has been told.
    pub fn finish_setup(&mut self, seq: u64, result: Result<VaultStatus, VaultFailure>, has_key: bool) -> bool {
        match result {
            Ok(status) => {
                self.apply_status(seq, Ok(status));
                self.busy = None;
                self.failure = None;
                self.recovery_pending = has_key;
                self.recovery_missing = !has_key;
                has_key
            }
            Err(failure) => {
                self.finish(Op::Setup, Some(&failure.code), failure.retry_after_seconds);
                false
            }
        }
    }

    /// The answer to an unlock (`Op::Unlock` or `Op::UnlockWithRecovery`) or a lock.
    pub fn finish_status_write(&mut self, op: Op, seq: u64, result: Result<VaultStatus, VaultFailure>) -> bool {
        match result {
            Ok(status) => {
                self.apply_status(seq, Ok(status));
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

    /// The user confirmed the recovery key, or was told there is none to show.
    pub fn close_recovery(&mut self) {
        self.recovery_pending = false;
        self.recovery_missing = false;
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }
}

#[cfg(test)]
#[path = "vault_model_tests.rs"]
mod tests;
