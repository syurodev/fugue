//! The reads of one kill (FUG-680), each at a time the test gives, about a child of this test
//! binary and what the test says of it.

use std::io::{self, BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use fugue_platform::children::Own;
use rustix::process::{kill_process, Pid, Signal};

use super::round::{Kill, ASK_WAIT, KILL_WAIT, SETTLE};
use super::{spared, Says};

/// The one child a read of a kill is given: none of the tests running beside this one has its
/// children looked at, and the kernel's list, which can skip one while others end, is not read.
struct Asked(Child);

impl Asked {
    fn new() -> Self {
        Self::running(Command::new("sleep").arg("600"))
    }

    #[allow(clippy::disallowed_methods)]
    fn running(command: &mut Command) -> Self {
        Self(command.spawn().unwrap())
    }

    fn pid(&self) -> i32 {
        i32::try_from(self.0.id()).unwrap()
    }

    /// One read of `kill`, made at `at`, that is told `says` about it.
    fn round(&self, kill: &mut Kill, says: Says, at: Instant) -> Option<bool> {
        kill.read(vec![self.pid()], &Own::default(), &|_| says, at)
    }

    fn assert_runs(&mut self) {
        assert!(self.0.try_wait().unwrap().is_none(), "killed");
    }

    /// A read before this signalled it.
    fn assert_killed(&mut self) {
        // Ends one that was not signalled, which would else be waited for without end. One that
        // was is ending already, and takes no other signal.
        let _ = kill_process(Pid::from_raw(self.pid()).unwrap(), Signal::TERM);
        assert_eq!(self.0.wait().unwrap().signal(), Some(9), "it was not killed");
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn one_that_does_not_tell_is_asked_again_and_then_dies_at_an_exit() {
    let (start, mut child) = (Instant::now(), Asked::new());
    let mut exit = Kill::new(true, start);
    for at in [start, start + ASK_WAIT / 2, start + ASK_WAIT - Duration::from_millis(1)] {
        assert_eq!((child.round(&mut exit, Says::NotYet, at), exit.quiet, exit.seen), (None, 0, None), "going on, none killed");
    }
    assert_eq!(child.round(&mut exit, Says::NotYet, start + ASK_WAIT), None, "the kill goes on to what it leaves");
    assert_eq!(exit.seen, Some(start + ASK_WAIT));
    child.assert_killed();
}

/// Spawns under way can hold up the first read of an exit until its cap.
#[test]
fn the_last_read_of_an_exit_waits_for_none() {
    let (start, mut child) = (Instant::now(), Asked::new());
    let mut exit = Kill::new(true, start);
    assert_eq!(child.round(&mut exit, Says::NotYet, start + KILL_WAIT), Some(false));
    child.assert_killed();
}

#[test]
fn at_a_stop_one_that_never_tells_is_left_and_does_not_hold_the_kill() {
    let (start, mut child) = (Instant::now(), Asked::new());
    let mut stop = Kill::new(false, start);
    assert_eq!((child.round(&mut stop, Says::NotYet, start), stop.quiet), (None, 0), "asked again");
    // Reads that all lie before the cap.
    let over = (0..19).find_map(|read| child.round(&mut stop, Says::NotYet, start + ASK_WAIT + SETTLE * read));
    assert_eq!((over, stop.seen), (Some(true), None), "held up to its cap");
    child.assert_runs();
}

#[test]
fn an_answer_stands_while_the_process_cannot_be_asked_again() {
    let (start, mut child) = (Instant::now(), Asked::new());
    let mut exit = Kill::new(true, start);
    child.round(&mut exit, Says::No, start);
    assert_eq!(child.round(&mut exit, Says::NotYet, start + KILL_WAIT), Some(true));
    child.assert_runs();
}

/// A unit that could not be read, or that differed, is not an answer to keep: only what was said
/// of the environment is.
#[test]
fn what_the_unit_of_a_process_said_is_not_kept_as_its_answer() {
    let units: [fn(i32) -> Option<bool>; 2] = [|_| None, |_| Some(false)];
    for unit in units {
        let (start, mut child) = (Instant::now(), Asked::new());
        let mut exit = Kill::new(true, start);
        exit.beside = unit;
        child.round(&mut exit, Says::NotYet, start);
        exit.beside = |_| Some(true);
        child.round(&mut exit, Says::NotYet, start + ASK_WAIT);
        child.assert_killed();
    }
}

#[test]
fn one_whose_unit_cannot_be_read_dies_at_an_exit_unless_its_environment_spares_it() {
    let (start, unread) = (Instant::now(), |_| None);
    let kill = |unsure_die| {
        let mut kill = Kill::new(unsure_die, start);
        kill.beside = unread;
        kill
    };
    let (mut child, mut exit) = (Asked::new(), kill(true));
    assert_eq!((child.round(&mut exit, Says::Yes, start), exit.seen), (None, None), "asked again: it may have moved");
    child.round(&mut exit, Says::Yes, start + ASK_WAIT);
    child.assert_killed();
    let (mut child, mut stop) = (Asked::new(), kill(false));
    child.round(&mut stop, Says::Yes, start);
    child.round(&mut stop, Says::Yes, start + ASK_WAIT);
    child.assert_runs();
    let (mut child, mut exit) = (Asked::new(), kill(true));
    child.round(&mut exit, Says::No, start);
    child.round(&mut exit, Says::No, start + KILL_WAIT);
    child.assert_runs();
}

/// Undumpable, as `ssh-agent` makes itself: the system refuses its environment for good, so there
/// is nothing to ask again.
#[test]
fn an_environment_the_system_refuses_is_answered_at_once() {
    // Root is refused nothing.
    if rustix::process::getuid().is_root() {
        return;
    }
    let script = "import ctypes, time; ctypes.CDLL(None).prctl(4, 0); print(flush=True); time.sleep(600)";
    let mut refused = Asked::running(Command::new("python3").args(["-c", script]).stdout(Stdio::piped()));
    BufReader::new(refused.0.stdout.take().unwrap()).read_line(&mut String::new()).unwrap();
    let of = PathBuf::from(format!("/proc/{}", refused.pid()));
    assert_eq!(std::fs::read(of.join("environ")).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(spared(&of, "1.2."), Says::No);
    assert_eq!(crate::environ::marked(&of, "FUGUE_SPAWN_ID=1.2.4"), Says::No);
}
