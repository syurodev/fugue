//! The Code module's side of the link thread (FUG-496): its commands, their answers, and the host's word that a
//! watched file changed.
//!
//! Owner: hostlink. Callers: `worker.rs`; the store sends the commands.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::code::{FileAt, FileRead, LinkVerdict};
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::subscriptions::{Flow, Handler, Subscriptions};
use super::worker::Updates;
use super::Update;

const TOPIC_WORKSPACE_FILES: &str = "workspace_files";
const EVENT_FILE_CHANGED: &str = "file_changed";

/// `owner` is the asker's token: every window hears every answer, and takes only its own.
pub enum CodeCommand {
    Read {
        owner: u64,
        at: FileAt,
        stamp: String,
    },
    Follow {
        owner: u64,
        at: FileAt,
        destination: String,
    },
    /// Every file the window wants to hear of, relative to its root.
    Watch {
        owner: u64,
        window_id: String,
        files: Vec<FileAt>,
    },
}

/// The answers to reads and links carry the number of their call, rising across calls, so a late one can be dropped.
pub enum CodeUpdate {
    Read {
        owner: u64,
        seq: u64,
        at: FileAt,
        result: Result<Box<FileRead>, RpcFailure>,
    },
    Followed {
        owner: u64,
        seq: u64,
        at: FileAt,
        destination: String,
        result: Result<LinkVerdict, RpcFailure>,
    },
    /// Whether the host took the set of watched files.
    Watched {
        owner: u64,
        files: Vec<FileAt>,
        result: Result<(), RpcFailure>,
    },
    /// The watched file at `at`, relative to its root, changed or went away.
    Changed {
        at: FileAt,
        deleted: bool,
    },
    /// Changes may have been missed: what is shown is read again, and the set of watched files sent again.
    Resync,
}

#[derive(Deserialize)]
struct Changed {
    workspace_id: String,
    #[serde(default)]
    root_name: String,
    path: String,
    #[serde(default)]
    deleted: bool,
}

fn changed(message: &SubscribeResponse) -> Option<CodeUpdate> {
    let Some(Kind::Event(event)) = &message.kind else { return None };
    if event.r#type != EVENT_FILE_CHANGED {
        return None;
    }
    let held: Changed = serde_json::from_slice(&event.payload).ok()?;
    let at = FileAt { workspace_id: held.workspace_id, root: held.root_name, path: held.path };
    Some(CodeUpdate::Changed { at, deleted: held.deleted })
}

/// Follows the changes of watched files. A new or resumed stream may have missed one, so it says so.
pub fn follow_topics(subs: &mut Subscriptions<HostClient>, updates: &Updates) {
    let (on_message, on_resync) = (updates.clone(), updates.clone());
    updates.send(Update::Code(CodeUpdate::Resync));
    subs.add(
        TOPIC_WORKSPACE_FILES,
        Handler::new(
            move |message| {
                if let Some(update) = changed(&message) {
                    on_message.send(Update::Code(update));
                }
                Flow::Continue
            },
            move || on_resync.send(Update::Code(CodeUpdate::Resync)),
        ),
    );
}

static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// Runs a command on its own task and reports its answer. One window keeps one `Watch` in flight (`code_reads.rs`),
/// so the sets reach the host in the order they were made.
pub fn dispatch(client: &HostClient, updates: &Updates, command: CodeCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            CodeCommand::Read { owner, at, stamp } => {
                let result = client.read_code_file(&at, &stamp).await.map(Box::new).map_err(RpcFailure::from);
                CodeUpdate::Read { owner, seq, at, result }
            }
            CodeCommand::Follow { owner, at, destination } => {
                let result = client.follow_code_link(&at, &destination).await.map_err(RpcFailure::from);
                CodeUpdate::Followed { owner, seq, at, destination, result }
            }
            CodeCommand::Watch { owner, window_id, files } => {
                let result = client.watch_files(&window_id, &files).await.map(drop).map_err(RpcFailure::from);
                CodeUpdate::Watched { owner, files, result }
            }
        };
        updates.send(Update::Code(update));
    });
}

/// While there is no connection a command cannot run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: CodeCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let seq = next_seq();
    let update = match command {
        CodeCommand::Read { owner, at, .. } => CodeUpdate::Read { owner, seq, at, result: Err(failure()) },
        CodeCommand::Follow { owner, at, destination } => CodeUpdate::Followed { owner, seq, at, destination, result: Err(failure()) },
        CodeCommand::Watch { owner, files, .. } => CodeUpdate::Watched { owner, files, result: Err(failure()) },
    };
    updates.send(Update::Code(update));
}

#[cfg(test)]
#[path = "code_link_tests.rs"]
mod tests;
