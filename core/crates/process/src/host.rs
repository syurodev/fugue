//! What one host shares between its spawns: the supervised tasks, the descendant sweep and the
//! answer of the scope probe.

use std::collections::HashMap;
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::Supervisor;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::launch::Expansion;
use crate::leaders::Leaders;
use crate::monitor::Monitor;
use crate::process::Process;
use crate::spawn::Limits;

/// Two tasks per process (wait and stderr) and the sweep.
const MAX_TASKS: usize = 1024;

/// Something worth logging. No variant carries arguments, environment or output.
#[derive(Debug, Clone)]
pub enum Event {
    Spawned {
        session_id: String,
        pid: i32,
    },
    Exited {
        session_id: String,
        pid: i32,
        exit_code: Option<i32>,
        signal: Option<i32>,
        duration: Duration,
        stdout_frames: u64,
        stderr_bytes: u64,
    },
    /// A step could not signal the whole tree.
    SignalRefused {
        session_id: String,
        pid: i32,
        step: &'static str,
        refused_pid: i32,
        errno: i32,
    },
    /// A process table could not be swept; told once for a run of failures.
    SweepFailed {
        table: String,
    },
    TaskFailed {
        name: &'static str,
    },
}

pub(crate) type Report = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(PartialEq, Eq, Hash)]
pub(crate) struct ProbeKey {
    pub systemd_run: PathBuf,
    pub cgroup_root: PathBuf,
    /// Only this variable decides the answer; keying on the environment would keep every
    /// session's token.
    pub xdg_runtime_dir: String,
}

pub(crate) struct Inner {
    pub supervisor: Arc<Supervisor>,
    pub monitor: Arc<Monitor>,
    pub probes: Mutex<HashMap<ProbeKey, Expansion>>,
    /// The host's `PATH`, where a bare program name is looked up.
    pub search_path: OsString,
    pub report: Report,
    pub leaders: Leaders,
    /// Cancelled once the host closes: nothing more starts, and a stop given it kills its tree at
    /// once.
    pub closing: CancellationToken,
    /// The stops made for dropped handles, which the shutdown waits for.
    stops: TaskTracker,
    pub limits: Limits,
}

/// The process supervision of one host.
#[derive(Clone)]
pub struct ProcessHost(pub(crate) Arc<Inner>);

impl ProcessHost {
    /// `search_path` is the host's `PATH`; `report` receives the events and must not block.
    pub fn new(search_path: impl Into<OsString>, report: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self::build(search_path.into(), Arc::new(report), true)
    }

    /// For a test of what no sweep may decide: the process table is read only when asked.
    #[doc(hidden)]
    pub fn unswept(search_path: impl Into<OsString>, report: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self::build(search_path.into(), Arc::new(report), false)
    }

    pub(crate) fn build(search_path: OsString, report: Report, periodic: bool) -> Self {
        let failed = Arc::clone(&report);
        let limit = NonZeroUsize::new(MAX_TASKS).unwrap_or(NonZeroUsize::MIN);
        let supervisor = Arc::new(Supervisor::new(&CancellationToken::new(), limit, move |name, _| failed(Event::TaskFailed { name })));
        let swept = Arc::clone(&report);
        let warn = move |table: &str| swept(Event::SweepFailed { table: table.to_owned() });
        let monitor = Monitor::new(Arc::clone(&supervisor), warn, periodic);
        let (probes, leaders) = (Mutex::default(), Leaders::default());
        let (closing, stops) = (CancellationToken::new(), TaskTracker::new());
        let limits = Limits::default();
        Self(Arc::new(Inner { supervisor, monitor, probes, search_path, report, leaders, closing, stops, limits }))
    }

    /// Cancelled by [`ProcessHost::shutdown`] and [`ProcessHost::kill_now`]. Once it is, every
    /// spawn is refused, and a stop given this token kills its tree at once.
    pub fn closing(&self) -> &CancellationToken {
        &self.0.closing
    }

    /// Stops `process` on a task of its own, for a drop that cannot wait. The shutdown cuts it to
    /// a kill and waits for it. Outside a runtime nothing is done.
    pub fn stop_detached(&self, process: Arc<Process>) {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let closing = self.0.closing.clone();
            self.0.stops.spawn_on(async move { process.stop(&closing).await }, &runtime);
        }
    }

    pub(crate) fn probed(&self, key: &ProbeKey) -> Option<Expansion> {
        self.0.probes.lock().unwrap_or_else(PoisonError::into_inner).get(key).copied()
    }

    pub(crate) fn remember(&self, key: ProbeKey, answer: Expansion) {
        self.0.probes.lock().unwrap_or_else(PoisonError::into_inner).insert(key, answer);
    }

    /// Cancels [`ProcessHost::closing`], waits for the stops of dropped handles, then ends the
    /// sweep and the tasks. It signals no other process: stop those first.
    pub async fn shutdown(&self, deadline: Duration) -> Result<(), Error> {
        self.0.closing.cancel();
        self.0.stops.close();
        let stopped = tokio::time::timeout(deadline, self.0.stops.wait()).await;
        let stopped = stopped.map_err(|e| Error::wrap(Code::DeadlineExceeded, "stop the dropped processes", e));
        self.0.monitor.close();
        let ended = self.0.supervisor.shutdown(deadline).await;
        stopped.and(ended)
    }
}
