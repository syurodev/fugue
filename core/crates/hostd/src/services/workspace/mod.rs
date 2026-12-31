//! `fugue.workspace.v1.WorkspaceService` and the `workspaces` and `workspace_files` topics, over
//! the workspace model of `fugue_workspace`: the port of the workspace half of `internal/app` and
//! `internal/hostapi`. The model authorizes nothing; who may call is decided here.
//!
//! Every call that reads or changes a workspace runs on a blocking thread, under the lock of
//! that workspace, and reaches the database one short step at a time: a file system that hangs
//! holds up its own workspace only. The thread publishes what it changed, so the events of a
//! workspace leave in the order of its changes and a caller that goes away loses none.
//!
//! Callers: `main` and `hooks`.

mod accounts;
mod config;
mod effective;
mod errors;
mod files;
mod items;
mod lifecycle;
mod line_diff;
mod links;
mod look;
mod marks;
mod named;
mod notice;
mod reader;
mod routes;
mod sessions;
mod view;
mod watch;
mod work;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::supervise::Supervisor;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, RpcResult};
use fugue_snapshot::BaselineView;
use fugue_storage::Store;
use fugue_workspace::config::PolicyDiff;
use fugue_workspace::files::FileStamp;
use fugue_workspace::{Paths, Probe, Workspace, Workspaces};
use tokio_util::sync::CancellationToken;

use self::work::{Commands, Lane, Table, Work};
use crate::events::{Event, EventHub, DEFAULT_RING_CAP};
use crate::state::{ClientKind, HostState};

#[cfg(test)]
pub(crate) use accounts::account_settings;
pub(crate) use marks::{MarkSource, Still};
pub(crate) use reader::Reader;
pub(crate) use routes::routes;
#[cfg(test)]
pub(crate) use sessions::{session_directory, session_limits};
pub(crate) use watch::clean as go_clean;
pub(crate) use work::SILENT;

const WORKSPACES: &str = "workspaces";
const WORKSPACE_FILES: &str = "workspace_files";
/// How long a call waits for the files of its workspace.
pub(crate) const WAIT: Duration = Duration::from_secs(30);
/// How long a list waits for one workspace before it gives it as it was last seen.
const LIST_WAIT: Duration = Duration::from_secs(5);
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
    /// Never read through a root: see [`fugue_workspace::Paths::keep_unread`].
    pub(crate) private_dirs: Vec<PathBuf>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    /// How long a call waits for the files of its workspace: [`WAIT`].
    pub(crate) wait: Duration,
    /// Told the workspace before its files are touched, on the thread that touches them. Tests
    /// block in it to stand for a file system that does not answer.
    pub(crate) probe: Probe,
    /// Told on the thread that made the change that the policy of a workspace changed, so that the grants of
    /// its sessions end. It must not block.
    pub(crate) policy_changed: Arc<dyn Fn(&str) + Send + Sync>,
}

/// What a file (canonical path) held when the turn of a session that last changed it started.
pub(crate) type TurnBaselines = Arc<dyn Fn(&str, &Path) -> BaselineView + Send + Sync>;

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
    patches: Commands<Option<pb::Workspace>>,
    writes: Commands<FileStamp>,
    work: Work,
    wait: Duration,
    probe: Probe,
    baselines: OnceLock<TurnBaselines>,
    marks: OnceLock<marks::MarkSource>,
    named: OnceLock<Box<dyn named::NamedRecords>>,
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
        let mut paths =
            Paths::resolve(setup.fugue_home.as_deref(), &setup.user_home, &setup.data_dir, &setup.runtime_dir).map_err(Error::from)?;
        for dir in &setup.private_dirs {
            paths.keep_unread(dir).map_err(Error::from)?;
        }
        let model = Workspaces::new(paths, &setup.user_home, setup.clock, setup.ids, setup.policy_changed);
        let model = Arc::new(model.probed_by(Arc::clone(&setup.probe)));
        let tasks = std::num::NonZeroUsize::MIN;
        let host = Arc::new(Self {
            store,
            hub,
            state,
            model,
            shown: Mutex::new(HashMap::new()),
            patches: Commands::new(PATCH_DEDUP_CAP),
            writes: Commands::new(WRITE_DEDUP_CAP),
            work: Work::new(),
            wait: setup.wait,
            probe: setup.probe,
            baselines: OnceLock::new(),
            marks: OnceLock::new(),
            named: OnceLock::new(),
            watch: watch::Watch::new(),
            supervisor: Supervisor::new(&CancellationToken::new(), tasks, report),
        });
        host.register_topics()?;
        let watched = Arc::downgrade(&host);
        host.supervisor.spawn("workspace.watch", move |stop| look::run(watched, stop))?;
        Ok(host)
    }

    /// Has `ReadTurnBaseline` answer from the turn snapshots. Without this every file answers
    /// `none`.
    pub(crate) fn serve_baselines(&self, baselines: TurnBaselines) {
        // Set once, before the routes are made.
        let _ = self.baselines.set(baselines);
    }

    /// Has `ReadLocalFile` mark changed lines. Without this it keeps no baseline to mark them by.
    pub(crate) fn serve_marks(&self, source: marks::MarkSource) {
        // Set once, before the routes are made.
        let _ = self.marks.set(source);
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
        let all = self.all().await.map_err(Error::from)?;
        view::payload(&all.iter().map(|workspace| view::Summary::of(workspace)).collect::<Vec<_>>())
    }

    /// Waits for the changes that run, then stops the watcher. Called before the store closes.
    pub(crate) async fn close(&self, deadline: Duration) -> Result<(), Error> {
        let drained = self.work.drain(deadline).await;
        self.supervisor.shutdown(deadline).await?;
        drained.then_some(()).ok_or_else(|| Error::new(Code::DeadlineExceeded, "a workspace change is still running"))
    }

    /// Stops the watcher alone, so that a test drives the looks by hand.
    #[cfg(test)]
    async fn stop_looking(&self) {
        self.supervisor.shutdown(WAIT).await.unwrap();
    }

    /// Forgets what a closed connection was shown and had open. Called after its lease is gone,
    /// and does not block.
    pub(crate) fn connection_closed(&self, conn: ConnectionId) {
        lock(&self.shown).remove(&conn.0);
        self.watch.disconnected(conn);
    }

    /// Runs `work` alone for the workspace `id` on a blocking thread, to its end even if the
    /// caller goes away. `None` when the caller stopped waiting.
    async fn try_on_workspace<T: Send + 'static>(
        self: &Arc<Self>,
        id: String,
        wait: Duration,
        work: impl FnOnce(&Self, &Table, &str) -> T + Send + 'static,
    ) -> RpcResult<Option<T>> {
        let (host, table) = (Arc::clone(self), Table::new(&self.store));
        let key = id.clone();
        self.work.try_run(&key, Lane::Change, wait, move || work(&host, &table, &id)).await
    }

    /// [`WorkspaceHost::try_on_workspace`] whose caller waits for the usual time.
    async fn on_workspace<T: Send + 'static>(
        self: &Arc<Self>,
        id: String,
        work: impl FnOnce(&Self, &Table, &str) -> T + Send + 'static,
    ) -> RpcResult<T> {
        self.try_on_workspace(id, self.wait, work).await?.ok_or_else(work::too_long)
    }

    /// The workspace `id` as it is now, `None` when its files do not answer soon.
    async fn try_load(self: &Arc<Self>, id: String) -> RpcResult<Option<fugue_workspace::Result<Workspace>>> {
        self.try_on_workspace(id, self.wait.min(LIST_WAIT), |host, table, id| {
            let workspace = host.model.get(table, id)?;
            host.watch.note(&workspace);
            Ok(workspace)
        })
        .await
    }

    /// The IDs of every workspace.
    async fn ids(&self) -> fugue_workspace::Result<Vec<String>> {
        let model = Arc::clone(&self.model);
        let unreached = |_| fugue_workspace::Error::unreached();
        self.store.call(move |db| Ok(model.ids(db))).await.map_err(unreached)?
    }

    /// Every workspace, oldest first. One whose files do not answer is given as it was last
    /// seen, or left out if it never was.
    async fn all(self: &Arc<Self>) -> fugue_workspace::Result<Vec<Arc<Workspace>>> {
        let ids = self.ids().await?;
        let loads = futures::future::join_all(ids.iter().map(|id| self.try_load(id.clone()))).await;
        let mut all = Vec::with_capacity(ids.len());
        for (id, load) in ids.iter().zip(loads) {
            match load.map_err(|_| fugue_workspace::Error::unreached())? {
                Some(Ok(workspace)) => all.push(Arc::new(workspace)),
                // Deleted since the IDs were read: whatever its files answered on the way.
                Some(Err(_)) if !self.ids().await?.contains(id) => {}
                Some(Err(err)) => return Err(err),
                None => all.extend(self.watch.seen(id)),
            }
        }
        Ok(all)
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
