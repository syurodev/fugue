//! What adoption decides from the process table alone. The tests with a real adopting process are
//! in `tests/adopt.rs`, which is a process of its own.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fugue_platform::children::{Own, Stat};

use super::{climb, inherited, listed_children, may_kill, moved, spared, Kill, Says};
use crate::sweep::Sweeper;
use crate::table::{Claim, Entry, Table, TokenError};
use crate::tests::support::{write, TempDir};
use crate::tracker::Tracker;

const HOST: i32 = 100;

fn process(ppid: i32, start: u64) -> Stat {
    Stat { ppid, start, zombie: false }
}

fn climbed(pid: i32, table: &[(i32, Stat)]) -> io::Result<bool> {
    let table: HashMap<i32, Stat> = table.iter().copied().collect();
    climb(pid, HOST, |pid| table.get(&pid).copied().ok_or_else(|| io::ErrorKind::NotFound.into()))
}

/// A `stat` line with the fields a kill reads: the end of the code, and the start and end of the
/// environment.
fn stat_fields(code_end: u64, start: usize, end: usize) -> String {
    let mut fields = vec!["0".to_owned(); 50];
    // The state, the parent, the threads, the start time and the size of the memory.
    for (number, value) in [(3, "S"), (4, "1"), (20, "1"), (22, "5"), (23, "4096")] {
        fields[number - 3] = value.to_owned();
    }
    (fields[27 - 3], fields[50 - 3], fields[51 - 3]) = (code_end.to_string(), start.to_string(), end.to_string());
    format!("7 (v) {}\n", fields.join(" "))
}

/// That of a loaded program whose environment is `length` bytes long, `None` of one that has no
/// memory of it yet.
fn stat_line(length: Option<usize>) -> String {
    length.map_or_else(|| stat_fields(0, 0, 0), |length| stat_fields(8192, 4096, 4096 + length))
}

/// The files that say what the environment of the process at `of` is.
fn environment(of: &Path, held: &str) {
    write(&of.join("environ"), held);
    write(&of.join("stat"), &stat_line(Some(held.len())));
}

#[test]
fn a_chain_of_parents_tells_a_descendant() {
    let table = [(HOST, process(90, 1)), (90, process(1, 1)), (200, process(HOST, 2)), (201, process(200, 3)), (300, process(90, 4))];
    assert!(climbed(200, &table).unwrap());
    assert!(climbed(201, &table).unwrap());
    assert!(!climbed(300, &table).unwrap(), "a sibling of the host");
    assert!(!climbed(HOST, &table).unwrap(), "the host itself");
    assert!(!climbed(90, &table).unwrap(), "what started the host");
    assert!(climbed(999, &table).is_err(), "a peer that cannot be read is refused");
}

#[test]
fn a_parent_that_ends_under_the_walk_is_followed_to_the_new_one() {
    let asked = Mutex::new(0);
    let found = climb(201, HOST, |pid| match pid {
        // Handed to the host between the two reads of the child.
        201 => {
            let mut asked = asked.lock().unwrap();
            *asked += 1;
            Ok(process(if *asked == 1 { 200 } else { HOST }, 3))
        }
        _ => Err(io::ErrorKind::NotFound.into()),
    });
    assert!(found.unwrap());
}

#[test]
fn a_hidden_parent_is_another_users_and_a_younger_one_never_settles() {
    assert!(!climbed(200, &[(200, process(50, 2))]).unwrap(), "named again and still unseen");
    assert!(climbed(200, &[(200, process(50, 2)), (50, process(HOST, 3))]).is_err(), "the number was given out again");
}

#[test]
fn a_mark_counts_for_an_adopted_process_beside_the_host() {
    let dir = TempDir::new();
    let me = i32::try_from(std::process::id()).unwrap();
    write(&dir.0.join("self/cgroup"), "0::/app.scope\n");
    write(&dir.0.join("7/cgroup"), "0::/app.scope\n");
    environment(&dir.0.join("7"), "PATH=/bin\0FUGUE_SPAWN_ID=1.2.12\0TERM=dumb\0");
    assert_eq!(inherited(&dir.0, 7, me, "1.2.12"), Claim::Mine);
    assert_eq!(inherited(&dir.0, 7, me, "1.2.1"), Claim::Other, "the mark of another spawn");
    assert_eq!(inherited(&dir.0, 7, me + 1, "1.2.12"), Claim::Other, "not handed to the host");
    assert_eq!(inherited(&dir.0, 8, me, "1.2.12"), Claim::Gone, "it ended before it was asked");
    assert!(!moved(&dir.0, 7));
    write(&dir.0.join("7/cgroup"), "0::/browser.scope\n");
    assert_eq!(inherited(&dir.0, 7, me, "1.2.12"), Claim::Other, "moved to a unit of its own");
    assert!(moved(&dir.0, 7));
    assert!(!moved(&dir.0, 8), "nothing to read says nothing");
    environment(&dir.0.join("8"), "FUGUE_SPAWN_ID=1.2.12\0");
    assert_eq!(inherited(&dir.0, 8, me, "1.2.12"), Claim::Other, "no unit to compare");
}

#[test]
fn a_kill_is_sent_only_to_the_same_process_that_is_still_beside_the_host() {
    assert!(may_kill(Ok(process(HOST, 5)), 5, true));
    assert!(!may_kill(Ok(process(HOST, 5)), 5, false), "it moved since it was listed");
    assert!(!may_kill(Ok(process(HOST, 6)), 5, true), "another process has the number");
    assert!(!may_kill(Err(io::ErrorKind::NotFound.into()), 5, true));
}

/// Something else coming and going keeps the reads from being quiet: at the cap only what was
/// there to kill counts. Nothing is picked here, so nothing is signalled.
#[test]
fn a_kill_at_its_cap_fails_only_for_what_it_saw() {
    let verdict = |seen| {
        let mut kill = Kill::new(true);
        (kill.deadline, kill.seen) = (Instant::now(), seen);
        kill.round(&Own::default(), &|_| Says::No)
    };
    assert_eq!(verdict(None), Some(true));
    assert_eq!(verdict(Some(Instant::now())), Some(false));
}

/// An exit spares what one of this host's own commands left. A vendor's mark wins over that one.
#[test]
fn only_the_mark_of_the_hosts_own_commands_alone_spares() {
    let dir = TempDir::new();
    let spares = |held: &str| {
        environment(&dir.0, held);
        spared(&dir.0, "1.2.")
    };
    assert_eq!(spares("PATH=/bin\0FUGUE_OWN_ID=1.2.\0"), Says::Yes);
    assert_eq!(spares("FUGUE_OWN_ID=1.2.\0FUGUE_SPAWN_ID=1.2.4\0"), Says::No, "both");
    assert_eq!(spares("FUGUE_SPAWN_ID=1.2.4\0"), Says::No, "a vendor's");
    assert_eq!(spares("PATH=/bin\0"), Says::No, "neither");
    assert_eq!(spares("FUGUE_OWN_ID=9.2.\0"), Says::No, "of another host");
    assert_eq!(spares("FUGUE_OWN_ID=1.2.\0FUGUE_SPAWN_ID=9.2.4\0"), Says::Yes, "a vendor's mark of another host says nothing");
    assert_eq!(spared(&dir.0.join("nothing"), "1.2."), Says::No, "nothing to read");
    // A main thread that ended has no environment left: the other threads are asked.
    write(&dir.0.join("environ"), "");
    write(&dir.0.join("stat"), &stat_line(None));
    environment(&dir.0.join("task/2"), "FUGUE_OWN_ID=1.2.\0");
    assert_eq!(spared(&dir.0, "1.2."), Says::Yes, "read from a thread");
}

/// Between two programs a process has no environment yet, or one that a read did not get all of
/// (FUG-680): that is not an environment without a mark.
#[test]
fn an_environment_not_read_whole_is_not_judged() {
    let dir = TempDir::new();
    let told = |held: &str, length: Option<usize>| {
        write(&dir.0.join("environ"), held);
        write(&dir.0.join("stat"), &stat_line(length));
        (spared(&dir.0, "1.2."), crate::environ::marked(&dir.0, "FUGUE_SPAWN_ID=1.2.4"))
    };
    assert_eq!(told("", None), (Says::NotYet, Says::NotYet), "starting a program");
    // Copying the environment in: start and end are the same, as of one that holds nothing.
    write(&dir.0.join("stat"), &stat_fields(0, 4096, 4096));
    assert_eq!(spared(&dir.0, "1.2."), Says::NotYet, "not loaded yet");
    assert_eq!(told("", Some(40)), (Says::NotYet, Says::NotYet), "one was started between the open and the read");
    assert_eq!(told("PATH=/bin\0", Some(40)), (Says::NotYet, Says::NotYet), "cut short");
    assert_eq!(told("", Some(0)), (Says::No, Says::No), "a program that was given no environment");
    assert_eq!(told("FUGUE_SPAWN_ID=1.2.4\0", Some(40)), (Says::No, Says::Yes), "a mark that was seen tells");
}

/// A child of this test binary that a kill is asked about, and no other one: the answer about
/// every other child is no.
struct Asked(std::process::Child);

impl Asked {
    #[allow(clippy::disallowed_methods)]
    fn new() -> Self {
        Self(std::process::Command::new("sleep").arg("600").spawn().unwrap())
    }

    /// One read of a kill that is told `says` about it. `last` is the read at the end of the kill.
    fn round(&self, kill: &mut Kill, says: Says, last: bool) -> Option<bool> {
        let mine = PathBuf::from(format!("/proc/{}", self.0.id()));
        kill.deadline = Instant::now() + Duration::from_secs(if last { 0 } else { 3600 });
        kill.round(&Own::default(), &|of| if of == mine { says } else { Says::No })
    }

    fn assert_dies_by_kill(&mut self) {
        assert_eq!(self.0.wait().unwrap().signal(), Some(9));
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn one_that_cannot_be_asked_yet_keeps_the_kill_going_and_dies_only_at_the_end_of_an_exit() {
    let mut exit = Asked::new();
    let mut kill = Kill::new(true);
    for _ in 0..3 {
        let over = exit.round(&mut kill, Says::NotYet, false);
        assert_eq!((over, kill.quiet, kill.seen), (None, 0, None), "going on, not quiet, nothing killed");
    }
    assert_eq!(exit.round(&mut kill, Says::NotYet, true), Some(false));
    exit.assert_dies_by_kill();
    // Some(true): the read found none to kill.
    let stop = Asked::new();
    assert_eq!(stop.round(&mut Kill::new(false), Says::NotYet, true), Some(true), "a stop kills only what was seen");
}

#[test]
fn an_answer_stands_while_the_process_cannot_be_asked_again() {
    let spared = Asked::new();
    let mut kill = Kill::new(true);
    spared.round(&mut kill, Says::No, false);
    assert_eq!(spared.round(&mut kill, Says::NotYet, true), Some(true), "killed although it had answered");
}

#[test]
fn the_children_are_those_the_kernel_lists_for_every_thread() {
    let dir = TempDir::new();
    assert_eq!(listed_children(&dir.0), None, "no table");
    write(&dir.0.join("self/task/1/children"), "10 11 ");
    write(&dir.0.join("self/task/2/children"), "");
    let mut listed = listed_children(&dir.0).unwrap();
    listed.sort_unstable();
    assert_eq!(listed, [10, 11]);
    write(&dir.0.join("self/task/3/stat"), "a kernel that keeps no list");
    assert_eq!(listed_children(&dir.0), None);
}

/// A table with one leader, an orphan that carries the mark, that orphan's child and a stranger.
struct Marked(Mutex<Vec<Entry>>, Mutex<HashSet<i32>>);

fn marked() -> Arc<Marked> {
    let entries = vec![entry(10, 1), entry(20, 1), entry(21, 20), entry(30, 1)];
    Arc::new(Marked(Mutex::new(entries), Mutex::default()))
}

fn entry(pid: i32, ppid: i32) -> Entry {
    Entry { pid, ppid, pgid: pid, token: format!("t{pid}") }
}

impl Table for Marked {
    fn id(&self) -> String {
        "marked".to_owned()
    }

    fn scan(&self) -> io::Result<Vec<Entry>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        let found = self.0.lock().unwrap().iter().find(|entry| entry.pid == pid).map(|entry| entry.token.clone());
        found.ok_or(TokenError::NotLive)
    }

    fn inherited(&self, entry: &Entry, mark: &str) -> Claim {
        if mark == "m" && entry.pid == 20 && !self.moved(entry.pid) {
            Claim::Mine
        } else {
            Claim::Other
        }
    }

    fn moved(&self, pid: i32) -> bool {
        self.1.lock().unwrap().contains(&pid)
    }

    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("read on demand only")
    }
}

/// An orphan known by its mark is stopped with the tree, and is not let in as a member of it: a
/// mark can be copied.
#[test]
fn an_orphan_known_by_its_mark_is_stopped_with_the_tree_and_is_no_member() {
    let tracker = Tracker::new(10, "t10", marked(), false);
    tracker.mark.set("m".to_owned()).unwrap();
    tracker.snapshot().unwrap();
    let mut tracked: Vec<i32> = tracker.tracked().into_keys().collect();
    tracked.sort_unstable();
    assert_eq!(tracked, [10, 20, 21]);
    assert_eq!(tracker.owns(10).unwrap(), Some(true));
    assert_eq!(tracker.owns(20).unwrap(), Some(false));
    assert_eq!(tracker.owns(21).unwrap(), Some(false), "and so is what it started");
    assert!(tracker.has_live_descendants());
}

/// One that moved to a unit of its own after it was taken is no longer of the tree. Nothing here
/// signals: the numbers are not this test's processes.
#[test]
fn a_claimed_process_that_moved_away_is_not_counted() {
    let table = marked();
    let tracker = Tracker::new(10, "t10", table.clone(), false);
    tracker.mark.set("m".to_owned()).unwrap();
    tracker.snapshot().unwrap();
    assert!(tracker.has_live_descendants());
    table.1.lock().unwrap().extend([20, 21]);
    assert!(!tracker.has_live_descendants());
    assert_eq!(tracker.tracked().into_keys().collect::<Vec<_>>(), [10]);
}

/// Hands itself on while it is asked: 20 is gone by then, and 22 is what the next read lists.
/// With `for_ever` every read finds that the one it has is gone.
struct Handing {
    reads: Mutex<u32>,
    for_ever: bool,
}

impl Table for Handing {
    fn id(&self) -> String {
        "handing".to_owned()
    }

    fn scan(&self) -> io::Result<Vec<Entry>> {
        let mut reads = self.reads.lock().unwrap();
        *reads += 1;
        Ok(vec![entry(10, 1), entry(if *reads == 1 { 20 } else { 22 }, 1)])
    }

    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        (pid == 10 || pid == 22).then(|| format!("t{pid}")).ok_or(TokenError::NotLive)
    }

    fn inherited(&self, entry: &Entry, _mark: &str) -> Claim {
        match entry.pid {
            10 => Claim::Other,
            22 if !self.for_ever => Claim::Mine,
            _ => Claim::Gone,
        }
    }

    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("read on demand only")
    }
}

fn handing(for_ever: bool) -> Arc<Tracker> {
    let tracker = Tracker::new(10, "t10", Arc::new(Handing { reads: Mutex::new(0), for_ever }), false);
    tracker.mark.set("m".to_owned()).unwrap();
    tracker
}

#[test]
fn a_marked_process_that_hands_itself_on_is_found_by_another_read() {
    let tracker = handing(false);
    tracker.snapshot().unwrap();
    assert!(tracker.tracked().contains_key(&22));
}

/// Never seen to hold still, it may still run: the tree is not taken for gone.
#[test]
fn one_that_never_holds_still_keeps_the_tree_from_being_empty() {
    let tracker = handing(true);
    assert!(tracker.has_live_descendants());
    tracker.leader_exited.store(true, std::sync::atomic::Ordering::Release);
    assert!(!tracker.ended());
}
