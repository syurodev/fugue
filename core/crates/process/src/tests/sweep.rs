//! The periodic sweep and the tracker's reading rules, on fake `/proc` trees and fake tables. No
//! fake pid is ever signalled: the tables that have any hold pids above `pid_max`, or nothing
//! here sends a signal.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::support::{write, TempDir};
use crate::procfs::Procfs;
use crate::sweep::{read_settled, Listed, Read, Sweeper};
use crate::table::{SweepResult, Table};
use crate::tracker::Tracker;

pub(crate) fn fake_proc() -> (TempDir, PathBuf) {
    let dir = TempDir::new();
    let root = dir.0.clone();
    write(&root.join("sys/kernel/random/boot_id"), "boot\n");
    (dir, root)
}

fn stat_with(root: &Path, pid: i32, ppid: i32, flags: u64) {
    let start = 1000 + i64::from(pid);
    let line = format!("{pid} (vendor) S {ppid} {pid} 0 0 -1 {flags} 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0\n");
    write(&root.join(format!("{pid}/stat")), &line);
}

pub(crate) fn stat(root: &Path, pid: i32, ppid: i32) {
    stat_with(root, pid, ppid, 0);
}

pub(crate) fn token(pid: i32) -> String {
    format!("boot:{}", 1000 + i64::from(pid))
}

fn sweeper(root: &Path) -> Box<dyn Sweeper> {
    Arc::new(Procfs::new(root)).sweeper()
}

/// The pids read by one sweep, and whether the table was skipped.
fn swept(sweeper: &mut dyn Sweeper, reread: bool) -> (Vec<i32>, bool) {
    match sweeper.sweep(reread).unwrap() {
        SweepResult::Partial { entries, .. } => {
            let mut pids: Vec<i32> = entries.iter().map(|entry| entry.pid).collect();
            pids.sort_unstable();
            (pids, false)
        }
        SweepResult::Unchanged => (Vec::new(), true),
        SweepResult::Whole(_) => panic!("procfs sweeps are incremental"),
    }
}

#[test]
fn a_sweep_reads_only_unsettled_processes() {
    let (_dir, root) = fake_proc();
    stat(&root, 10, 1);
    stat(&root, 11, 10);
    // The parent of 30 is not listed yet.
    stat(&root, 30, 29);
    stat(&root, 31, 30);
    let mut sweeper = sweeper(&root);
    assert_eq!(swept(&mut *sweeper, false).0, [10, 11, 30, 31]);
    assert_eq!(swept(&mut *sweeper, false).0, [30, 31]);
    stat(&root, 29, 1);
    stat(&root, 40, 11);
    assert_eq!(swept(&mut *sweeper, false).0, [29, 30, 31, 40]);
    assert_eq!(swept(&mut *sweeper, false).0, [0; 0]);
    assert_eq!(swept(&mut *sweeper, true).0, [10, 11, 29, 30, 31, 40]);
}

#[test]
fn a_reread_skips_kernel_threads() {
    let (_dir, root) = fake_proc();
    stat_with(&root, 2, 0, 0x0020_0000);
    stat_with(&root, 3, 2, 0x0020_0040);
    stat(&root, 10, 1);
    let mut sweeper = sweeper(&root);
    assert_eq!(swept(&mut *sweeper, false).0, [10]);
    assert_eq!(swept(&mut *sweeper, true).0, [10]);
    // A pid that left the listing is read again when it comes back.
    fs::remove_dir_all(root.join("3")).unwrap();
    assert_eq!(swept(&mut *sweeper, false).0, [0; 0]);
    stat(&root, 3, 10);
    assert_eq!(swept(&mut *sweeper, false).0, [3]);
}

#[test]
fn no_fork_skips_the_listing() {
    let (_dir, root) = fake_proc();
    let forks = |n: u32| write(&root.join("stat"), &format!("cpu 1 2 3\nprocesses {n}\nprocs_running 1\n"));
    forks(5);
    stat(&root, 10, 1);
    let mut sweeper = sweeper(&root);
    assert_eq!(swept(&mut *sweeper, false), (vec![10], false));
    // Present although not forked: a real kernel could not do this.
    stat(&root, 11, 10);
    assert_eq!(swept(&mut *sweeper, false), (vec![], true));
    // Nor does a reread find anything where nothing was created since everything was read.
    assert_eq!(swept(&mut *sweeper, true), (vec![], true));
    forks(6);
    assert_eq!(swept(&mut *sweeper, false), (vec![11], false));
    // A fork another sweep consumed still counts for the next reread.
    assert_eq!(swept(&mut *sweeper, false), (vec![], true));
    assert_eq!(swept(&mut *sweeper, true), (vec![10, 11], false));
    assert_eq!(swept(&mut *sweeper, true), (vec![], true));
    stat(&root, 30, 29);
    forks(7);
    assert_eq!(swept(&mut *sweeper, false), (vec![30], false));
    // An unsettled process is read again whether or not anything was forked.
    assert_eq!(swept(&mut *sweeper, false), (vec![30], false));
}

#[test]
fn an_unreadable_process_keeps_the_tree() {
    let (_dir, root) = fake_proc();
    // Reading a directory is not the answer of a process that exited.
    fs::create_dir_all(root.join("10/stat")).unwrap();
    let tracker = Tracker::new(1 << 30, "boot:1", Arc::new(Procfs::new(&root)), false);
    tracker.edit(|tracked| {
        tracked.insert(10, token(10));
    });
    assert!(tracker.is_empty().is_err());
    assert!(tracker.has_live_descendants());
    // Nothing can be signalled, and that must not end the escalation.
    assert!(tracker.signal(crate::signal::Sig::KILL).is_ok());
    let scan = tracker.begin();
    tracker.apply(&scan, &SweepResult::Whole(Default::default()));
    drop(scan);
    tracker.leader_exited.store(true, std::sync::atomic::Ordering::Release);
    assert!(!tracker.ended());
}

/// A table whose next whole read runs `during` between the listing and the merge.
struct Paused {
    inner: Procfs,
    during: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Table for Paused {
    fn id(&self) -> String {
        self.inner.id()
    }
    fn scan(&self) -> io::Result<Vec<crate::table::Entry>> {
        let entries = self.inner.scan()?;
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        Ok(entries)
    }
    fn start_token(&self, pid: i32) -> Result<String, crate::table::TokenError> {
        self.inner.start_token(pid)
    }
    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("the test sweeps the inner table")
    }
}

/// The on-demand scan takes the newer ticket but listed the table before the sweep did. It must
/// not drop what the sweep found: a sweep reads a settled process only once.
#[test]
fn a_stale_scan_does_not_drop_what_a_sweep_found() {
    let (_dir, root) = fake_proc();
    stat(&root, 10, 1);
    stat(&root, 11, 10);
    let table = Arc::new(Paused { inner: Procfs::new(&root), during: Default::default() });
    let tracker = Tracker::new(10, &token(10), table.clone(), false);
    let shared = Arc::new(std::sync::Mutex::new(sweeper(&root)));
    let sweep = {
        let (tracker, shared) = (Arc::clone(&tracker), Arc::clone(&shared));
        move |scan: crate::tracker::Scan| {
            let result = shared.lock().unwrap().sweep(false).unwrap();
            tracker.apply(&scan, &result);
        }
    };
    sweep(tracker.begin());
    let older = tracker.begin();
    let (during, later) = (sweep.clone(), root.clone());
    *table.during.lock().unwrap() = Some(Box::new(move || {
        stat(&later, 12, 11);
        during(older);
    }));
    tracker.owns(10).unwrap();
    fs::remove_dir_all(root.join("11")).unwrap();
    stat(&root, 12, 1);
    sweep(tracker.begin());
    assert_eq!(tracker.owns(12).unwrap(), Some(true));
}

#[test]
fn a_partial_sweep_ignores_children_of_a_reused_leader() {
    for (now, tracked) in [(10, true), (99, false)] {
        let (_dir, root) = fake_proc();
        stat(&root, 10, 1);
        let tracker = Tracker::new(10, &token(now), Arc::new(Procfs::new(&root)), false);
        let child = crate::table::Entry { pid: 500, ppid: 10, pgid: 500, token: "child".to_owned() };
        let scan = tracker.begin();
        tracker.apply(&scan, &SweepResult::Partial { entries: vec![child], listed: HashSet::from([500, 10]) });
        assert_eq!(tracker.tracked().contains_key(&500), tracked);
    }
}

#[test]
fn ancestry_and_group_membership_decide_ownership() {
    let (_dir, root) = fake_proc();
    stat(&root, 100, 50);
    stat(&root, 101, 100);
    stat(&root, 200, 50);
    let tracker = Tracker::new(100, &token(100), Arc::new(Procfs::new(&root)), false);
    assert_eq!(tracker.owns(101).unwrap(), Some(true));
    assert_eq!(tracker.owns(200).unwrap(), Some(false));
    assert_eq!(tracker.owns(300).unwrap(), None);
    // Re-parented and in its own group, it stays owned; a reused pid does not.
    stat(&root, 101, 1);
    assert_eq!(tracker.owns(101).unwrap(), Some(true));
    write(&root.join("101/stat"), "101 (other) S 1 101 0 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 9999 0 0\n");
    assert_eq!(tracker.owns(101).unwrap(), Some(false));
}

fn stat_in(root: &Path, pid: i32, pgid: i32) {
    let start = 1000 + i64::from(pid);
    let line = format!("{pid} (vendor) S 1 {pgid} 0 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0\n");
    write(&root.join(format!("{pid}/stat")), &line);
}

/// Once the leader is reaped its number may name a foreign group: the group's members are taken
/// only while a tracked process is in it.
#[test]
fn a_group_is_taken_only_while_it_is_surely_the_leaders() {
    const LEADER: i32 = 1 << 30;
    let (_dir, root) = fake_proc();
    let tracker = Tracker::new(LEADER, "boot:1", Arc::new(Procfs::new(&root)), false);
    tracker.leader_exited.store(true, std::sync::atomic::Ordering::Release);
    tracker.leader_held.store(false, std::sync::atomic::Ordering::Release);
    stat_in(&root, 500, LEADER);
    tracker.snapshot().unwrap();
    assert!(!tracker.tracked().contains_key(&500));
    tracker.edit(|tracked| {
        tracked.insert(501, token(501));
    });
    stat_in(&root, 501, LEADER);
    tracker.snapshot().unwrap();
    assert!(tracker.tracked().contains_key(&500));
}

#[test]
fn a_tracked_process_that_cannot_be_read_is_not_gone() {
    let (_dir, root) = fake_proc();
    write(&root.join("10/stat"), "not a stat line\n");
    let tracker = Tracker::new(1 << 30, "boot:1", Arc::new(Procfs::new(&root)), false);
    tracker.edit(|tracked| {
        tracked.insert(10, token(10));
    });
    assert!(!tracker.is_empty().unwrap());
    assert!(tracker.has_live_descendants());
}

#[test]
fn a_process_being_removed_reads_as_exited() {
    let (_dir, root) = fake_proc();
    for state in ["Z", "X", "R"] {
        let line = format!("10 (vendor) {state} 0 -1 -1 0 -1 4 0 0 0 0 0 0 0 0 20 0 0 0 1010 0 0\n");
        write(&root.join("10/stat"), &line);
        assert_eq!(Procfs::new(&root).start_token(10), Err(crate::table::TokenError::NotLive), "{state}");
    }
}

#[test]
fn a_tree_is_not_gone_while_another_read_is_unapplied() {
    let (_dir, root) = fake_proc();
    let tracker = Tracker::new(1 << 30, "boot:1", Arc::new(Procfs::new(&root)), false);
    assert!(!tracker.has_live_descendants());
    let sweeping = tracker.begin();
    assert!(tracker.has_live_descendants());
    assert!(!tracker.is_empty().unwrap());
    drop(sweeping);
    assert!(!tracker.has_live_descendants());
}

/// Each listing holds what the last did and `born` more. A pid in `gone` is not there to be read.
struct Changing {
    listings: std::sync::atomic::AtomicI32,
    born: i32,
    gone: fn(i32) -> bool,
}

impl Listed for Changing {
    fn list(&self) -> io::Result<Vec<i32>> {
        let listing = self.listings.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok((0..=listing * self.born).map(|pid| pid + 10).collect())
    }
    fn read(&self, pid: i32) -> io::Result<Option<Read>> {
        let entry = crate::table::Entry { pid, ppid: 1, pgid: 10, token: "t".to_owned() };
        Ok((!(self.gone)(pid)).then_some(Read { entry, kernel_thread: false }))
    }
    fn forks(&self) -> Option<u64> {
        None
    }
}

fn settled(born: i32, gone: fn(i32) -> bool) -> (io::Result<Vec<i32>>, i32) {
    let table = Changing { listings: 0.into(), born, gone };
    let pids = read_settled(&table).map(|entries| entries.iter().map(|entry| entry.pid).collect());
    (pids, table.listings.into_inner())
}

/// The parent is listed, forks and exits before it is read: its child is in the next listing only.
#[test]
fn a_child_of_a_process_that_vanished_is_read() {
    let (pids, _) = settled(1, |pid| pid == 10);
    assert_eq!(pids.unwrap(), [11]);
}

#[test]
fn processes_that_keep_starting_do_not_keep_a_read_unsettled() {
    let (pids, listings) = settled(3, |_| false);
    assert_eq!((pids.unwrap(), listings), (vec![10], 1));
}

#[test]
fn a_read_that_loses_a_process_every_time_gives_up() {
    let (pids, listings) = settled(1, |_| true);
    assert!(pids.is_err());
    assert_eq!(listings, 16);
}
