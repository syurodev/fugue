//! The pull requests of a vendor session (FUG-685): those it created, on its row and its card.
//!
//! - `link` takes what a session ran from the transcript as it is committed, and once for every
//!   session stored before. Both run beside the storing path, on their own tasks.
//! - `read` asks `gh` when a client asks with `refresh` or a request is first linked, with the TTLs of the
//!   work items. There is no timer: a host nobody looks at starts no `gh`.
//!
//! The store keeps repository, number, state and counts; a title is held in memory only. Who may
//! call is decided in `rpc`.
//!
//! Callers: `mod` and `rpc` of the work items.

mod changes;
mod decide;
mod link;
mod queue;
mod read;
mod unseen;

use std::collections::HashSet;
use std::sync::atomic::AtomicI64;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::pulls::v1 as pb;
use fugue_rpc::RpcResult;
use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vault::{Snapshot, State, Vault};
use fugue_vendorstore::VendorStore;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::created::{moves_state, tail, CREATE, INPUT_BYTES, TOOLS};
use super::gh::Gh;
use super::pr::Reader;
use super::sign_in::SignIn;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;
use crate::services::vendor::{pull_state_wire, released_through, VendorSessions};
use crate::services::workspace::WorkspaceHost;
use crate::services::Core;
use queue::Queue;

/// The calls that wait to be looked at: each holds at most its command and the end of its output.
const QUEUED_CALLS: usize = 64;
/// The sessions that wait for `gh`; one is in line once, and the entry is its id.
const QUEUED_READS: usize = 256;
/// The most sessions remembered as not looked at in full.
const MISSED: usize = 1024;
const MAX_SESSION_ID_BYTES: usize = 128;
/// The most sessions remembered as answered with a hint of how to sign in.
const HINTED: usize = 64;

/// A finished shell call that may have created a request.
struct Call {
    session: String,
    item: String,
    tool: String,
    input: String,
    output: String,
}

/// The sessions of which a call was not looked at: the pass takes them up at the next unlock.
#[derive(Default)]
struct Missed {
    sessions: HashSet<String>,
    /// There were more than are remembered: no session is then taken as watched.
    overflowed: bool,
}

/// What waits and what is held in memory. The vault's lock guard empties it, so it holds no
/// [`Vault`].
struct Waiting {
    calls: Queue<Call>,
    reads: Queue<String>,
    cache: Mutex<read::Cache>,
    missed: Mutex<Missed>,
    /// Calls taken into the queue and calls done with.
    #[cfg(test)]
    taken: AtomicUsize,
    #[cfg(test)]
    looked: AtomicUsize,
    /// The revision of the vault the pass is done with: what it found is in line.
    #[cfg(test)]
    passed: AtomicU64,
}

impl Waiting {
    fn new() -> Self {
        Self {
            calls: Queue::new(QUEUED_CALLS),
            reads: Queue::new(QUEUED_READS),
            cache: Mutex::default(),
            missed: Mutex::default(),
            #[cfg(test)]
            taken: AtomicUsize::new(0),
            #[cfg(test)]
            looked: AtomicUsize::new(0),
            #[cfg(test)]
            passed: AtomicU64::new(u64::MAX),
        }
    }

    fn miss(&self, session: &str) {
        let mut missed = held(&self.missed);
        if missed.sessions.len() < MISSED {
            missed.sessions.insert(session.to_owned());
        } else {
            missed.overflowed |= !missed.sessions.contains(session);
        }
    }

    /// Drops every queued call, its command and output with it, what waits for `gh`, and the
    /// titles.
    fn wipe(&self) {
        for call in self.calls.clear() {
            self.miss(&call.session);
            #[cfg(test)]
            self.looked.fetch_add(1, Ordering::AcqRel);
        }
        let reads = self.reads.clear();
        held(&self.cache).wipe(&reads);
    }
}

struct Shared {
    transcripts: Arc<Transcripts>,
    vault: Vault,
    workspaces: Arc<WorkspaceHost>,
    vendors: Arc<VendorSessions>,
    logger: Arc<HostLogger>,
    gh: Arc<Gh>,
    signins: Arc<SignIn>,
    clock: Arc<dyn Clock>,
    /// How long one read of a session goes on starting `gh`.
    budget: Duration,
    waiting: Arc<Waiting>,
    /// The newest session there was at the start: those after it are watched as they run.
    horizon: AtomicI64,
    /// The sessions whose card was told how to sign in: they hear when that changes.
    hinted: Arc<Mutex<HashSet<String>>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn records(&self) -> &VendorStore {
        self.transcripts.records()
    }

    /// Whether the vault stayed unlocked since `under` was taken: what was read, masked or asked
    /// before a lock is not used after it.
    fn open(&self, under: &Snapshot) -> bool {
        under.state == State::Unlocked && self.vault.snapshot() == *under
    }

    /// Who reads with `gh`, for the card of `session`.
    fn reader_for(&self, session: &str) -> Reader {
        // Held while it is read, so that a change after it finds the session.
        let mut hinted = held(&self.hinted);
        let reader = self.signins.reader();
        if reader != Reader::Ok {
            if hinted.len() >= HINTED {
                hinted.clear();
            }
            hinted.insert(session.to_owned());
        }
        reader
    }

    fn warn(&self, what: &str, code: Code) {
        self.logger.log(LogLevel::Warn, &format!("session pull requests: {what}: {code}"));
    }
}

pub(super) struct SessionPulls {
    shared: Arc<Shared>,
    stop: CancellationToken,
    /// Looks at the calls; ends once the queue is closed and empty.
    linker: Mutex<Option<JoinHandle<()>>>,
    /// The reads and the pass over stored sessions: both end at once on `stop`.
    others: Mutex<Vec<JoinHandle<()>>>,
}

impl SessionPulls {
    pub(super) fn start(core: &Core, gh: Arc<Gh>, signins: Arc<SignIn>, clock: Arc<dyn Clock>, budget: Duration) -> Self {
        let waiting = Arc::new(Waiting::new());
        let guarded = Arc::clone(&waiting);
        core.vault.register_lock_guard(move |snapshot| {
            if snapshot.state != State::Unlocked {
                guarded.wipe();
            }
        });
        let hinted = Arc::new(Mutex::new(HashSet::new()));
        let (told, vendors) = (Arc::clone(&hinted), Arc::clone(&core.vendors));
        let runner = Arc::clone(&gh);
        signins.on_change(move || {
            runner.forget_unseen();
            let sessions = std::mem::take(&mut *held(&told));
            sessions.iter().for_each(|session: &String| vendors.pulls_changed(session));
        });
        let shared = Arc::new(Shared {
            transcripts: Arc::clone(&core.transcripts),
            vault: core.vault.clone(),
            workspaces: Arc::clone(&core.workspaces),
            vendors: Arc::clone(&core.vendors),
            logger: Arc::clone(&core.logger),
            gh,
            signins,
            clock,
            budget,
            waiting,
            horizon: AtomicI64::new(i64::MAX),
            hinted,
        });
        let linking = Arc::clone(&shared);
        let linker = tokio::spawn(async move {
            while let Some(call) = linking.waiting.calls.pop().await {
                linking.call(call).await;
                #[cfg(test)]
                linking.waiting.looked.fetch_add(1, Ordering::AcqRel);
            }
        });
        let stop = CancellationToken::new();
        let (reading, stopped) = (Arc::clone(&shared), stop.clone());
        let reader = tokio::spawn(async move { stopped.run_until_cancelled(reading.reads()).await.unwrap_or_default() });
        let (passing, stopped) = (Arc::clone(&shared), stop.clone());
        let pass = tokio::spawn(async move { stopped.run_until_cancelled(passing.pass()).await.unwrap_or_default() });
        Self { shared, stop, linker: Mutex::new(Some(linker)), others: Mutex::new(vec![reader, pass]) }
    }

    /// Runs on the path that stores a session's events: it only copies what may hold a new
    /// request and puts it in a bounded queue.
    pub(super) fn committed(&self, session: &str, item: &Item) {
        if !session.is_empty() && moves_state(item) {
            self.shared.changed(session);
        }
        let (Kind::ToolCall, Some(Content::ToolCall(call)), Some(Metadata::ToolCall(meta))) = (item.kind, &item.content, &item.metadata)
        else {
            return;
        };
        if session.is_empty() || meta.status != "succeeded" || !TOOLS.contains(&meta.tool_name.as_str()) {
            return;
        }
        let output = tail(&call.output);
        // The input is JSON as the vendor wrote it: any character of the words may be a `\u` escape.
        let may_create = call.input.contains(CREATE) || call.input.contains("\\u");
        if call.input.len() > INPUT_BYTES || !may_create || !output.contains("https://github.com/") {
            return;
        }
        let shared = &self.shared;
        let under = shared.vault.snapshot();
        if under.state != State::Unlocked {
            return shared.waiting.miss(session);
        }
        let call = Call {
            session: session.to_owned(),
            item: item.id.clone(),
            tool: meta.tool_name.clone(),
            input: call.input.clone(),
            output: output.to_owned(),
        };
        #[cfg(test)]
        shared.waiting.taken.fetch_add(1, Ordering::AcqRel);
        if let Err(call) = shared.waiting.calls.push(call) {
            shared.logger.log(LogLevel::Warn, "session pull requests: the queue is full; a call is looked at after the next unlock");
            shared.waiting.miss(&call.session);
            #[cfg(test)]
            shared.waiting.looked.fetch_add(1, Ordering::AcqRel);
        }
        // A lock between the look at the vault and the push emptied the queue before it.
        if !shared.open(&under) {
            shared.waiting.wipe();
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
                state: pull_state_wire(&pull.state).into(),
                additions: u32::try_from(pull.additions).unwrap_or_default(),
                deletions: u32::try_from(pull.deletions).unwrap_or_default(),
                ..Default::default()
            });
        }
        let noted = match refresh && shared.gh.found() {
            true => Some(shared.records().candidates(session).await.map_err(|err| rpc_error(&err))?),
            false => None,
        };
        // Looked at after the last wait: a lock while this was made empties what the mask let through.
        if !shared.open(&before) {
            return Ok(locked);
        }
        if noted.is_some_and(|noted| shared.due(&record, &pulls, &noted)) {
            shared.schedule(session, true);
        }
        let reader = if shared.gh.found() { shared.reader_for(session) } else { Reader::GhMissing };
        let hidden = u32::try_from(pulls.len() - shown.len()).unwrap_or_default();
        let hint = match reader.hint() {
            "" if shared.unseen(session) => shared.gh.unseen_hint(),
            hint => hint.to_owned(),
        };
        Ok(pb::ListSessionPullsResponse { pulls: shown, reader_hint: hint, hidden, ..Default::default() })
    }

    /// Takes no more calls and finishes those that wait, for at most `deadline`; a read and the
    /// pass end at once. What `gh` still runs is for [`Gh::close`].
    pub(super) async fn close(&self, deadline: Duration) {
        self.stop.cancel();
        self.shared.waiting.calls.close();
        let linker = held(&self.linker).take();
        let mut finished = false;
        if let Some(mut linker) = linker {
            if tokio::time::timeout(deadline, &mut linker).await.is_err() {
                linker.abort();
                // Ended before the marks are deleted: the call in its hands is then missed.
                drop(linker.await);
                self.shared.logger.log(LogLevel::Warn, "session pull requests: the queue was not finished in time");
                self.shared.waiting.wipe();
            } else {
                finished = true;
            }
        }
        let others: Vec<_> = held(&self.others).drain(..).collect();
        for task in others {
            if tokio::time::timeout(deadline, task).await.is_err() {
                self.shared.logger.log(LogLevel::Warn, "session pull requests: a task did not end in time");
            }
        }
        // After the pass ended, which puts back what it had not read.
        if finished {
            // What ran since the start was watched, so the next start does not read it again.
            self.shared.mark_watched().await;
        }
        self.shared.unmark_missed().await;
    }

    /// Whether every call taken was looked at.
    #[cfg(test)]
    pub(super) fn noted_all(&self) -> bool {
        let waiting = &self.shared.waiting;
        waiting.looked.load(Ordering::Acquire) == waiting.taken.load(Ordering::Acquire)
    }

    /// Whether every call taken was looked at, the pass is done with this unlock and nothing
    /// waits for `gh`. Without the pass, its asks fall into what the test does next (FUG-730).
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        let waiting = &self.shared.waiting;
        let now = self.shared.vault.snapshot();
        let passed = now.state != State::Unlocked || waiting.passed.load(Ordering::Acquire) == now.revision;
        passed && waiting.looked.load(Ordering::Acquire) == waiting.taken.load(Ordering::Acquire) && held(&waiting.cache).idle()
    }
}
