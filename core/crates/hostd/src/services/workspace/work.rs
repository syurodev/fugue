//! Where the file system work of workspaces runs: blocking threads, never the storage thread. A
//! thread that waits for a file system that does not answer cannot be stopped, so their number is
//! bounded, one workspace may hold only a few of them, and a caller stops waiting after a while.
//! The work goes on without it, and publishes what it changed.
//!
//! Callers: the modules of this service.

use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_rpc::{RpcError, RpcResult};
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;
use fugue_workspace::{Records, Workspace};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use super::errors::said;
use super::lock;
use crate::services::dedup::{Dedup, Fingerprint};

/// Blocking threads of all workspaces together.
const THREADS: usize = 32;
/// File calls of one workspace that run at once.
const FILE_CALLS: usize = 4;
/// How long a step on the storage thread waits to be started.
const STORE_WAIT: Duration = Duration::from_secs(30);

/// What a piece of work does to its workspace, which says what it may run beside.
#[derive(Clone, Copy)]
pub(super) enum Lane {
    /// Loads or changes it: alone.
    Change,
    /// Reads its files.
    Files,
    /// Searches its file list.
    Search,
    /// Looks at its open files.
    Look,
    /// Looks for a file a transcript names: a lane of its own, so that Quick open never waits behind it.
    Named,
}

struct Gate {
    lanes: [Arc<Semaphore>; 5],
}

impl Default for Gate {
    fn default() -> Self {
        Self { lanes: [1, FILE_CALLS, 1, 1, 1].map(|at_once| Arc::new(Semaphore::new(at_once))) }
    }
}

/// The right of one thread to work, given back when it is dropped, which the thread does.
pub(super) struct Held(#[allow(dead_code)] Box<dyn Any + Send>);

pub(super) struct Work {
    all: Arc<Semaphore>,
    /// One permit for each thread that may be writing a workspace, for [`Work::drain`].
    changes: Arc<Semaphore>,
    /// The gates that are in use, by workspace ID.
    gates: Mutex<HashMap<String, Weak<Gate>>>,
}

fn lost() -> RpcError {
    said(Code::Internal, "workspace operation failed")
}

pub(crate) const SILENT: &str = "the files of the workspace did not answer in time";

/// What a caller that stopped waiting is told. The work may still be done.
pub(super) fn too_long() -> RpcError {
    said(Code::DeadlineExceeded, SILENT)
}

impl Work {
    pub(super) fn new() -> Self {
        let [all, changes] = [THREADS, THREADS].map(|at_once| Arc::new(Semaphore::new(at_once)));
        Self { all, changes, gates: Mutex::new(HashMap::new()) }
    }

    /// Waits up to `deadline` for the changes that run, and lets no other start: a change that
    /// lost the database between its files and its record would leave a workspace unusable.
    /// Returns whether they all ended.
    pub(super) async fn drain(&self, deadline: Duration) -> bool {
        let every = u32::try_from(THREADS).unwrap_or(u32::MAX);
        let ended = tokio::time::timeout(deadline, self.changes.acquire_many(every)).await.is_ok_and(|held| held.is_ok());
        self.changes.close();
        ended
    }

    fn gate(&self, id: &str) -> Arc<Gate> {
        let mut gates = lock(&self.gates);
        if let Some(gate) = gates.get(id).and_then(Weak::upgrade) {
            return gate;
        }
        // IDs come from callers: what nobody holds is not kept.
        gates.retain(|_, gate| gate.strong_count() > 0);
        let gate = Arc::new(Gate::default());
        gates.insert(id.to_owned(), Arc::downgrade(&gate));
        gate
    }

    /// Waits for the workspace first and then for a thread, so that who waits for a workspace
    /// that hangs holds no thread.
    pub(super) async fn hold(&self, id: &str, lane: Lane) -> Option<Held> {
        let gate = self.gate(id);
        let turn = Arc::clone(&gate.lanes[lane as usize]).acquire_owned().await.ok()?;
        let thread = Arc::clone(&self.all).acquire_owned().await.ok()?;
        let change = match lane {
            Lane::Change => Some(Arc::clone(&self.changes).acquire_owned().await.ok()?),
            _ => None,
        };
        Some(Held(Box::new((gate, turn, thread, change))))
    }

    /// The change lane of a workspace nobody was told of yet, for the thread that makes it, which
    /// counts as one that changes already. `None` if the ID is not new after all.
    pub(super) fn claim(&self, id: &str) -> Option<Held> {
        let gate = self.gate(id);
        let turn = Arc::clone(&gate.lanes[Lane::Change as usize]).try_acquire_owned().ok()?;
        Some(Held(Box::new((gate, turn))))
    }

    /// [`Work::hold`] that does not wait, for the lanes that write nothing.
    pub(super) fn try_hold(&self, id: &str, lane: Lane) -> Option<Held> {
        let gate = self.gate(id);
        let turn = Arc::clone(&gate.lanes[lane as usize]).try_acquire_owned().ok()?;
        let thread = Arc::clone(&self.all).try_acquire_owned().ok()?;
        Some(Held(Box::new((gate, turn, thread))))
    }

    /// [`Work::try_run`] whose caller is told `deadline_exceeded` after `wait`.
    pub(super) async fn run<T: Send + 'static>(
        &self,
        id: &str,
        lane: Lane,
        wait: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> RpcResult<T> {
        self.try_run(id, lane, wait, work).await?.ok_or_else(too_long)
    }

    /// Runs `work` for the workspace `id` on a blocking thread, to its end even if the caller
    /// goes away. The caller stops waiting after `wait`, and gets `None`.
    pub(super) async fn try_run<T: Send + 'static>(
        &self,
        id: &str,
        lane: Lane,
        wait: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> RpcResult<Option<T>> {
        let ran = async {
            let held = self.hold(id, lane).await.ok_or_else(lost)?;
            tokio::task::spawn_blocking(move || {
                let _held = held;
                work()
            })
            .await
            .map_err(|_| lost())
        };
        tokio::time::timeout(wait, ran).await.ok().transpose()
    }
}

/// The workspaces table as a blocking thread reaches it: one short step on the storage thread at
/// a time. It waits for a place in the queue, for a bounded time.
pub(super) struct Table {
    store: Arc<Store>,
    runtime: Handle,
    /// [`STORE_WAIT`]; shorter in a test.
    wait: Duration,
    /// The change the call stored and its configuration, for [`Table::take_stored`].
    stored: Mutex<Option<(Workspace, Vec<u8>)>>,
}

impl Table {
    /// Called in the async runtime.
    pub(super) fn new(store: &Arc<Store>) -> Self {
        Self { store: Arc::clone(store), runtime: Handle::current(), wait: STORE_WAIT, stored: Mutex::new(None) }
    }

    /// The workspace as a change of this call stored it, with its `fugue.toml`.
    pub(super) fn take_stored(&self) -> Option<(Workspace, Vec<u8>)> {
        lock(&self.stored).take()
    }
}

impl Records for Table {
    fn stored(&self, workspace: &Workspace, config: &[u8]) {
        *lock(&self.stored) = Some((workspace.clone(), config.to_vec()));
    }

    fn run<T: Send + 'static>(
        &self,
        step: impl FnOnce(&Connection) -> fugue_workspace::Result<T> + Send + 'static,
    ) -> fugue_workspace::Result<T> {
        // Taken by whichever comes first: the step starting, or the caller giving up.
        let claimed = Arc::new(AtomicBool::new(false));
        let taken = Arc::clone(&claimed);
        let ran = self.runtime.block_on(async {
            let mut call = std::pin::pin!(self.store.call(move |db| {
                if taken.swap(true, Ordering::AcqRel) {
                    return Err(Error::new(Code::DeadlineExceeded, "the store did not start the call in time"));
                }
                Ok(step(db))
            }));
            match tokio::time::timeout(self.wait, &mut call).await {
                Ok(done) => Some(done),
                Err(_) if !claimed.swap(true, Ordering::AcqRel) => None,
                Err(_) => Some(call.await),
            }
        });
        ran.and_then(Result::ok).unwrap_or_else(|| Err(fugue_workspace::Error::unreached()))
    }
}

/// Commands that carry a `command_id`: each runs once, and a retry answers as the first did.
pub(super) struct Commands<V> {
    done: Mutex<Dedup<V>>,
    running: Mutex<HashMap<String, Fingerprint>>,
}

pub(super) enum Begun<'a, V> {
    /// It ran before and answered this.
    Done(V),
    Run(Running<'a, V>),
}

/// A command that runs. Dropped without [`Running::done`], it did not.
pub(super) struct Running<'a, V> {
    commands: &'a Commands<V>,
    id: String,
    request: Fingerprint,
}

impl<V: Clone> Commands<V> {
    pub(super) fn new(cap: usize) -> Self {
        Self { done: Mutex::new(Dedup::new(cap)), running: Mutex::new(HashMap::new()) }
    }

    /// Called in the change lane of the workspace the request names, so that a retry waits for
    /// the first attempt. The same ID for another request is refused, also while the first runs.
    pub(super) fn begin(&self, id: &str, request: Fingerprint) -> Result<Begun<'_, V>, Error> {
        let mut running = lock(&self.running);
        if let Some(value) = lock(&self.done).replay(id, &request)? {
            return Ok(Begun::Done(value));
        }
        if running.get(id).is_some_and(|other| *other != request) {
            return Err(Error::new(Code::InvalidArgument, "command_id was already used for a different command"));
        }
        running.insert(id.to_owned(), request);
        Ok(Begun::Run(Running { commands: self, id: id.to_owned(), request }))
    }
}

impl<V: Clone> Running<'_, V> {
    pub(super) fn done(self, value: V) {
        lock(&self.commands.done).save(&self.id, self.request, value);
    }
}

impl<V> Drop for Running<'_, V> {
    fn drop(&mut self) {
        lock(&self.commands.running).remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::DirBuilderExt;

    use fugue_platform::clock::SystemClock;
    use fugue_platform::ids::{OsRandom, UuidV7};

    use super::*;
    use crate::services::dedup::fingerprint;

    #[tokio::test]
    async fn a_step_whose_caller_gave_up_never_runs() {
        let dir = std::env::temp_dir().join(format!("fugue-hostd-ws-step-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
        let store = Arc::new(Store::open(&dir, &SystemClock, &ids).unwrap());
        // The storage thread is busy until released.
        let (release, released) = std::sync::mpsc::channel::<()>();
        let mut holder = Box::pin(store.call(move |_| {
            let _released = released.recv();
            Ok(())
        }));
        assert!(futures::poll!(&mut holder).is_pending());

        // No time at all: the step has not started when the caller looks.
        let table = Table { wait: Duration::ZERO, ..Table::new(&store) };
        let ran = Arc::new(AtomicBool::new(false));
        let told = Arc::clone(&ran);
        let step = move |_: &Connection| {
            told.store(true, Ordering::Release);
            Ok(())
        };
        assert!(tokio::task::spawn_blocking(move || table.run(step)).await.unwrap().is_err());

        drop(release);
        holder.await.unwrap();
        // The thread is past the step that was given up.
        store.call(|_| Ok(())).await.unwrap();
        assert!(!ran.load(Ordering::Acquire));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_runs_once_and_its_id_serves_one_request() {
        let commands = Commands::new(2);
        let (one, other) = (fingerprint(&[b"1"]), fingerprint(&[b"2"]));
        let Ok(Begun::Run(running)) = commands.begin("c", one) else {
            panic!("a new command runs");
        };
        assert!(commands.begin("c", other).is_err(), "the ID is taken while it runs");
        running.done(7);
        assert!(matches!(commands.begin("c", one), Ok(Begun::Done(7))));
        assert!(commands.begin("c", other).is_err());
        // One that failed leaves its ID free.
        drop(commands.begin("d", one));
        assert!(matches!(commands.begin("d", other), Ok(Begun::Run(_))));
    }
}
