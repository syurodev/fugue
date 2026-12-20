//! The layout side of the link thread (FUG-436): the read and the write of a window's saved layout, and the answers.
//! Nothing is followed (the host sends no event this client needs); the store reads again after a conflict.

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::layout::{put_failure, SavedLayout, CODE_TOO_LARGE, MAX_LAYOUT_WRITE_BYTES};
use super::worker::Updates;
use super::Update;

pub enum LayoutCommand {
    /// Read the stored layout of `window_id`.
    Load { window_id: String },
    /// Store `document` as the layout of `window_id`, naming the revision it was based on. `command_id` is new for each attempt.
    Put { command_id: String, window_id: String, expected_revision: u64, document: Vec<u8> },
}

// The document names sessions: it is never printed.
impl std::fmt::Debug for LayoutCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load { window_id } => f.debug_struct("Load").field("window_id", window_id).finish(),
            Self::Put { window_id, expected_revision, document, .. } => f
                .debug_struct("Put")
                .field("window_id", window_id)
                .field("expected_revision", expected_revision)
                .field("bytes", &document.len())
                .finish(),
        }
    }
}

#[derive(Debug)]
pub enum LayoutUpdate {
    /// `seq` rises with every read, so a late answer to an older read can be dropped.
    Loaded { seq: u64, window_id: String, result: Result<SavedLayout, RpcFailure> },
    /// The new revision. A document over the write limit is refused, before any call, with `layout.too_large`.
    Saved { window_id: String, result: Result<u64, RpcFailure> },
}

static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn dispatch(client: &HostClient, updates: &Updates, command: LayoutCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            LayoutCommand::Load { window_id } => {
                let result = client.saved_layout(&window_id).await.map_err(RpcFailure::from);
                LayoutUpdate::Loaded { seq, window_id, result }
            }
            LayoutCommand::Put { command_id, window_id, expected_revision, document } => {
                let result = if document.len() > MAX_LAYOUT_WRITE_BYTES {
                    Err(RpcFailure { code: CODE_TOO_LARGE.into() })
                } else {
                    client.put_layout(&command_id, &window_id, expected_revision, document).await.map_err(put_failure)
                };
                LayoutUpdate::Saved { window_id, result }
            }
        };
        updates.send(Update::Layout(update));
    });
}

/// While there is no connection a command cannot run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: LayoutCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let update = match command {
        LayoutCommand::Load { window_id } => LayoutUpdate::Loaded { seq: next_seq(), window_id, result: Err(failure()) },
        LayoutCommand::Put { window_id, .. } => LayoutUpdate::Saved { window_id, result: Err(failure()) },
    };
    updates.send(Update::Layout(update));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_read_takes_a_higher_number_than_the_one_before() {
        let (a, b) = (next_seq(), next_seq());
        assert!(a < b);
    }

    #[test]
    fn a_command_never_prints_its_document() {
        let put =
            LayoutCommand::Put { command_id: "c".into(), window_id: "w".into(), expected_revision: 2, document: b"sess-secret".to_vec() };
        assert!(!format!("{put:?}").contains("sess-secret"));
    }
}
