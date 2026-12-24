//! The layout side of the link thread (FUG-436): the read and the write of a window's saved layout, and the answers.
//! Nothing is followed (the host sends no event this client needs); the store reads again after a conflict.

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::layout::{put_failure, SavedLayout, CODE_TOO_LARGE, MAX_LAYOUT_WRITE_BYTES};
use super::worker::Updates;
use super::Update;

pub enum LayoutCommand {
    /// Read the stored layout of `window_id`. `generation` is the caller's number for this read, echoed in the answer, so an
    /// answer to a read the caller has since replaced can be told apart.
    Load { window_id: String, generation: u64, owner: u64 },
    /// Store `document` as the layout of `window_id`, naming the revision it was based on. `command_id` is new for each attempt.
    Put { command_id: String, window_id: String, expected_revision: u64, document: Vec<u8>, owner: u64 },
}

// The document names sessions and paths: it is never printed.
impl std::fmt::Debug for LayoutCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load { window_id, generation, .. } => {
                f.debug_struct("Load").field("window_id", window_id).field("generation", generation).finish()
            }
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
    /// The answer to the read numbered `generation`. `owner` is the token of the store that asked: an answer for another store (one
    /// that held the same window id before) is not for this one.
    Loaded { generation: u64, window_id: String, result: Result<SavedLayout, RpcFailure>, owner: u64 },
    /// The new revision. A document over the write limit is refused, before any call, with `layout.too_large`.
    Saved { window_id: String, result: Result<u64, RpcFailure>, owner: u64 },
}

pub fn dispatch(client: &HostClient, updates: &Updates, command: LayoutCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let update = match command {
            LayoutCommand::Load { window_id, generation, owner } => {
                let result = client.saved_layout(&window_id).await.map_err(RpcFailure::from);
                LayoutUpdate::Loaded { generation, window_id, result, owner }
            }
            LayoutCommand::Put { command_id, window_id, expected_revision, document, owner } => {
                let result = if document.len() > MAX_LAYOUT_WRITE_BYTES {
                    Err(RpcFailure { code: CODE_TOO_LARGE.into() })
                } else {
                    client.put_layout(&command_id, &window_id, expected_revision, document).await.map_err(put_failure)
                };
                LayoutUpdate::Saved { window_id, result, owner }
            }
        };
        updates.send(Update::Layout(update));
    });
}

/// While there is no connection a command cannot run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: LayoutCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let update = match command {
        LayoutCommand::Load { window_id, generation, owner } => {
            LayoutUpdate::Loaded { generation, window_id, result: Err(failure()), owner }
        }
        LayoutCommand::Put { window_id, owner, .. } => LayoutUpdate::Saved { window_id, result: Err(failure()), owner },
    };
    updates.send(Update::Layout(update));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_never_prints_its_document() {
        let put = LayoutCommand::Put {
            command_id: "c".into(),
            window_id: "w".into(),
            expected_revision: 2,
            document: b"sess-secret".to_vec(),
            owner: 0,
        };
        assert!(!format!("{put:?}").contains("sess-secret"));
    }
}
