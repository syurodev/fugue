//! A path left out at both ends of a turn, and not touched between them, does not make the turn
//! partial. Each way it could have been touched, or could not be told, does.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::Clock;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

use super::{chmod, git, path_of, write, Fixture};
use crate::limits::{Limits, Skip, SkipReason};
use crate::repo::{Captured, Stamp};
use crate::store::Store;
use crate::turns::internals::honest;
use crate::turns::{TurnEnd, Turns};

const LIMIT: u64 = 64;
/// Longer than the step of file times that a stamp must be older than.
const SETTLE: Duration = Duration::from_secs(10);

/// A clock that can also go back.
struct Dial(Mutex<SystemTime>);

impl Dial {
    fn set(&self, to: SystemTime) {
        *self.0.lock().unwrap() = to;
    }
}

impl Clock for Dial {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
}

/// One turn over the fixture's tree. The clock stands `start` after now when it begins and `end`
/// after now when it ends.
async fn turn_at(fx: &Fixture, start: Duration, end: Duration, work: impl FnOnce()) -> TurnEnd {
    let limits = Limits { max_file_bytes: LIMIT, ..Limits::default() };
    let now = SystemTime::now();
    let clock = Arc::new(Dial(Mutex::new(now + start)));
    let ids = Arc::new(UuidV7::new(clock.clone(), Arc::new(OsRandom)));
    let turns = Turns::new(Store::new(fx.config(limits).await), ids, clock.clone());
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    work();
    clock.set(now + end);
    turns.end("s", "t", Some(&id)).await
}

async fn turn(fx: &Fixture, work: impl FnOnce()) -> TurnEnd {
    turn_at(fx, SETTLE, SETTLE, work).await
}

fn outcome(end: &TurnEnd) -> (&str, i64, bool) {
    (end.metadata.status.as_str(), end.content.as_ref().map_or(0, |c| c.skipped), end.scan_incomplete)
}

fn big(fill: char) -> String {
    fill.to_string().repeat(LIMIT as usize + 1)
}

/// Writes new bytes over old ones and puts the modification time back, as a program that hides its
/// write would.
fn rewrite_quietly(fx: &Fixture, rel: &str, data: &str) {
    let path = path_of(&fx.tree, rel.as_bytes());
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut file = OpenOptions::new().write(true).truncate(true).open(&path).unwrap();
    file.write_all(data.as_bytes()).unwrap();
    file.set_modified(before).unwrap();
}

/// A file too large to record, one with a name git refuses and, unless the tests run as root, one
/// that cannot be read. Returns whether the last one is there.
fn left_out_files(fx: &Fixture) -> bool {
    git(&fx.tree, &["init", "-q"]);
    write(&fx.tree, "small", "1\n");
    write(&fx.tree, "large", big('a'));
    write(&fx.tree, "git~1", "name git refuses\n");
    write(&fx.tree, "shut", "1\n");
    chmod(&path_of(&fx.tree, b"shut"), 0o000);
    let shut = File::open(path_of(&fx.tree, b"shut")).is_err();
    if !shut {
        std::fs::remove_file(path_of(&fx.tree, b"shut")).unwrap();
    }
    shut
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_turn_did_not_touch_leaves_it_complete_and_is_counted_apart() {
    let fx = Fixture::new();
    let shut = left_out_files(&fx);
    let end = turn(&fx, || write(&fx.tree, "small", "2\n")).await;
    assert_eq!(outcome(&end), (TURN_DIFF_COMPLETE, 0, false));
    assert_eq!(end.left.unchanged(), 2 + usize::from(shut));
    let unreadable = if shut { " unchanged_unreadable=1" } else { "" };
    assert_eq!(end.left.to_string(), format!(" unchanged_too_large=1{unreadable} unchanged_refused=1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_left_out_file_that_changed_counts_also_with_its_size_and_mtime_kept() {
    for rel in ["large", "git~1", "shut"] {
        let fx = Fixture::new();
        let shut = left_out_files(&fx);
        if rel == "shut" && !shut {
            continue;
        }
        let end = turn(&fx, || {
            let path = path_of(&fx.tree, rel.as_bytes());
            // Far above the step of the file times, so the change shows in them.
            std::thread::sleep(Duration::from_millis(50));
            if rel == "shut" {
                chmod(&path, 0o600);
                rewrite_quietly(&fx, rel, "2\n");
                chmod(&path, 0o000);
            } else {
                let length = std::fs::metadata(&path).unwrap().len();
                rewrite_quietly(&fx, rel, &"z".repeat(length as usize));
            }
        })
        .await;
        assert_eq!(outcome(&end), (TURN_DIFF_PARTIAL, 1, true), "{rel}: {}", end.left);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_left_out_file_that_the_turn_made_or_replaced_counts() {
    let fx = Fixture::new();
    write(&fx.tree, "large", big('a'));
    let end = turn(&fx, || {
        write(&fx.tree, "new", big('b'));
        write(&fx.tree, "other", big('c'));
        std::fs::rename(path_of(&fx.tree, b"other"), path_of(&fx.tree, b"large")).unwrap();
    })
    .await;
    assert_eq!(outcome(&end), (TURN_DIFF_PARTIAL, 2, true));
    assert_eq!(end.left.to_string(), " too_large=2");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_just_before_the_start_counts() {
    let fx = Fixture::new();
    write(&fx.tree, "large", big('a'));
    let end = turn_at(&fx, Duration::ZERO, SETTLE, || ()).await;
    assert_eq!(outcome(&end), (TURN_DIFF_PARTIAL, 1, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clock_that_went_back_during_the_turn_makes_every_left_out_file_count() {
    let fx = Fixture::new();
    write(&fx.tree, "large", big('a'));
    let end = turn_at(&fx, SETTLE, SETTLE - Duration::from_secs(1), || ()).await;
    assert_eq!(outcome(&end), (TURN_DIFF_PARTIAL, 1, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_is_not_looked_into_counts_although_nothing_changed() {
    let fx = Fixture::new();
    write(&fx.tree, "inner/f", "1\n");
    git(&fx.tree.join("inner"), &["init", "-q"]);
    let end = turn(&fx, || ()).await;
    assert_eq!(outcome(&end), (TURN_DIFF_PARTIAL, 1, true));
    assert_eq!(end.left.to_string(), " nested_repo=1");
}

const REASONS: [SkipReason; 6] =
    [SkipReason::TooLarge, SkipReason::NestedRepo, SkipReason::Excluded, SkipReason::Unreadable, SkipReason::Ignored, SkipReason::Refused];

fn stamp() -> Stamp {
    Stamp { dev: 1, ino: 2, size: 3, mtime: (100, 4), ctime: (100, 5) }
}

fn taken_with(reason: SkipReason, stamp: Option<Stamp>) -> Captured {
    Captured { skipped: vec![Skip { path: b"p".to_vec(), reason, bytes: 0 }], stamps: vec![stamp], ..Captured::default() }
}

fn counted(start: &Captured, end: &Captured, taken: Option<SystemTime>) -> usize {
    honest(Vec::new(), start, end, taken).1.counted()
}

#[test]
fn only_the_same_reason_and_the_same_stamp_do_not_count() {
    let taken = Some(UNIX_EPOCH + Duration::from_secs(1000));
    for reason in REASONS {
        let start = taken_with(reason, Some(stamp()));
        assert_eq!(counted(&start, &start, taken), 0, "{reason:?}");
        let other = [
            Stamp { dev: 9, ..stamp() },
            Stamp { ino: 9, ..stamp() },
            Stamp { size: 9, ..stamp() },
            Stamp { mtime: (100, 9), ..stamp() },
            Stamp { ctime: (100, 9), ..stamp() },
        ];
        for changed in other {
            assert_eq!(counted(&start, &taken_with(reason, Some(changed)), taken), 1, "{reason:?} {changed:?}");
        }
        assert_eq!(counted(&start, &taken_with(reason, None), taken), 1, "{reason:?}: nothing to tell at the end");
        assert_eq!(counted(&taken_with(reason, None), &start, taken), 1, "{reason:?}: nothing to tell at the start");
        assert_eq!(counted(&Captured::default(), &start, taken), 1, "{reason:?}: no start record");
        assert_eq!(counted(&start, &start, None), 1, "{reason:?}: a clock that went back");
        for another in REASONS.into_iter().filter(|another| *another != reason) {
            assert_eq!(counted(&start, &taken_with(another, Some(stamp())), taken), 1, "{reason:?} then {another:?}");
        }
    }
}

#[test]
fn a_stamp_is_settled_only_a_whole_step_after_its_change() {
    let at = |secs, nanos| UNIX_EPOCH + Duration::new(secs, nanos);
    assert!(!stamp().settled(at(99, 0)), "a time the clock has not reached");
    assert!(!stamp().settled(at(102, 5)));
    assert!(stamp().settled(at(102, 6)));
}
