//! The Code module's side of the link thread (FUG-496): its commands, their answers, and the host's word that a
//! watched file changed.
//!
//! Owner: hostlink. Callers: `worker.rs`; the store sends the commands.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::Deserialize;
use tokio::sync::oneshot;

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::code::{FileAt, FileRead, LinkVerdict};
use super::code_marks::{LineMarks, MarksAsk};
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
        ask: MarksAsk,
    },
    Follow {
        owner: u64,
        at: FileAt,
        destination: String,
    },
    /// A read at the click on "open with the default app": the host decides again on the file as it is now.
    Check {
        owner: u64,
        at: FileAt,
        stamp: String,
        /// That of the shown read, so that its stamp still says "unchanged".
        ask: MarksAsk,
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
        /// The session the marks were asked of.
        session: String,
        result: Result<Box<FileRead>, RpcFailure>,
        marks: Option<LineMarks>,
    },
    Followed {
        owner: u64,
        seq: u64,
        at: FileAt,
        destination: String,
        result: Result<LinkVerdict, RpcFailure>,
    },
    /// The answer of a `Check`.
    Checked {
        owner: u64,
        at: FileAt,
        result: Result<Box<FileRead>, RpcFailure>,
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

/// The turns of each window's `Watch` calls: the next one starts when the last has been answered, so the sets reach
/// the host in the order they were made. The store keeps one in flight itself, but not for a window that closes.
#[derive(Default)]
struct Turns(HashMap<String, oneshot::Receiver<()>>);

/// One call's turn: `before` ends when the call ahead of it has, and dropping `_done` lets the next one go.
struct Turn {
    before: Option<oneshot::Receiver<()>>,
    _done: oneshot::Sender<()>,
}

impl Turns {
    fn take(&mut self, window_id: &str) -> Turn {
        let (done, next) = oneshot::channel();
        Turn { before: self.0.insert(window_id.to_owned(), next), _done: done }
    }
}

impl Turn {
    async fn wait(&mut self) {
        if let Some(before) = self.before.take() {
            // It ends with an error when the call ahead drops its end: that is its signal.
            let _ = before.await;
        }
    }
}

static TURNS: LazyLock<Mutex<Turns>> = LazyLock::new(Mutex::default);

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: CodeCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    // Taken here, in the order of the commands, not in the order the tasks first run.
    let turn = match &command {
        CodeCommand::Watch { window_id, .. } => Some(TURNS.lock().unwrap_or_else(PoisonError::into_inner).take(window_id)),
        _ => None,
    };
    tokio::spawn(async move {
        let mut turn = turn;
        if let Some(turn) = &mut turn {
            turn.wait().await;
        }
        let update = match command {
            CodeCommand::Read { owner, at, stamp, ask } => {
                let (result, marks) = match client.read_code_file(&at, &stamp, &ask).await {
                    Ok((read, marks)) => (Ok(Box::new(read)), marks),
                    Err(err) => (Err(RpcFailure::from(err)), None),
                };
                CodeUpdate::Read { owner, seq, at, session: ask.session_id, result, marks }
            }
            CodeCommand::Follow { owner, at, destination } => {
                let result = client.follow_code_link(&at, &destination).await.map_err(RpcFailure::from);
                CodeUpdate::Followed { owner, seq, at, destination, result }
            }
            CodeCommand::Check { owner, at, stamp, ask } => {
                let result = client.read_code_file(&at, &stamp, &ask).await.map(|(read, _)| Box::new(read)).map_err(RpcFailure::from);
                CodeUpdate::Checked { owner, at, result }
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
        CodeCommand::Read { owner, at, ask, .. } => {
            CodeUpdate::Read { owner, seq, at, session: ask.session_id, result: Err(failure()), marks: None }
        }
        CodeCommand::Follow { owner, at, destination } => CodeUpdate::Followed { owner, seq, at, destination, result: Err(failure()) },
        CodeCommand::Check { owner, at, .. } => CodeUpdate::Checked { owner, at, result: Err(failure()) },
        CodeCommand::Watch { owner, files, .. } => CodeUpdate::Watched { owner, files, result: Err(failure()) },
    };
    updates.send(Update::Code(update));
}

#[cfg(test)]
#[path = "code_link_tests.rs"]
mod tests;
