use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::support::*;
use super::sweep::{fake_proc, stat, token};
use crate::monitor::{Loop, REREAD_INTERVAL, SWEEP_INTERVAL};
use crate::procfs::Procfs;
use crate::sweep::{Sweeper, WholeSweeper};
use crate::table::{Entry, Table, TokenError};
use crate::tracker::Tracker;
use crate::Event;

/// A leader pid above `pid_max`, so no process group answers for it.
const NO_GROUP: i32 = 1 << 30;

/// Processes that are their own parents' orphans, counted per read.
#[derive(Default)]
struct Counting {
    scans: AtomicUsize,
    alive: Mutex<Vec<i32>>,
    broken: bool,
}

impl Table for Counting {
    fn id(&self) -> String {
        "counting".to_owned()
    }
    fn scan(&self) -> io::Result<Vec<Entry>> {
        self.scans.fetch_add(1, Ordering::Relaxed);
        if self.broken {
            return Err(io::Error::other("broken"));
        }
        let alive = self.alive.lock().unwrap();
        Ok(alive.iter().map(|&pid| Entry { pid, ppid: 1, pgid: pid, token: pid.to_string() }).collect())
    }
    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        self.alive.lock().unwrap().contains(&pid).then(|| pid.to_string()).ok_or(TokenError::NotLive)
    }
    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        Box::new(WholeSweeper(self))
    }
}

#[test]
fn trees_of_one_table_share_a_sweep_and_an_ended_tree_leaves() {
    for sessions in [1, 8] {
        let (host, _) = host_with(false);
        let table = Arc::new(Counting::default());
        let trees: Vec<_> = (0..sessions)
            .map(|index| {
                let pid = NO_GROUP + index;
                table.alive.lock().unwrap().push(pid);
                let tree = Tracker::new(pid, &pid.to_string(), table.clone(), false);
                host.0.monitor.add(tree.clone());
                tree
            })
            .collect();
        let mut run = Loop::default();
        host.0.monitor.tick(&mut run, None);
        assert_eq!(table.scans.load(Ordering::Relaxed), 1);
        table.alive.lock().unwrap().clear();
        trees.iter().for_each(|tree| tree.leader_exited.store(true, Ordering::Release));
        host.0.monitor.tick(&mut run, None);
        assert_eq!(host.0.monitor.members(), 0);
    }
}

/// FUG-589: a sweep that has read a new child and not applied it yet keeps the tree, whatever
/// else says the tree is empty.
#[test]
fn a_tree_is_not_released_while_a_read_is_in_flight() {
    let (host, _) = host_with(false);
    let tree = Tracker::new(NO_GROUP, "leader", Arc::new(Counting::default()), false);
    host.0.monitor.add(tree.clone());
    let in_flight = tree.begin();
    tree.leader_exited.store(true, Ordering::Release);
    host.0.monitor.release(&tree);
    assert_eq!(host.0.monitor.members(), 1);
    drop(in_flight);
    host.0.monitor.release(&tree);
    assert_eq!(host.0.monitor.members(), 0);
}

#[tokio::test(start_paused = true)]
async fn the_loop_runs_only_while_a_tree_is_tracked_and_not_after_close() {
    let (host, _) = host_with(true);
    let table = Arc::new(Counting::default());
    table.alive.lock().unwrap().push(NO_GROUP);
    let tree = Tracker::new(NO_GROUP, &NO_GROUP.to_string(), table.clone(), false);
    host.0.monitor.add(tree.clone());
    assert!(host.0.monitor.is_running());
    tokio::time::sleep(SWEEP_INTERVAL * 3 + SWEEP_INTERVAL / 2).await;
    assert_eq!(table.scans.load(Ordering::Relaxed), 3);
    table.alive.lock().unwrap().clear();
    tree.leader_exited.store(true, Ordering::Release);
    tokio::time::sleep(SWEEP_INTERVAL * 2).await;
    assert!(!host.0.monitor.is_running());
    host.shutdown(Duration::from_secs(1)).await.unwrap();
    host.0.monitor.add(tree);
    assert_eq!(host.0.monitor.members(), 0);
}

#[tokio::test(start_paused = true)]
async fn settled_processes_are_reread_on_an_interval_for_guarded_trees() {
    for stop_only in [false, true] {
        let (_dir, root) = fake_proc();
        stat(&root, 10, 1);
        stat(&root, 11, 10);
        let (host, _) = host_with(false);
        let tree = Tracker::new(10, &token(10), Arc::new(Procfs::new(&root)), stop_only);
        host.0.monitor.add(tree.clone());
        let mut run = Loop::default();
        host.0.monitor.tick(&mut run, None);
        tree.edit(|tracked| {
            tracked.remove(&11);
        });
        tokio::time::advance(REREAD_INTERVAL - SWEEP_INTERVAL).await;
        host.0.monitor.tick(&mut run, None);
        assert!(!tree.tracked().contains_key(&11), "read again before the interval");
        stat(&root, 12, 10);
        host.0.monitor.tick(&mut run, None);
        assert!(tree.tracked().contains_key(&12), "a new child is found by the next sweep");
        tokio::time::advance(SWEEP_INTERVAL).await;
        host.0.monitor.tick(&mut run, None);
        assert_eq!(tree.tracked().contains_key(&11), !stop_only);
    }
}

/// A tree that joins has been told nothing, so a table with no new process is still read for it.
#[tokio::test]
async fn a_tree_that_joins_is_read_for_also_where_nothing_was_forked() {
    let (_dir, root) = fake_proc();
    write(&root.join("stat"), "processes 5\n");
    stat(&root, 10, 1);
    stat(&root, 11, 10);
    let (host, _) = host_with(false);
    let mut run = Loop::default();
    let table = Arc::new(Procfs::new(&root));
    let first = Tracker::new(10, &token(10), table.clone(), false);
    host.0.monitor.add(first);
    host.0.monitor.tick(&mut run, None);
    let second = Tracker::new(10, &token(10), table, false);
    host.0.monitor.add(second.clone());
    host.0.monitor.tick(&mut run, None);
    assert!(second.tracked().contains_key(&11));
}

#[tokio::test]
async fn a_sweep_failure_is_told_once_per_run_of_failures() {
    let (host, events) = host_with(false);
    let broken = Tracker::new(NO_GROUP, "1", Arc::new(Counting { broken: true, ..Counting::default() }), false);
    let healthy = Tracker::new(NO_GROUP, "1", Arc::new(Counting::default()), false);
    let mut run = Loop::default();
    // The sweeper of a table is kept, so each table stands for one state of it here.
    for tree in [&broken, &broken, &broken] {
        host.0.monitor.sweep_table(&mut run, "a", std::slice::from_ref(tree), false);
    }
    let mut again = Loop::default();
    host.0.monitor.sweep_table(&mut again, "a", std::slice::from_ref(&healthy), false);
    let told = events.lock().unwrap().iter().filter(|event| matches!(event, Event::SweepFailed { .. })).count();
    assert_eq!(told, 1);
}
