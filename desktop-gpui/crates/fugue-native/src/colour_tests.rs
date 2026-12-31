//! The parent's side, with a shell in the child's place.

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use rustix::process::{test_kill_process, Pid};

use super::*;

/// Longer than anything here takes: only a test that is about to fail waits so long.
const AMPLE: Duration = Duration::from_secs(30);

fn program(script: &str, time_limit: Duration, limit_kb: u64, rest: Duration) -> Program {
    let arguments = vec!["-c".into(), script.into()];
    Program { path: "/bin/sh".into(), arguments, time_limit, limit_kb, rest, grace: GRACE }
}

fn start(program: Program) -> Colourer {
    let Ok(colourer) = Colourer::of(program) else { panic!("no thread") };
    colourer
}

fn colourer(script: &str, time_limit: Duration, limit_kb: u64, rest: Duration) -> Colourer {
    start(program(script, time_limit, limit_kb, rest))
}

/// Asks, and gives where the answer comes; `good` is what the taker says of it.
fn ask(colourer: &Colourer, request: Vec<u8>, good: bool) -> Receiver<Result<Vec<u8>, ColourStop>> {
    ask_until(colourer, request, good, Arc::default())
}

/// The same for a request that `dropped` says is no longer wanted.
fn ask_until(colourer: &Colourer, request: Vec<u8>, good: bool, dropped: Arc<AtomicBool>) -> Receiver<Result<Vec<u8>, ColourStop>> {
    let (send, answered) = channel();
    colourer.ask(Box::new(move || {
        let take: ColourAnswer = Box::new(move |answer| {
            let _ = send.send(answer);
            good
        });
        Some((request, take, dropped))
    }));
    answered
}

fn answer(colourer: &Colourer, request: &[u8]) -> Result<Vec<u8>, ColourStop> {
    let Ok(answer) = ask(colourer, request.to_vec(), true).recv_timeout(AMPLE) else { panic!("no answer") };
    answer
}

/// A child that says which process it is, then sends back what it gets.
fn echo(pids: &std::path::Path) -> String {
    format!("echo $$ >> '{}'; exec cat", pids.display())
}

fn pids(file: &std::path::Path) -> Vec<u32> {
    std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|line| line.parse().ok()).collect()
}

/// The process itself is no more: one that ended and was not reaped still counts.
fn gone(process: u32) -> bool {
    let Some(process) = i32::try_from(process).ok().and_then(Pid::from_raw) else { return false };
    let started = Instant::now();
    while test_kill_process(process).is_ok() {
        if started.elapsed() > AMPLE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn one_child_answers_file_after_file_and_has_no_environment() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("[ -z \"$HOME$USER\" ] || exit 1; {}", echo(&file));
    let colourer = colourer(&script, AMPLE, 1 << 30, AMPLE);
    assert_eq!(answer(&colourer, b"one"), Ok(b"one".to_vec()));
    assert_eq!(answer(&colourer, b"two"), Ok(b"two".to_vec()));
    assert_eq!(pids(&file).len(), 1);
}

#[test]
fn a_child_at_rest_is_ended_and_the_next_file_gets_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let colourer = colourer(&echo(&file), AMPLE, 1 << 30, Duration::from_millis(20));
    assert!(answer(&colourer, b"one").is_ok());
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
    assert!(answer(&colourer, b"two").is_ok());
    assert_eq!(pids(&file).len(), 2);
}

#[test]
fn an_answer_that_cannot_be_right_ends_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    // A rest longer than `gone` waits, so that the rest is not what ends it.
    let colourer = colourer(&echo(&file), AMPLE, 1 << 30, AMPLE * 10);
    assert!(ask(&colourer, b"one".to_vec(), false).recv_timeout(AMPLE).is_ok());
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
    assert!(answer(&colourer, b"two").is_ok());
}

#[test]
fn a_child_that_crashes_is_said_to_have_failed_and_a_new_one_is_not_tried_twice() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let colourer = colourer(&format!("echo $$ >> '{}'; exit 3", file.display()), AMPLE, 1 << 30, AMPLE);
    assert_eq!(answer(&colourer, b"one"), Err(ColourStop::Failed));
    assert_eq!(pids(&file).len(), 1);
}

/// As one that was killed while it waited for the next file.
#[test]
fn a_kept_child_that_has_ended_is_replaced_and_the_file_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    // Answers one frame of three bytes and ends.
    let colourer = colourer(&format!("echo $$ >> '{}'; exec head -c 7", file.display()), AMPLE, 1 << 30, AMPLE);
    assert_eq!(answer(&colourer, b"one"), Ok(b"one".to_vec()));
    assert_eq!(answer(&colourer, b"two"), Ok(b"two".to_vec()));
    assert_eq!(pids(&file).len(), 2);
}

#[test]
fn a_request_no_longer_wanted_ends_the_child_that_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("echo $$ >> '{}'; exec sleep 600", file.display());
    let colourer = colourer(&script, Duration::from_secs(600), 1 << 30, AMPLE * 10);
    let dropped = Arc::new(AtomicBool::new(false));
    let answered = ask_until(&colourer, b"one".to_vec(), true, dropped.clone());
    let started = Instant::now();
    while pids(&file).is_empty() {
        assert!(started.elapsed() < AMPLE);
        std::thread::sleep(Duration::from_millis(10));
    }
    dropped.store(true, Ordering::Relaxed);
    assert_eq!(answered.recv_timeout(AMPLE), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
}

/// Also when it takes no input and the pipe to it is full.
#[test]
fn a_late_child_is_killed_and_the_next_file_gets_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("echo $$ >> '{}'; exec sleep 600", file.display());
    let colourer = colourer(&script, Duration::from_millis(400), 1 << 30, AMPLE);
    assert_eq!(answer(&colourer, &vec![0; MAX_REQUEST]), Err(ColourStop::TooSlow));
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
    assert_eq!(answer(&colourer, b"two"), Err(ColourStop::TooSlow));
    assert_eq!(pids(&file).len(), 2);
}

#[test]
fn a_child_that_grows_past_its_bound_is_killed() {
    let colourer = colourer("a=x; while :; do a=$a$a; done", AMPLE, 64 * 1024, AMPLE);
    assert_eq!(answer(&colourer, b"one"), Err(ColourStop::TooMuchMemory));
}

#[test]
fn a_stop_ends_the_child_and_drops_what_waits() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("echo $$ >> '{}'; exec sleep 600", file.display());
    let colourer = colourer(&script, Duration::from_secs(600), 1 << 30, AMPLE);
    let running = ask(&colourer, b"one".to_vec(), true);
    let waiting = ask(&colourer, b"two".to_vec(), true);
    let started = Instant::now();
    while pids(&file).is_empty() {
        assert!(started.elapsed() < AMPLE);
        std::thread::sleep(Duration::from_millis(10));
    }
    colourer.stop();
    // Neither is answered: their takers are dropped.
    for dropped in [running, waiting] {
        assert_eq!(dropped.recv_timeout(AMPLE), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
    assert_eq!(pids(&file).len(), 1);
}

#[test]
fn a_frame_longer_than_allowed_is_not_read() {
    let mut framed = Vec::new();
    assert!(write_frame(&mut framed, b"abcd").is_ok());
    assert_eq!(read_frame(&mut framed.as_slice(), 4).ok(), Some(b"abcd".to_vec()));
    assert!(read_frame(&mut framed.as_slice(), 3).is_err());
}

#[test]
fn a_job_that_panics_does_not_end_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let colourer = colourer(&echo(&dir.path().join("pids")), AMPLE, 1 << 30, AMPLE);
    colourer.ask(Box::new(|| panic!("a job that goes wrong")));
    assert_eq!(answer(&colourer, b"one"), Ok(b"one".to_vec()));
}

/// As at the vault's lock: the child that waits for the next file still holds the last one.
#[test]
fn a_stop_ends_a_child_at_rest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let colourer = colourer(&echo(&file), AMPLE, 1 << 30, AMPLE * 10);
    assert!(answer(&colourer, b"one").is_ok());
    colourer.stop();
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
}

/// Only a child that failed is replaced: a text that is too slow or too large would be so again.
#[test]
fn a_kept_child_that_is_too_slow_or_too_large_is_not_tried_twice() {
    let cases = [
        ("exec sleep 600", Duration::from_secs(2), ColourStop::TooSlow),
        ("a=x; while :; do a=$a$a; done", AMPLE, ColourStop::TooMuchMemory),
    ];
    for (after, time_limit, stop) in cases {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pids");
        // Answers one frame of three bytes, so that it is kept.
        let script = format!("echo $$ >> '{}'; head -c 7; {after}", file.display());
        let colourer = colourer(&script, time_limit, 64 * 1024, AMPLE);
        assert_eq!(answer(&colourer, b"one"), Ok(b"one".to_vec()));
        assert_eq!(answer(&colourer, b"two"), Err(stop));
        assert_eq!(pids(&file).len(), 1);
    }
}

#[test]
fn a_read_that_ends_soon_is_not_ended_for_a_newer_text() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("echo $$ >> '{}'; sleep 0.1; exec cat", file.display());
    let colourer = start(Program { grace: AMPLE, ..program(&script, AMPLE, 1 << 30, AMPLE) });
    let dropped = Arc::new(AtomicBool::new(true));
    let answered = ask_until(&colourer, b"one".to_vec(), true, dropped);
    assert_eq!(answered.recv_timeout(AMPLE), Ok(Ok(b"one".to_vec())));
}

/// The vault's lock does not wait for a read to be old enough to end (`GRACE`).
#[test]
fn a_stop_ends_a_young_read_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!("echo $$ >> '{}'; exec sleep 600", file.display());
    let colourer = start(Program { grace: AMPLE * 10, ..program(&script, Duration::from_secs(600), 1 << 30, AMPLE * 10) });
    let answered = ask_until(&colourer, b"one".to_vec(), true, Arc::new(AtomicBool::new(true)));
    let started = Instant::now();
    while pids(&file).is_empty() {
        assert!(started.elapsed() < AMPLE);
        std::thread::sleep(Duration::from_millis(10));
    }
    colourer.stop();
    assert_eq!(answered.recv_timeout(AMPLE), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    assert!(pids(&file).first().is_some_and(|child| gone(*child)));
}
