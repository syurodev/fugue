//! The vault store: a GPUI model over `VaultState` that sends the user's choices to the link as commands and
//! folds the link's answers and the `vault` topic's re-reads back in. The views observe it and never see the
//! hostlink. State and transitions are in `vault_model.rs`, wording in `vault_errors.rs`.
//!
//! Secret material: a passphrase, a recovery key typed to unlock, or a secret value arrives as a `SecretText`,
//! is moved into the command and is gone from the store at once; the store keeps nothing of it, and a command
//! that is refused drops it, which overwrites it. The one secret the store holds is the recovery key a setup
//! returns, outside `VaultState`, until the user closes its panel: it is shown once and overwritten when dropped.

use fugue_hostlink::{Command, Handle, NewSecret, RecoveryKey, SecretText, VaultCommand, VaultUpdate};
use gpui::{Context, EventEmitter};

use crate::vault_model::{Gate, Op, Phase, VaultState};

/// What a view may react to besides a plain redraw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultEvent {
    /// A write came back. A view empties or closes the form of `op` on success and keeps it on failure.
    Settled { op: Op, ok: bool },
}

pub struct VaultStore {
    state: VaultState,
    /// `None` in demo mode and when the link thread did not start: there is no vault to gate on.
    host: Option<Handle>,
    /// The recovery key of the setup that just ran. Shown once; dropping it overwrites it.
    recovery_key: Option<RecoveryKey>,
}

impl EventEmitter<VaultEvent> for VaultStore {}

impl VaultStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: VaultState::default(), host, recovery_key: None }
    }

    /// True while the first secret list is still on its way.
    pub fn secrets_pending(&self) -> bool {
        self.host.is_some() && !self.state.secrets_loaded && self.state.secrets_error.is_none()
    }

    pub fn state(&self) -> &VaultState {
        &self.state
    }

    /// The screen in front of the app. In demo mode there is no vault, so nothing is in front.
    pub fn gate(&self) -> Gate {
        if self.host.is_none() {
            Gate::Open
        } else {
            self.state.gate()
        }
    }

    /// The recovery key to draw, while its panel is open. This is the only way to read it.
    pub fn recovery_key(&self) -> Option<&str> {
        self.recovery_key.as_ref().map(RecoveryKey::as_str)
    }

    fn send(&self, command: VaultCommand) -> bool {
        match &self.host {
            Some(host) => host.send(Command::Vault(command)),
            None => false,
        }
    }

    /// Claims the write slot and sends the command; when it cannot leave the app, says so.
    fn write(&mut self, op: Op, command: VaultCommand, cx: &mut Context<Self>) -> bool {
        if !self.state.begin(op) {
            return false;
        }
        let sent = self.send(command);
        if !sent {
            self.state.fail_to_send(op);
        }
        cx.notify();
        sent
    }

    /// Creates the vault. Returns false when nothing was sent, so the caller keeps what the user typed.
    pub fn setup(&mut self, passphrase: SecretText, cx: &mut Context<Self>) -> bool {
        if passphrase.is_empty() || self.state.phase != Phase::NotConfigured {
            return false;
        }
        self.write(Op::Setup, VaultCommand::Setup { passphrase }, cx)
    }

    pub fn unlock(&mut self, passphrase: SecretText, cx: &mut Context<Self>) -> bool {
        if passphrase.is_empty() || self.state.phase != Phase::Locked {
            return false;
        }
        self.write(Op::Unlock, VaultCommand::Unlock { passphrase }, cx)
    }

    pub fn unlock_with_recovery(&mut self, key: SecretText, cx: &mut Context<Self>) -> bool {
        if key.is_empty() || self.state.phase != Phase::Locked {
            return false;
        }
        self.write(Op::UnlockWithRecovery, VaultCommand::UnlockWithRecovery { key }, cx)
    }

    pub fn lock(&mut self, cx: &mut Context<Self>) -> bool {
        if self.state.phase != Phase::Unlocked {
            return false;
        }
        self.write(Op::Lock, VaultCommand::Lock, cx)
    }

    /// Stores or replaces a secret. Only while the host said `unlocked`. Each attempt is its own command: the
    /// value is typed again after a failure.
    pub fn put_secret(&mut self, secret: NewSecret, cx: &mut Context<Self>) -> bool {
        if !self.state.can_mutate_secrets() || secret.name.trim().is_empty() || secret.value.is_empty() {
            return false;
        }
        let command_id = uuid::Uuid::new_v4().to_string();
        self.write(Op::PutSecret, VaultCommand::PutSecret { command_id, secret }, cx)
    }

    pub fn delete_secret(&mut self, secret_id: &str, cx: &mut Context<Self>) -> bool {
        if !self.state.can_mutate_secrets() {
            return false;
        }
        let command = VaultCommand::DeleteSecret { command_id: uuid::Uuid::new_v4().to_string(), secret_id: secret_id.to_owned() };
        self.write(Op::DeleteSecret, command, cx)
    }

    /// Reads the status again (Retry on the failure screen).
    pub fn retry_status(&mut self, cx: &mut Context<Self>) {
        self.ask_status(cx);
    }

    /// `retry_status` for who has to know: false when the read could not be sent, so no answer will come.
    pub(crate) fn ask_status(&mut self, cx: &mut Context<Self>) -> bool {
        let sent = self.send(VaultCommand::Status);
        cx.notify();
        sent
    }

    pub fn refresh_secrets(&mut self, cx: &mut Context<Self>) {
        self.send(VaultCommand::Secrets);
        cx.notify();
    }

    /// The panel of the recovery key was closed: the key is overwritten and gone.
    pub fn close_recovery_key(&mut self, cx: &mut Context<Self>) {
        self.recovery_key = None;
        self.state.close_recovery();
        cx.notify();
    }

    pub fn clear_failure(&mut self, cx: &mut Context<Self>) {
        self.state.clear_failure();
        cx.notify();
    }

    /// The link is Connected again after being down: see `VaultState::reconnected`.
    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        self.state.reconnected();
        cx.notify();
    }

    /// Folds in what the link reported: a re-read after a `vault` topic signal or the answer to a command.
    pub fn apply(&mut self, update: VaultUpdate, cx: &mut Context<Self>) {
        let settled = match update {
            VaultUpdate::Status { seq, result } => {
                self.state.apply_status(seq, result);
                None
            }
            VaultUpdate::Secrets { seq, result } => {
                self.state.apply_secrets(seq, result);
                None
            }
            VaultUpdate::SetupDone { seq, result } => {
                let ok = result.is_ok();
                let (result, key) = match result {
                    Ok(outcome) => (Ok(outcome.status), outcome.key),
                    Err(failure) => (Err(failure), None),
                };
                self.recovery_key = key;
                self.state.finish_setup(seq, result, self.recovery_key.is_some());
                self.send(VaultCommand::Status);
                Some((Op::Setup, ok))
            }
            VaultUpdate::Unlocked { recovery, seq, result } => {
                let op = if recovery { Op::UnlockWithRecovery } else { Op::Unlock };
                let ok = self.state.finish_status_write(op, seq, result);
                self.send(VaultCommand::Status);
                Some((op, ok))
            }
            VaultUpdate::Locked { seq, result } => {
                let ok = self.state.finish_status_write(Op::Lock, seq, result);
                self.send(VaultCommand::Status);
                Some((Op::Lock, ok))
            }
            VaultUpdate::SecretPut(result) => {
                let ok = self.state.finish_secret_write(Op::PutSecret, result.map(drop));
                self.send(VaultCommand::Secrets);
                Some((Op::PutSecret, ok))
            }
            VaultUpdate::SecretDeleted { result, .. } => {
                let ok = self.state.finish_secret_write(Op::DeleteSecret, result);
                self.send(VaultCommand::Secrets);
                Some((Op::DeleteSecret, ok))
            }
        };
        if let Some((op, ok)) = settled {
            cx.emit(VaultEvent::Settled { op, ok });
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
