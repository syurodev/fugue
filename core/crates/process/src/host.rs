//! What one host shares between its spawns: the supervised tasks, the descendant sweep and the
//! answer of the scope probe.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::supervise::Supervisor;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::launch::Expansion;
use crate::leader::{look_at, State};
use crate::monitor::Monitor;
use crate::process::Process;
use crate::signal::{signal_group, signal_own_child, Sig};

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
    /// The leaders this host has not reaped, so whose pid and group number are still theirs.
    leaders: Mutex<HashSet<i32>>,
    /// Cancelled once the host closes: a stop given it kills its tree at once.
    closing: CancellationToken,
    /// The stops made for dropped handles, which the shutdown waits for.
    stops: TaskTracker,
}

/// A leader on the list of the unreaped; dropping it takes it off, before the pid is given back.
pub(crate) struct Listed {
    host: ProcessHost,
    pid: i32,
}

impl Drop for Listed {
    fn drop(&mut self) {
        self.host.leaders().remove(&self.pid);
    }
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
        let (probes, spawning, leaders) = (Mutex::default(), Mutex::default(), Mutex::default());
        let (closing, stops) = (CancellationToken::new(), TaskTracker::new());
        Self(Arc::new(Inner { supervisor, monitor, probes, spawning, search_path, report, leaders, closing, stops }))
    }

    fn leaders(&self) -> MutexGuard<'_, HashSet<i32>> {
        self.0.leaders.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn list(&self, pid: i32) -> Listed {
        self.leaders().insert(pid);
        Listed { host: self.clone(), pid }
    }

    /// Cancelled by [`ProcessHost::shutdown`] or by whoever closes the host before it. A stop
    /// given this token kills its tree at once.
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

    /// Sends `SIGKILL` to the group of every unreaped leader and returns, with no wait and no
    /// runtime: for a host that is about to exit without stopping anything. A process that left its
    /// leader's group is not reached.
    pub fn kill_now(&self) {
        // Held over the signals: a leader is taken off the list before its pid is given back.
        let leaders = self.leaders();
        for &pid in leaders.iter() {
            if look_at(pid) != State::Lost {
                let _ = signal_group(pid, Sig::KILL);
                let _ = signal_own_child(pid, Sig::KILL);
            }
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
