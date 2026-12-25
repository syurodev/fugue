//! `fugue.workspace.v1.WorkspaceService` and the `workspaces` and `workspace_files` topics, over
//! the workspace model of `fugue_workspace`: the port of the workspace half of `internal/app` and
//! `internal/hostapi`. The model authorizes nothing; who may call is decided here.
//!
//! A lifecycle call is one job on the storage thread: it reads, changes and publishes there, so
//! the events leave in the order of the changes and a caller that goes away loses none. File
//! calls run on blocking threads, a bounded number at a time.
//!
//! Callers: `main` and `hooks`.

mod config;
mod effective;
mod errors;
mod files;
mod lifecycle;
mod routes;
mod view;
mod watch;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::supervise::Supervisor;
use fugue_rpc::{CallContext, ConnectionId, RpcResult};
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;
use fugue_workspace::config::PolicyDiff;
use fugue_workspace::files::FileStamp;
use fugue_workspace::{Paths, Workspace, Workspaces};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::dedup::Dedup;
use crate::events::{Event, EventHub, DEFAULT_RING_CAP};
use crate::state::{ClientKind, HostState};

pub(crate) use routes::routes;

const WORKSPACES: &str = "workspaces";
const WORKSPACE_FILES: &str = "workspace_files";
/// Blocking file calls that run at once.
const FILE_CALLS: usize = 8;
const PATCH_DEDUP_CAP: usize = 128;
const WRITE_DEDUP_CAP: usize = 128;
/// Shown changes remembered for one connection.
const SHOWN_CAP: usize = 16;

/// Where the workspaces live and what they are made with.
pub(crate) struct Setup {
    /// The value of `SYNX_FUGUE_HOME`, if set.
    pub(crate) fugue_home: Option<String>,
    pub(crate) user_home: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) runtime_dir: PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    /// Told on the storage thread that the policy of a workspace changed, so that the grants of
    /// its sessions end. It must not block.
    pub(crate) policy_changed: Arc<dyn Fn(&str) + Send + Sync>,
}

/// The changes a connection was sent, with the hash of the configuration they are of.
struct Shown {
    hash: String,
    diff: Vec<PolicyDiff>,
}

pub(crate) struct WorkspaceHost {
    store: Arc<Store>,
    hub: Arc<EventHub>,
    state: Arc<HostState>,
    model: Arc<Workspaces>,
    shown: Mutex<HashMap<u64, BTreeMap<String, Shown>>>,
    /// Locked only on the storage thread.
    patches: Mutex<Dedup<Workspace>>,
    /// Held from the lookup to the save of one write, on a blocking thread.
    writes: Arc<tokio::sync::Mutex<Dedup<FileStamp>>>,
    busy: Arc<Semaphore>,
    watch: watch::Watch,
    supervisor: Supervisor,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WorkspaceHost {
    /// Resolves the directories, registers the topics and starts the watcher of the open files,
    /// which waits until a file is open. Called once, at start.
    pub(crate) fn open(
        setup: Setup,
        store: Arc<Store>,
        hub: Arc<EventHub>,
        state: Arc<HostState>,
        report: impl Fn(&'static str, &Error) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, Error> {
        let paths =
            Paths::resolve(setup.fugue_home.as_deref(), &setup.user_home, &setup.data_dir, &setup.runtime_dir).map_err(Error::from)?;
        let model = Arc::new(Workspaces::new(paths, &setup.user_home, setup.clock, setup.ids, setup.policy_changed));
        let tasks = std::num::NonZeroUsize::MIN;
        let host = Arc::new(Self {
            store,
            hub,
            state,
            model,
            shown: Mutex::new(HashMap::new()),
            patches: Mutex::new(Dedup::new(PATCH_DEDUP_CAP)),
            writes: Arc::new(tokio::sync::Mutex::new(Dedup::new(WRITE_DEDUP_CAP))),
            busy: Arc::new(Semaphore::new(FILE_CALLS)),
            watch: watch::Watch::new(),
            supervisor: Supervisor::new(&CancellationToken::new(), tasks, report),
        });
        host.register_topics()?;
        let watched = Arc::downgrade(&host);
        host.supervisor.spawn("workspace.watch", move |stop| watch::run(watched, stop))?;
        Ok(host)
    }

    fn register_topics(self: &Arc<Self>) -> Result<(), Error> {
        // Weak: the host holds the hub.
        let host: Weak<Self> = Arc::downgrade(self);
        self.hub.register_ephemeral_async(WORKSPACES, DEFAULT_RING_CAP, move || {
            let host = host.upgrade();
            Box::pin(async move {
                let host = host.ok_or_else(|| Error::new(Code::Unavailable, "the host is shutting down"))?;
                host.summaries().await
            })
        })?;
        self.hub.register_app_only(WORKSPACE_FILES, DEFAULT_RING_CAP, || Ok(b"{}".to_vec()))
    }

    /// The snapshot of the `workspaces` topic.
    async fn summaries(self: &Arc<Self>) -> Result<Vec<u8>, Error> {
        let host = Arc::clone(self);
        self.store
            .call(move |db| {
                let all = host.model.list(db)?;
                view::payload(&all.iter().map(view::Summary::of).collect::<Vec<_>>())
            })
            .await
    }

    /// Stops the watcher and waits for it.
    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.supervisor.shutdown(deadline).await
    }

    /// Forgets what a closed connection was shown and had open. Called after its lease is gone,
    /// and does not block.
    pub(crate) fn connection_closed(&self, conn: ConnectionId) {
        lock(&self.shown).remove(&conn.0);
        self.watch.disconnected(conn);
    }

    /// Runs `work` on the storage thread, to its end even if the caller goes away.
    async fn on_store<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self, &Connection) -> RpcResult<T> + Send + 'static,
    ) -> RpcResult<T> {
        let host = Arc::clone(self);
        self.store.call(move |db| Ok(work(&host, db))).await.map_err(|err| crate::errors::rpc_error(&err))?
    }

    /// Runs `work` on a blocking thread, to its end even if the caller goes away.
    async fn blocking<T: Send + 'static>(self: &Arc<Self>, work: impl FnOnce(&Self) -> T + Send + 'static) -> RpcResult<T> {
        let lost = || crate::errors::rpc_error(&Error::new(Code::Internal, "workspace operation failed"));
        // Moved into the thread: a caller that goes away does not free it early.
        let permit = Arc::clone(&self.busy).acquire_owned().await.map_err(|_| lost())?;
        let host = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work(&host)
        })
        .await
        .map_err(|_| lost())
    }

    fn publish(&self, kind: &'static str, workspace: &Workspace) {
        if let Ok(payload) = view::payload(&view::Summary::of(workspace)) {
            // Only fails for an unregistered topic.
            let _unregistered = self.hub.publish(WORKSPACES, Event::new(kind, payload));
        }
    }

    /// Remembers what `conn` is about to be sent: a confirmation may only accept that.
    fn show(&self, conn: ConnectionId, workspace: &Workspace) {
        let mut shown = lock(&self.shown);
        // Under the lock: a connection closed before this is not remembered, and one closed after
        // it is forgotten.
        if self.state.require_leased(conn).is_err() {
            return;
        }
        let seen = shown.entry(conn.0).or_default();
        seen.remove(&workspace.id);
        if workspace.pending_confirmation {
            if seen.len() >= SHOWN_CAP {
                seen.pop_first();
            }
            seen.insert(workspace.id.clone(), Shown { hash: workspace.config_hash.clone(), diff: workspace.policy_diff.clone() });
        }
    }

    /// The changes `conn` was shown of the configuration `hash`, none if it was shown none.
    fn shown(&self, conn: ConnectionId, id: &str, hash: &str) -> Vec<PolicyDiff> {
        lock(&self.shown)
            .get(&conn.0)
            .and_then(|seen| seen.get(id))
            .filter(|shown| shown.hash == hash)
            .map(|shown| shown.diff.clone())
            .unwrap_or_default()
    }
}

/// Who calls, and on which connection.
#[derive(Clone, Copy)]
struct Caller {
    conn: ConnectionId,
    kind: ClientKind,
}

impl Caller {
    fn of(state: &HostState, ctx: CallContext) -> RpcResult<Self> {
        let conn = ctx.conn_id().ok_or_else(|| errors::said(Code::Internal, "the connection state is missing"))?;
        Ok(Self { conn, kind: state.require_leased(conn)? })
    }

    /// Refuses with `message` every client but the app.
    fn app(self, message: &'static str) -> RpcResult<()> {
        match self.kind {
            ClientKind::App => Ok(()),
            _ => Err(errors::said(Code::PermissionDenied, message)),
        }
    }
}

#[cfg(test)]
mod tests;
