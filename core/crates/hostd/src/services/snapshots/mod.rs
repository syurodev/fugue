//! The turn snapshots of the host (FUG-622): one engine of `fugue-snapshot` over
//! `<data>/snapshots`, the port the session runtime takes them through (`port.rs`), what
//! `ReadTurnBaseline` answers, and the clean-up. The engine decides what is recorded and bounds
//! every step; this module only says where, when and what is never read.

mod credentials;
mod host;
mod port;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::supervise::{Supervisor, Task};
use fugue_snapshot::{locate, BaselineView, Config, HostEnv, Limits, LocateOptions, MaintenanceReport, Store, Turns};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::state::HostState;

pub(crate) use host::for_host;

/// The bound of one step around a turn. Below the session runtime's own cap of 10 s, so that a
/// slow directory is left out of a turn that keeps the others, and the turn does not lose all.
const TURN_CAP: Duration = Duration::from_secs(8);
/// The first clean-up waits, so that it does not compete with the sessions that start with the host.
const FIRST_CLEAN_UP: Duration = Duration::from_secs(60);
const CLEAN_UP_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// The tasks at once: the clean-up and the priming of the sessions that start. The engine bounds
/// how many of them work.
const TASKS: usize = 64;

/// What the service is built from.
pub(crate) struct Setup {
    pub(crate) data_dir: PathBuf,
    /// Directories of the host that no snapshot reads, next to the data directory.
    pub(crate) private_dirs: Vec<PathBuf>,
    pub(crate) env: HostEnv,
    /// The environment of the host, for where programs keep their credentials.
    pub(crate) vars: Vec<(OsString, OsString)>,
    /// [`TURN_CAP`], shorter in a test.
    pub(crate) turn_cap: Duration,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
    pub(crate) logger: Arc<HostLogger>,
    /// Told what a forced exit of the host must still end.
    pub(crate) state: Arc<HostState>,
}

pub(crate) struct Snapshots {
    turns: Arc<Turns>,
    logger: Arc<HostLogger>,
    /// The priming of each session's directory.
    warming: Mutex<HashMap<String, Task>>,
    turn_cap: Duration,
    supervisor: Supervisor,
    /// See [`AtWork`].
    at_work: watch::Sender<usize>,
}

/// One piece of work a stop would cut: the end snapshot of a turn, or a clean-up. The idle stop
/// waits until none is counted.
struct AtWork(watch::Sender<usize>);

impl AtWork {
    fn begin(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count.clone())
    }
}

/// Also when the work is given up: its future is then dropped.
impl Drop for AtWork {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

impl Snapshots {
    /// Locates git and starts the clean-up. A host without a usable git serves every turn
    /// without its changes, which the log says once.
    pub(crate) async fn open(setup: Setup) -> Result<Arc<Self>, Error> {
        let git = locate(&LocateOptions::default(), &setup.env).await;
        if git.path.is_none() {
            setup.logger.log(LogLevel::Warn, &format!("turn snapshots are off: {}", git.reason));
        }
        let mut protected = setup.private_dirs;
        protected.push(setup.data_dir.clone());
        let (home, vars) = (setup.env.home.clone(), setup.vars);
        let credentials = tokio::task::spawn_blocking(move || credentials::places(home.as_deref(), &vars));
        protected.extend(credentials.await.map_err(|_| Error::new(Code::Internal, "snapshot: the list of credentials was not made"))?);
        let turn_cap = setup.turn_cap;
        let limits = Limits { turn_cap, ..Limits::default() };
        let config = Config { dir: setup.data_dir.join("snapshots"), git, env: setup.env, limits, protected };
        let turns = Arc::new(Turns::new(Store::new(config), setup.ids, setup.clock));
        // Git runs in process groups of its own, which a forced exit would leave behind.
        let ending = Arc::clone(&turns);
        setup.state.on_forced_exit(move || ending.end_commands());
        let logger = setup.logger;
        let reports = Arc::clone(&logger);
        let report = move |task: &'static str, err: &Error| reports.log(LogLevel::Warn, &format!("{task}: {err}"));
        let tasks = NonZeroUsize::new(TASKS).unwrap_or(NonZeroUsize::MIN);
        let supervisor = Supervisor::new(&CancellationToken::new(), tasks, report);
        let at_work = watch::Sender::new(0);
        let (cleaned, log, counted) = (Arc::clone(&turns), Arc::clone(&logger), at_work.clone());
        supervisor.spawn("snapshots.clean-up", move |stop| clean_up(cleaned, log, counted, stop))?;
        Ok(Arc::new(Self { turns, logger, warming: Mutex::default(), turn_cap, supervisor, at_work }))
    }

    /// What the file at `path` (canonical, absolute) held when the turn of this session that
    /// last changed it started. A lookup in memory.
    pub(crate) fn baseline(&self, session: &str, path: &Path) -> BaselineView {
        self.turns.baseline(session, path)
    }

    /// The sessions that keep a baseline of the file, the latest-started turn first.
    pub(crate) fn baseline_holders(&self, path: &Path) -> Vec<String> {
        self.turns.baseline_holders(path)
    }

    /// How much work a stop would cut is under way.
    pub(crate) fn at_work(&self) -> watch::Receiver<usize> {
        self.at_work.subscribe()
    }

    /// Stops the priming and the clean-up.
    pub(crate) async fn close(&self, deadline: Duration) {
        if let Err(err) = self.supervisor.shutdown(deadline).await {
            self.logger.log(LogLevel::Warn, &format!("close the turn snapshots: {err}"));
        }
    }

    fn warming(&self) -> MutexGuard<'_, HashMap<String, Task>> {
        self.warming.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs the engine's clean-up after [`FIRST_CLEAN_UP`] and then every [`CLEAN_UP_EVERY`]. In
/// between it is one timer: an idle host does nothing for it.
async fn clean_up(turns: Arc<Turns>, logger: Arc<HostLogger>, at_work: watch::Sender<usize>, stop: CancellationToken) -> Result<(), Error> {
    let run = async {
        let mut wait = FIRST_CLEAN_UP;
        loop {
            tokio::time::sleep(wait).await;
            wait = CLEAN_UP_EVERY;
            one_clean_up(&turns, &logger, &at_work).await;
        }
    };
    // A clean-up that is cut off leaves a state the next one finishes.
    tokio::select! {
        () = stop.cancelled() => Ok(()),
        () = run => Ok(()),
    }
}

async fn one_clean_up(turns: &Turns, logger: &HostLogger, at_work: &watch::Sender<usize>) {
    let _at_work = AtWork::begin(at_work);
    match turns.maintain().await {
        Ok(report) => said(logger, &report),
        Err(err) => logger.log(LogLevel::Warn, &format!("clean up the snapshots: error_code={}", err.code())),
    }
}

/// The log of one clean-up: counts, and the shadow repositories by their keys, which name no path.
fn said(logger: &HostLogger, report: &MaintenanceReport) {
    let (expired, removed, packed) = (report.expired, report.removed.len(), report.packed.len());
    if expired + removed + packed > 0 {
        logger.log(LogLevel::Info, &format!("snapshots cleaned up expired={expired} removed={removed} packed={packed}"));
    }
    for key in &report.oversized {
        logger.log(LogLevel::Warn, &format!("a shadow repository is over its size ceiling key={key}"));
    }
}
