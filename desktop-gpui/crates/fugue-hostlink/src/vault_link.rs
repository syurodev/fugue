//! The vault side of the link thread (FUG-400): the commands the Vault module sends, the `vault` topic followed
//! for as long as a connection lives, and the answers to the calls. Same shape as `accounts_link.rs`: one command
//! enum, one update enum (`VaultUpdate` in `vault.rs`), `follow_topics` and `dispatch`.
//!
//! The `vault` topic sends a signal and no state: a message of any kind means the vault may have changed, so the
//! status and the secret list are read again. The topic's payload is never read.

use std::sync::atomic::{AtomicU64, Ordering};

use super::client::HostClient;
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::subscriptions::{Flow, Handler, Subscriptions};
use super::topics::TOPIC_VAULT;
use super::vault::{NewSecret, SecretText, VaultFailure, VaultUpdate};
use super::worker::Updates;
use super::Update;

/// What the Vault module asks of the link. Each is a call the host answers; none waits on the UI thread.
pub enum VaultCommand {
    /// Read the vault status.
    Status,
    /// Read the secret list.
    Secrets,
    Setup {
        passphrase: SecretText,
    },
    Unlock {
        passphrase: SecretText,
    },
    UnlockWithRecovery {
        key: SecretText,
    },
    Lock,
    /// `command_id` is new for each attempt: the value is typed again after a failure.
    PutSecret {
        command_id: String,
        secret: NewSecret,
    },
    DeleteSecret {
        command_id: String,
        secret_id: String,
    },
}

/// True for a `vault` topic message that means "read the vault again": a snapshot or any event. The payload is
/// not looked at.
pub fn vault_signal(message: &SubscribeResponse) -> bool {
    matches!(message.kind, Some(Kind::Snapshot(_) | Kind::Event(_)))
}

/// Rises with every call that answers with a status or the list, across the whole process.
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

fn reply(updates: &Updates, update: VaultUpdate) {
    updates.send(Update::Vault(update));
}

/// Reads the status and the secret list.
fn read_again(client: &HostClient, updates: &Updates) {
    dispatch(client, updates, VaultCommand::Status);
    dispatch(client, updates, VaultCommand::Secrets);
}

/// Follows `vault` and reads the status and the secrets once. A message that was dropped only needs the reads.
pub fn follow_topics(subs: &mut Subscriptions<HostClient>, client: &HostClient, updates: &Updates) {
    let (signal_client, signal_updates) = (client.clone(), updates.clone());
    let (resync_client, resync_updates) = (client.clone(), updates.clone());
    subs.add(
        TOPIC_VAULT,
        Handler::new(
            move |message| {
                if vault_signal(&message) {
                    read_again(&signal_client, &signal_updates);
                }
                Flow::Continue
            },
            move || read_again(&resync_client, &resync_updates),
        ),
    );
    read_again(client, updates);
}

/// Runs a command on its own task and reports its answer. A secret in the command moves into the request,
/// which is overwritten when the call returns or the task is dropped.
pub fn dispatch(client: &HostClient, updates: &Updates, command: VaultCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    // Taken here, before the call runs, so a call started later always carries a higher number.
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            VaultCommand::Status => VaultUpdate::Status { seq, result: client.vault_status().await.map_err(VaultFailure::from) },
            VaultCommand::Secrets => VaultUpdate::Secrets { seq, result: client.list_secrets().await.map_err(VaultFailure::from) },
            VaultCommand::Setup { passphrase } => {
                VaultUpdate::SetupDone { seq, result: client.vault_setup(passphrase).await.map_err(VaultFailure::from) }
            }
            VaultCommand::Unlock { passphrase } => {
                VaultUpdate::Unlocked { recovery: false, seq, result: client.vault_unlock(passphrase).await.map_err(VaultFailure::from) }
            }
            VaultCommand::UnlockWithRecovery { key } => VaultUpdate::Unlocked {
                recovery: true,
                seq,
                result: client.vault_unlock_with_recovery(key).await.map_err(VaultFailure::from),
            },
            VaultCommand::Lock => VaultUpdate::Locked { seq, result: client.vault_lock().await.map_err(VaultFailure::from) },
            VaultCommand::PutSecret { command_id, secret } => {
                VaultUpdate::SecretPut(client.put_secret(&command_id, secret).await.map_err(VaultFailure::from))
            }
            VaultCommand::DeleteSecret { command_id, secret_id } => VaultUpdate::SecretDeleted {
                result: client.delete_secret(&command_id, &secret_id).await.map_err(VaultFailure::from),
                secret_id,
            },
        };
        reply(&updates, update);
    });
}

/// While there is no connection a command cannot run; the UI is told so it does not wait for an answer. A
/// secret in the command is dropped, and so overwritten, here.
pub fn refuse(updates: &Updates, command: VaultCommand) {
    let failure = || VaultFailure::code("unavailable");
    let seq = next_seq();
    let update = match command {
        VaultCommand::Status => VaultUpdate::Status { seq, result: Err(failure()) },
        VaultCommand::Secrets => VaultUpdate::Secrets { seq, result: Err(failure()) },
        VaultCommand::Setup { .. } => VaultUpdate::SetupDone { seq, result: Err(failure()) },
        VaultCommand::Unlock { .. } => VaultUpdate::Unlocked { recovery: false, seq, result: Err(failure()) },
        VaultCommand::UnlockWithRecovery { .. } => VaultUpdate::Unlocked { recovery: true, seq, result: Err(failure()) },
        VaultCommand::Lock => VaultUpdate::Locked { seq, result: Err(failure()) },
        VaultCommand::PutSecret { .. } => VaultUpdate::SecretPut(Err(failure())),
        VaultCommand::DeleteSecret { secret_id, .. } => VaultUpdate::SecretDeleted { secret_id, result: Err(failure()) },
    };
    reply(updates, update);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::host::{HostEvent, SnapshotEvent, StreamEnd};

    fn event(kind: &str, payload: &[u8]) -> SubscribeResponse {
        SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: kind.into(), payload: payload.to_vec() })) }
    }

    #[test]
    fn each_call_takes_a_higher_number_than_the_one_before() {
        let (a, b, c) = (next_seq(), next_seq(), next_seq());
        assert!(a < b && b < c);
    }

    #[test]
    fn any_event_or_snapshot_of_the_vault_topic_is_a_signal_whatever_its_payload() {
        assert!(vault_signal(&event("vault.changed", br#"{"state":"unlocked"}"#)));
        assert!(vault_signal(&event("vault.changed", &[0xff, 0x00])));
        assert!(vault_signal(&event("something.else", b"")));
        assert!(vault_signal(&SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent::default())) }));
        assert!(!vault_signal(&SubscribeResponse { kind: Some(Kind::End(StreamEnd::default())) }));
        assert!(!vault_signal(&SubscribeResponse { kind: None }));
    }
}
