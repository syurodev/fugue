//! The one periodic sweep all tracked trees share, so its cost does not grow with them. It runs
//! only while a tree is tracked. A tree is tracked from spawn until it is verified empty, which
//! may be long after its session ended: the peer check still has to recognise a survivor.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::supervise::Supervisor;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::sweep::Sweeper;
use crate::tracker::{Scan, Tracker};

/// How often the process table is swept.
pub(crate) const SWEEP_INTERVAL: Duration = Duration::from_millis(100);

/// How often what earlier sweeps settled is read again, which bounds how long a mistake lasts.
pub(crate) const REREAD_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    members: Vec<Arc<Tracker>>,
    /// Tables that gained a member since the last sweep: what was settled before a tree was
    /// tracked says nothing about that tree.
    joined: HashSet<String>,
    running: Option<CancellationToken>,
    closed: bool,
}

/// The state one run of the loop owns.
#[derive(Default)]
pub(crate) struct Loop {
    sweepers: HashMap<String, Box<dyn Sweeper>>,
    reread: HashMap<String, Instant>,
    failing: HashSet<String>,
}

type Warn = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) struct Monitor {
    state: Mutex<State>,
    supervisor: Arc<Supervisor>,
    /// Told a table whose sweep failed, once for a run of failures.
    warn: Warn,
    /// False where a test runs the sweeps itself.
    periodic: bool,
}

impl Monitor {
    pub(crate) fn new(supervisor: Arc<Supervisor>, warn: impl Fn(&str) + Send + Sync + 'static, periodic: bool) -> Arc<Self> {
        Arc::new(Self { state: Mutex::default(), supervisor, warn: Arc::new(warn), periodic })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(self: &Arc<Self>, tracker: Arc<Tracker>) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        state.joined.insert(tracker.table.id());
        state.members.push(tracker);
        if state.running.is_some() || !self.periodic {
            return;
        }
        let stop = CancellationToken::new();
        let token = stop.clone();
        let monitor = Arc::clone(self);
        let started = self.supervisor.spawn("process.descendant_monitor", move |shutdown| async move {
            let mut run = Loop::default();
            loop {
                tokio::select! {
                    () = token.cancelled() => return Ok(()),
                    () = shutdown.cancelled() => return Ok(()),
                    () = tokio::time::sleep(SWEEP_INTERVAL) => {}
                }
                monitor.tick(&mut run, Some(&token));
            }
        });
        // Refused only while the host shuts down or is over its task limit. On-demand scans
        // still answer, and the next tree tries again.
        match started {
            Ok(_) => state.running = Some(stop),
            Err(_) => (self.warn)("monitor"),
        }
    }

    /// Drops the tree if it is verified empty, and stops the loop with its last member. It does
    /// not wait for a sweep in progress: it runs inside a stop.
    pub(crate) fn release(&self, tracker: &Arc<Tracker>) {
        let mut state = self.lock();
        if tracker.ended() {
            state.members.retain(|member| !Arc::ptr_eq(member, tracker));
            stop_if_idle(&mut state);
        }
    }

    pub(crate) fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.members.clear();
        stop_if_idle(&mut state);
    }

    /// Sweeps each tracked table once, hands the result to its members and drops those whose
    /// tree is gone.
    pub(crate) fn tick(&self, run: &mut Loop, stop: Option<&CancellationToken>) {
        let (tables, joined) = self.take_members();
        for (table, members) in tables {
            self.sweep_table(run, &table, &members, joined.contains(&table));
        }
        let mut state = self.lock();
        // A loop that was told to stop may already have a successor.
        if stop.is_some_and(CancellationToken::is_cancelled) {
            return;
        }
        state.members.retain(|member| !member.ended());
        stop_if_idle(&mut state);
    }

    #[allow(clippy::type_complexity)]
    fn take_members(&self) -> (HashMap<String, Vec<Arc<Tracker>>>, HashSet<String>) {
        let mut state = self.lock();
        let mut tables: HashMap<String, Vec<Arc<Tracker>>> = HashMap::new();
        for member in &state.members {
            tables.entry(member.table.id()).or_default().push(Arc::clone(member));
        }
        (tables, std::mem::take(&mut state.joined))
    }

    /// A table only trees the peer check ignores share is not reread on the interval: their stop
    /// reads it whole, and new processes are still swept at the same rate.
    pub(crate) fn sweep_table(&self, run: &mut Loop, table: &str, members: &[Arc<Tracker>], joined: bool) {
        let Some(first) = members.first() else { return };
        if joined {
            // A new tree has been told nothing: its first sweep reads everything.
            run.sweepers.remove(table);
        }
        let sweeper = run.sweepers.entry(table.to_owned()).or_insert_with(|| Arc::clone(&first.table).sweeper());
        let now = Instant::now();
        let guarded = members.iter().any(|member| !member.stop_only);
        let reread = joined || (guarded && run.reread.get(table).is_none_or(|last| now.duration_since(*last) >= REREAD_INTERVAL));
        // Opened before the read, so a result older than an on-demand scan never prunes what
        // that scan found.
        let scans: Vec<Scan> = members.iter().map(Tracker::begin).collect();
        match sweeper.sweep(reread) {
            Ok(result) => {
                run.failing.remove(table);
                if reread {
                    run.reread.insert(table.to_owned(), now);
                }
                for (member, scan) in members.iter().zip(&scans) {
                    member.apply(scan, &result);
                }
            }
            Err(_) => {
                if run.failing.insert(table.to_owned()) {
                    (self.warn)(table);
                }
                run.reread.remove(table);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn members(&self) -> usize {
        self.lock().members.len()
    }

    #[cfg(test)]
    pub(crate) fn is_running(&self) -> bool {
        self.lock().running.is_some()
    }
}

fn stop_if_idle(state: &mut State) {
    if state.members.is_empty() {
        if let Some(running) = state.running.take() {
            running.cancel();
        }
    }
}
