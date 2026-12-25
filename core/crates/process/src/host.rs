//! What one host shares between its spawns: the supervised tasks, the descendant sweep and the
//! answer of the scope probe.

use std::collections::HashMap;
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Error;
use fugue_platform::supervise::Supervisor;
use tokio_util::sync::CancellationToken;

use crate::launch::Expansion;
use crate::monitor::Monitor;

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
    /// One spawn at a time: where pipes cannot be made close-on-exec at once (macOS), a child
    /// forked by another spawn would keep them.
    pub spawning: Mutex<()>,
    /// The host's `PATH`, where a bare program name is looked up.
    pub search_path: OsString,
    pub report: Report,
}

/// The process supervision of one host.
#[derive(Clone)]
pub struct ProcessHost(pub(crate) Arc<Inner>);

impl ProcessHost {
    /// `search_path` is the host's `PATH`; `report` receives the events and must not block.
    pub fn new(search_path: impl Into<OsString>, report: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self::build(search_path.into(), Arc::new(report), true)
    }

    pub(crate) fn build(search_path: OsString, report: Report, periodic: bool) -> Self {
        let failed = Arc::clone(&report);
        let limit = NonZeroUsize::new(MAX_TASKS).unwrap_or(NonZeroUsize::MIN);
        let supervisor = Arc::new(Supervisor::new(&CancellationToken::new(), limit, move |name, _| failed(Event::TaskFailed { name })));
        let swept = Arc::clone(&report);
        let warn = move |table: &str| swept(Event::SweepFailed { table: table.to_owned() });
        let monitor = Monitor::new(Arc::clone(&supervisor), warn, periodic);
        Self(Arc::new(Inner { supervisor, monitor, probes: Mutex::default(), spawning: Mutex::default(), search_path, report }))
    }

    pub(crate) fn probed(&self, key: &ProbeKey) -> Option<Expansion> {
        self.0.probes.lock().unwrap_or_else(PoisonError::into_inner).get(key).copied()
    }

    pub(crate) fn remember(&self, key: ProbeKey, answer: Expansion) {
        self.0.probes.lock().unwrap_or_else(PoisonError::into_inner).insert(key, answer);
    }

    /// Ends the sweep and the tasks. Stop the processes first: this signals nothing.
    pub async fn shutdown(&self, deadline: Duration) -> Result<(), Error> {
        self.0.monitor.close();
        self.0.supervisor.shutdown(deadline).await
    }
}
