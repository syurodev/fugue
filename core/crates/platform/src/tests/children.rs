use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rustix::io::Errno;

use super::{between_spawns, ended, list, listed_now, lock, parse, Listing, Own, Stat};

fn line(state: &str, threads: u32) -> String {
    format!("41 (a) b) (c) {state} 7 41 41 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 {threads} 0 1234 0 0")
}

#[test]
fn a_stat_line_is_read_behind_the_command_name() {
    assert_eq!(parse(&line("S", 1)), Some(Stat { ppid: 7, start: 1234, zombie: false }));
    assert!(parse(&line("Z", 1)).unwrap().zombie);
    assert!(!parse(&line("Z", 2)).unwrap().zombie, "only the main thread ended");
    assert_eq!(parse("41 (cat"), None);
}

/// A number that was given out again is not the child that was listed.
#[test]
fn a_listed_child_is_known_by_its_number_and_its_start() {
    let mut own = Own::default();
    own.add(10, 500);
    own.add(11, 0);
    assert!(own.holds(10, 500));
    assert!(!own.holds(10, 501));
    assert!(own.holds(11, 999), "an unknown start keeps the number");
    assert!(!own.holds(12, 500));
    own.prune(|pid| if pid == 10 { Ok(501) } else { Err(io::ErrorKind::NotFound.into()) });
    assert!(!own.holds(10, 500), "the number is another process's now");
    assert!(!own.holds(11, 999), "gone");
}

/// A read that fails for want of a descriptor says nothing of the child (FUG-655).
#[test]
fn a_child_that_cannot_be_read_stays_listed() {
    let mut own = Own::default();
    own.add(10, 500);
    own.add(11, 500);
    let failing = |pid: i32| Err(io::Error::from_raw_os_error(if pid == 10 { Errno::MFILE } else { Errno::SRCH }.raw_os_error()));
    own.prune(failing);
    assert!(own.holds(10, 500));
    assert!(!own.holds(11, 500), "no such process");
}

/// While a spawn has not listed its child, the list says nothing; the last one to finish says so.
#[test]
fn the_list_is_judged_only_with_no_spawn_under_way() {
    let told = Arc::new(AtomicUsize::new(0));
    let idle = Arc::clone(&told);
    let idle = Box::new(move || {
        idle.fetch_add(1, Ordering::Relaxed);
    });
    let mut listing = Listing { own: Own::default(), under_way: 0, mark: String::new(), idle };
    listing.enter();
    listing.enter();
    assert!(listing.complete().is_none());
    listing.leave();
    assert!(listing.complete().is_none() && told.load(Ordering::Relaxed) == 0);
    listing.leave();
    assert!(listing.complete().is_some() && told.load(Ordering::Relaxed) == 1);
}

/// The stop of a tree looks at what is listed also while a spawn hangs.
#[test]
fn a_look_at_what_is_listed_waits_for_no_spawn() {
    list(String::new(), || {}, |_| {});
    lock().as_mut().unwrap().enter();
    let seen = (listed_now(|_| ()), between_spawns(Duration::ZERO, |_| ()));
    lock().as_mut().unwrap().leave();
    assert_eq!(seen, (Some(()), None));
}

#[test]
fn a_process_that_is_ending_is_told_from_one_that_runs() {
    let dir = std::env::temp_dir().join(format!("fugue-ended-{}", std::process::id()));
    let write = |pid: i32, state: &str, threads: u64, memory: u64| {
        std::fs::create_dir_all(dir.join(pid.to_string())).unwrap();
        let line = format!("{pid} (a) {state} 7 41 41 0 -1 0 0 0 0 0 0 0 0 0 20 0 {threads} 0 1234 {memory} 0\n");
        std::fs::write(dir.join(format!("{pid}/stat")), line).unwrap();
    };
    write(1, "S", 1, 4096);
    write(2, "R", 1, 0);
    write(3, "Z", 1, 0);
    // The main thread alone ended: it reads as a zombie with no memory, and the process runs on.
    write(5, "Z", 2, 0);
    let found = [1, 2, 3, 4, 5].map(|pid| ended(&dir, pid));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found, [false, true, true, true, false], "running, leaving, ended, gone, one thread of two ended");
}
