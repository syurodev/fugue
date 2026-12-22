//! The preferences side of the link thread (FUG-427): the commands the settings screen sends and the answers.
//! There is no topic for the preferences, so nothing is followed; the store reads again after a write and when
//! the link comes back.

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::preferences::{put_failure, PreferenceChange, Preferences};
use super::worker::Updates;
use super::Update;

pub enum PreferencesCommand {
    Load,
    /// Change one key of `base`, the document the user was looking at: the write names its revision, so a
    /// document that moved on is a conflict and not an overwrite. `command_id` is new for each attempt.
    Set {
        command_id: String,
        base: Preferences,
        change: PreferenceChange,
    },
}

#[derive(Debug)]
pub enum PreferencesUpdate {
    /// `seq` rises with every read, so a late answer to an older read can be dropped.
    Loaded { seq: u64, result: Result<Preferences, RpcFailure> },
    /// The new revision. The write is refused, before any call, when `base` is not writable.
    Saved { result: Result<u64, RpcFailure> },
}

static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn dispatch(client: &HostClient, updates: &Updates, command: PreferencesCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            PreferencesCommand::Load => PreferencesUpdate::Loaded { seq, result: client.preferences().await.map_err(RpcFailure::from) },
            PreferencesCommand::Set { command_id, base, change } => {
                let result = match base.with_change(change) {
                    Ok(document) => client.put_preferences(&command_id, base.revision, document).await.map_err(put_failure),
                    Err(refused) => Err(refused),
                };
                PreferencesUpdate::Saved { result }
            }
        };
        updates.send(Update::Preferences(update));
    });
}

/// While there is no connection a command cannot run; the UI is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: PreferencesCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let update = match command {
        PreferencesCommand::Load => PreferencesUpdate::Loaded { seq: next_seq(), result: Err(failure()) },
        PreferencesCommand::Set { .. } => PreferencesUpdate::Saved { result: Err(failure()) },
    };
    updates.send(Update::Preferences(update));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_read_takes_a_higher_number_than_the_one_before() {
        let (a, b) = (next_seq(), next_seq());
        assert!(a < b);
    }
}
