//! The pull requests of a vendor session (FUG-685): those it created, on its row and its card.
//!
//! - `link` takes what a session ran from the transcript as it is committed, and once for every
//!   session stored before. Both run beside the storing path, on their own tasks.
//! - `read` asks `gh` when a card is opened or a request is first linked, with the TTLs of the
//!   work items. There is no timer: a host nobody looks at starts no `gh`.
//!
//! The store keeps repository, number, state and counts; a title is held in memory only. Who may
//! call is decided in `rpc`.
//!
//! Callers: `mod` and `rpc` of the work items.

mod link;
mod read;

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::pulls::v1 as pb;
use fugue_proto::generated::fugue::vendors::v1::SessionPullState;
use fugue_rpc::RpcResult;
use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vault::{State, Vault};
use fugue_vendorstore::VendorStore;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::created::{tail, INPUT_BYTES, TOOLS};
use super::gh::Gh;
use super::pr::Reader;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;
use crate::services::vendor::{released_through, VendorSessions};
use crate::services::workspace::WorkspaceHost;
use crate::services::Core;

/// The calls that wait to be looked at: each holds at most its command and the end of its output.
const QUEUED_CALLS: usize = 64;
/// The sessions that wait for `gh`.
const QUEUED_READS: usize = 64;
const MAX_SESSION_ID_BYTES: usize = 128;

/// A finished shell call that may have created a request.
struct Call {
    session: String,
    tool: String,
    input: String,
    output: String,
}

struct Shared {
    transcripts: Arc<Transcripts>,
    vault: Vault,
    workspaces: Arc<WorkspaceHost>,
    vendors: Arc<VendorSessions>,
    logger: Arc<HostLogger>,
    gh: Arc<Gh>,
    clock: Arc<dyn Clock>,
    /// How long one read of a session goes on starting `gh`.
    budget: Duration,
    cache: Mutex<read::Cache>,
    reads: Mutex<Option<mpsc::Sender<String>>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn records(&self) -> &VendorStore {
        self.transcripts.records()
    }

    fn warn(&self, what: &str, code: Code) {
        self.logger.log(LogLevel::Warn, &format!("session pull requests: {what}: {code}"));
    }
}

pub(super) struct SessionPulls {
    shared: Arc<Shared>,
    calls: Mutex<Option<mpsc::Sender<Call>>>,
    stop: CancellationToken,
    /// Looks at the calls; ends once the queue is closed and empty.
    linker: Mutex<Option<JoinHandle<()>>>,
    /// The reads and the pass over stored sessions: both end at once on `stop`.
    others: Mutex<Vec<JoinHandle<()>>>,
    #[cfg(test)]
    taken: AtomicUsize,
    #[cfg(test)]
    looked: Arc<AtomicUsize>,
}

impl SessionPulls {
    pub(super) fn start(core: &Core, gh: Arc<Gh>, clock: Arc<dyn Clock>, budget: Duration) -> Self {
        let (reads, queued_reads) = mpsc::channel(QUEUED_READS);
        let shared = Arc::new(Shared {
            transcripts: Arc::clone(&core.transcripts),
            vault: core.vault.clone(),
            workspaces: Arc::clone(&core.workspaces),
            vendors: Arc::clone(&core.vendors),
            logger: Arc::clone(&core.logger),
            gh,
            clock,
            budget,
            cache: Mutex::default(),
            reads: Mutex::new(Some(reads)),
        });
        let (calls, mut queued) = mpsc::channel::<Call>(QUEUED_CALLS);
        #[cfg(test)]
        let looked = Arc::new(AtomicUsize::new(0));
        #[cfg(test)]
        let counted = Arc::clone(&looked);
        let linking = Arc::clone(&shared);
        let linker = tokio::spawn(async move {
            while let Some(call) = queued.recv().await {
                linking.call(call).await;
                #[cfg(test)]
                counted.fetch_add(1, Ordering::AcqRel);
            }
        });
        let stop = CancellationToken::new();
        let (reading, stopped) = (Arc::clone(&shared), stop.clone());
        let reader = tokio::spawn(async move { stopped.run_until_cancelled(reading.reads(queued_reads)).await.unwrap_or_default() });
        let (passing, stopped) = (Arc::clone(&shared), stop.clone());
        let pass = tokio::spawn(async move { stopped.run_until_cancelled(passing.pass()).await.unwrap_or_default() });
        Self {
            shared,
            calls: Mutex::new(Some(calls)),
            stop,
            linker: Mutex::new(Some(linker)),
            others: Mutex::new(vec![reader, pass]),
            #[cfg(test)]
            taken: AtomicUsize::new(0),
            #[cfg(test)]
            looked,
        }
    }

    /// Runs on the path that stores a session's events: it only copies what may hold a new
    /// request and puts it in a bounded queue.
    pub(super) fn committed(&self, session: &str, item: &Item) {
        let (Kind::ToolCall, Some(Content::ToolCall(call)), Some(Metadata::ToolCall(meta))) = (item.kind, &item.content, &item.metadata)
        else {
            return;
        };
        if session.is_empty() || meta.status != "succeeded" || !TOOLS.contains(&meta.tool_name.as_str()) {
            return;
        }
        let output = tail(&call.output);
        if call.input.len() > INPUT_BYTES || !call.input.contains("gh") || !output.contains("https://github.com/") {
            return;
        }
        let Some(calls) = held(&self.calls).clone() else { return };
        let call = Call { session: session.to_owned(), tool: meta.tool_name.clone(), input: call.input.clone(), output: output.to_owned() };
        if calls.try_send(call).is_ok() {
            #[cfg(test)]
            self.taken.fetch_add(1, Ordering::AcqRel);
        } else {
            self.shared.logger.log(LogLevel::Warn, "session pull requests: the queue is full; a call is not looked at");
        }
    }

    /// The pull requests of `session` as its card shows them, from what is held. With `refresh`,
    /// what is old is read again, and the topic says when.
    pub(super) async fn list(&self, session: &str, refresh: bool) -> RpcResult<pb::ListSessionPullsResponse> {
        let shared = &self.shared;
        if session.is_empty() || session.len() > MAX_SESSION_ID_BYTES {
            return Err(rpc_error(&Error::new(Code::InvalidArgument, "session_id is required")));
        }
        let record = shared.records().snapshot(session).await.map_err(|err| rpc_error(&err))?;
        let locked = pb::ListSessionPullsResponse { vault_locked: true, ..Default::default() };
        let before = shared.vault.snapshot();
        if before.state != State::Unlocked {
            return Ok(locked);
        }
        let pulls = shared.records().session_pulls(session).await.map_err(|err| rpc_error(&err))?;
        let mask = shared.transcripts.mask();
        let mut shown = Vec::with_capacity(pulls.len());
        for pull in &pulls {
            // A name that holds a protected value is not shown at all.
            if released_through(&shared.vault, mask.as_ref(), &pull.repo).await != pull.repo {
                continue;
            }
            let title = shared.title(&pull.repo, pull.number);
            shown.push(pb::SessionPull {
                title: released_through(&shared.vault, mask.as_ref(), &title).await,
                repo: pull.repo.clone(),
                number: u32::try_from(pull.number).unwrap_or_default(),
                state: state_wire(&pull.state).into(),
                additions: u32::try_from(pull.additions).unwrap_or_default(),
                deletions: u32::try_from(pull.deletions).unwrap_or_default(),
                ..Default::default()
            });
        }
        // A lock while this was made empties what the mask let through.
        if shared.vault.snapshot() != before {
            return Ok(locked);
        }
        if refresh && shared.gh.found() && shared.due(&record, &pulls) {
            shared.schedule(session);
        }
        let reader = if shared.gh.found() { held(&shared.cache).reader() } else { Reader::GhMissing };
        Ok(pb::ListSessionPullsResponse {
            pulls: shown,
            reader_hint: reader.hint().to_owned(),
            reading: held(&shared.cache).busy(session),
            ..Default::default()
        })
    }

    /// Takes no more calls and finishes those that wait, for at most `deadline`; a read and the
    /// pass end at once. What `gh` still runs is for [`Gh::close`].
    pub(super) async fn close(&self, deadline: Duration) {
        self.stop.cancel();
        drop(held(&self.calls).take());
        drop(held(&self.shared.reads).take());
        let linker = held(&self.linker).take();
        if let Some(mut linker) = linker {
            if tokio::time::timeout(deadline, &mut linker).await.is_err() {
                linker.abort();
                self.shared.logger.log(LogLevel::Warn, "session pull requests: the queue was not finished in time");
            }
        }
        let others: Vec<_> = held(&self.others).drain(..).collect();
        for task in others {
            if tokio::time::timeout(deadline, task).await.is_err() {
                self.shared.logger.log(LogLevel::Warn, "session pull requests: a task did not end in time");
            }
        }
    }

    /// Whether every call taken was looked at and nothing waits for `gh`.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.looked.load(Ordering::Acquire) == self.taken.load(Ordering::Acquire) && held(&self.shared.cache).idle()
    }
}

fn state_wire(state: &str) -> SessionPullState {
    match state {
        "open" => SessionPullState::SESSION_PULL_STATE_OPEN,
        "draft" => SessionPullState::SESSION_PULL_STATE_DRAFT,
        "merged" => SessionPullState::SESSION_PULL_STATE_MERGED,
        "closed" => SessionPullState::SESSION_PULL_STATE_CLOSED,
        _ => SessionPullState::SESSION_PULL_STATE_UNSPECIFIED,
    }
}
