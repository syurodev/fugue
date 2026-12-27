//! What adoption decides from the process table alone. The tests with a real adopting process are
//! in `tests/adopt.rs`, which is a process of its own.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

use fugue_platform::children::Stat;

use super::{climb, inherited};
use crate::sweep::Sweeper;
use crate::table::{Entry, Table, TokenError};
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
    write(&dir.0.join("7/environ"), "PATH=/bin\0FUGUE_SPAWN_ID=1.2.12\0TERM=dumb\0");
    assert!(inherited(&dir.0, 7, me, "1.2.12"));
    assert!(!inherited(&dir.0, 7, me, "1.2.1"), "the mark of another spawn");
    assert!(!inherited(&dir.0, 7, me + 1, "1.2.12"), "not handed to the host");
    assert!(!inherited(&dir.0, 8, me, "1.2.12"), "nothing to read");
    write(&dir.0.join("7/cgroup"), "0::/browser.scope\n");
    assert!(!inherited(&dir.0, 7, me, "1.2.12"), "moved to a unit of its own");
}

/// A table with one leader, an orphan that carries the mark, that orphan's child and a stranger.
struct Marked(Mutex<Vec<Entry>>);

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

    fn inherited(&self, entry: &Entry, mark: &str) -> bool {
        mark == "m" && entry.pid == 20
    }

    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        unreachable!("read on demand only")
    }
}

/// An orphan known by its mark is stopped with the tree, and is not let in as a member of it: a
/// mark can be copied.
#[test]
fn an_orphan_known_by_its_mark_is_stopped_with_the_tree_and_is_no_member() {
    let table = Arc::new(Marked(Mutex::new(vec![entry(10, 1), entry(20, 1), entry(21, 20), entry(30, 1)])));
    let tracker = Tracker::new(10, "t10", table, false);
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
