//! A host that adopts orphans (FUG-655), for real: this test binary is the host. A test signals
//! only what its own fake vendor started and printed, or what it started itself.

#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::ffi::OsString;
use std::io;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use fugue_platform::children::{self, stat};
use fugue_process::{Env, LineReader, Options, OutputPipe, Process, ProcessHost, Reason, StopTimeouts};
use rustix::process::{getpgid, kill_process, Pid, Signal};
use tokio::sync::{Mutex, MutexGuard};
use tokio_util::sync::CancellationToken;

/// A forced exit kills everything this process adopted, so the tests take turns.
async fn adopting() -> (MutexGuard<'static, ()>, ProcessHost) {
    static TURN: Mutex<()> = Mutex::const_new(());
    static ADOPTED: OnceLock<()> = OnceLock::new();
    let turn = TURN.lock().await;
    ADOPTED.get_or_init(|| fugue_process::adopt_orphans().unwrap());
    // No periodic read: nothing here may depend on a sweep that was in time.
    (turn, ProcessHost::unswept(search_path(), |_| {}))
}

fn search_path() -> OsString {
    std::env::var_os("PATH").unwrap_or_default()
}

fn vendor(script: &str) -> Options {
    let argv = ["/bin/sh", "-c", script].map(OsString::from).to_vec();
    // The detached `sleep` of a shell ignores SIGINT, and nobody reads the pipes to their end: both
    // waits are short here.
    let short = Duration::from_millis(50);
    let timeouts = StopTimeouts { sigint: short, pipes: short, ..StopTimeouts::default() };
    let env = [("PATH", search_path())].into_iter().collect::<Env>();
    Options { argv, env, timeouts, claims_orphans: true, ..Options::default() }
}

/// Waits for what another process does. Reached only by a hang.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn running(pid: i32) -> bool {
    stat(pid).is_ok_and(|stat| !stat.zombie)
}

fn me() -> i32 {
    i32::try_from(std::process::id()).unwrap()
}

/// A process a vendor of this test detached. Killed when the test ends, however it ends.
struct Orphan {
    pid: i32,
    start: u64,
}

impl Orphan {
    fn kill(&self) {
        if stat(self.pid).is_ok_and(|now| now.start == self.start) {
            let _ = kill_process(Pid::from_raw(self.pid).unwrap(), Signal::KILL);
        }
    }
}

impl Drop for Orphan {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn line(lines: &mut LineReader<OutputPipe>) -> String {
    let read = tokio::time::timeout(Duration::from_secs(30), lines.read_line()).await.unwrap();
    String::from_utf8(read.unwrap()).unwrap().trim_end().to_owned()
}

/// A vendor that runs `( setsid <program> & )` once it is told to, after the host has taken it on,
/// so that only its parent's end could have shown the child to a read.
async fn detaching(host: &ProcessHost, program: &str) -> (Process, LineReader<OutputPipe>, Orphan) {
    detaching_of(host, program, true).await
}

async fn detaching_of(host: &ProcessHost, program: &str, claims_orphans: bool) -> (Process, LineReader<OutputPipe>, Orphan) {
    // The second line comes once the subshell, the parent of the child, has ended.
    let script = format!("read go; (setsid {program} >/dev/null 2>&1 </dev/null & echo \"$!\"); echo ENDED; read end");
    let process = host.spawn(Options { claims_orphans, ..vendor(&script) }).await.unwrap();
    let mut lines = process.take_stdout().unwrap();
    process.write_line(b"go").await.unwrap();
    let pid: i32 = line(&mut lines).await.parse().unwrap();
    assert_eq!(line(&mut lines).await, "ENDED");
    let orphan = Orphan { pid, start: stat(pid).unwrap().start };
    // Until its `setsid` it is in its vendor's group, where a stop reaches it anyway.
    until("the orphan to leave the group", || getpgid(Pid::from_raw(pid)).is_ok_and(|group| group.as_raw_nonzero().get() == pid)).await;
    assert_eq!(stat(pid).unwrap().ppid, me(), "handed to the host, not to init");
    (process, lines, orphan)
}

#[tokio::test]
async fn a_double_forked_child_is_refused_and_dies_with_its_session() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching(&host, "sleep 600").await;
    assert!(host.owns_pid(orphan.pid).unwrap(), "no client");
    assert!(!process.owns_pid(orphan.pid).unwrap(), "and not let in as a member of its session");
    program_started(orphan.pid, "sleep").await;
    let environ = std::fs::read(format!("/proc/{}/environ", orphan.pid)).unwrap();
    assert!(!String::from_utf8_lossy(&environ).contains("FUGUE_OWN_ID"), "a vendor's run carries no mark of the host's own");
    process.stop(&CancellationToken::new()).await;
    until("the orphan to end with its session", || !running(orphan.pid)).await;
}

/// Until it has started its program, `pid` is still the shell that forked it.
async fn program_started(pid: i32, name: &str) {
    let (comm, name) = (format!("/proc/{pid}/comm"), format!("{name}\n"));
    until("the program to be started", || std::fs::read_to_string(&comm).is_ok_and(|held| held == name)).await;
}

/// Its environment, once it holds nothing: until `env` has started the program it still carries
/// the vendor's.
async fn cleared(pid: i32) {
    let environ = format!("/proc/{pid}/environ");
    until("the environment to be cleared", || std::fs::read(&environ).is_ok_and(|held| held.is_empty())).await;
}

#[tokio::test]
async fn one_that_cleared_its_environment_is_refused_and_dies_on_a_forced_exit() {
    let (_turn, host) = adopting().await;
    let mut own = children::spawn(tokio::process::Command::new("sleep").arg("600").kill_on_drop(true)).unwrap();
    let (process, _lines, orphan) = detaching(&host, "env -i /bin/sleep 600").await;
    cleared(orphan.pid).await;
    process.stop(&CancellationToken::new()).await;
    assert!(running(orphan.pid), "no session can be told to be its own");
    assert!(host.owns_pid(orphan.pid).unwrap(), "no client all the same");
    host.kill_now();
    until("the orphan to die with the host", || !running(orphan.pid)).await;
    assert!(own.try_wait().unwrap().is_none(), "a child the host started itself is not adopted");
}

/// A login's browser that was not running is one of these.
#[tokio::test]
async fn what_a_hosts_own_command_leaves_is_refused_and_left_running() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching_of(&host, "sleep 600", false).await;
    program_started(orphan.pid, "sleep").await;
    let environ = std::fs::read(format!("/proc/{}/environ", orphan.pid)).unwrap();
    let environ = String::from_utf8_lossy(&environ);
    assert!(environ.contains("FUGUE_OWN_ID=") && !environ.contains("FUGUE_SPAWN_ID"));
    process.stop(&CancellationToken::new()).await;
    assert!(running(orphan.pid));
    assert!(host.owns_pid(orphan.pid).unwrap(), "no client");
    host.kill_now();
    assert!(running(orphan.pid));
}

/// What this host's own commands carry, forged: its pid and start are no secret.
fn own_mark() -> String {
    format!("FUGUE_OWN_ID={}.{}.", me(), stat(me()).unwrap().start)
}

/// A vendor's orphan that runs `env <change> <own mark> sleep`, once it does.
async fn forging(host: &ProcessHost, change: &str) -> (Process, LineReader<OutputPipe>, Orphan) {
    let (process, lines, orphan) = detaching(host, &format!("env {change} {} /bin/sleep 600", own_mark())).await;
    program_started(orphan.pid, "sleep").await;
    (process, lines, orphan)
}

#[tokio::test]
async fn with_both_marks_the_vendors_wins() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = forging(&host, "").await;
    assert!(fugue_process::kill_adopted());
    until("the orphan to die", || !running(orphan.pid)).await;
    process.stop(&CancellationToken::new()).await;
}

/// The documented limit: a vendor's command that takes the other mark outlives the host.
#[tokio::test]
async fn a_forged_mark_of_the_hosts_own_outlives_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = forging(&host, "-u FUGUE_SPAWN_ID").await;
    process.stop(&CancellationToken::new()).await;
    host.kill_now();
    assert!(running(orphan.pid));
    assert!(host.owns_pid(orphan.pid).unwrap(), "no client while this host lives");
}

/// What a killed process leaves behind is handed to the host in turn: the kill goes on until
/// nothing is left.
#[tokio::test]
async fn an_exit_kills_also_what_a_killed_process_leaves_behind() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching(&host, "/bin/sh -c 'env -i /bin/sleep 600 & wait'").await;
    let mut found = None;
    until("its child", || {
        let pids = std::fs::read_dir("/proc").unwrap().filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok());
        found = pids.into_iter().find(|pid| stat(*pid).is_ok_and(|now| now.ppid == orphan.pid));
        found.is_some()
    })
    .await;
    let child = found.unwrap();
    let child = Orphan { pid: child, start: stat(child).unwrap().start };
    cleared(child.pid).await;
    assert!(fugue_process::kill_adopted());
    until("both to die", || !running(orphan.pid) && !running(child.pid)).await;
    process.stop(&CancellationToken::new()).await;
}

/// A vendor's process that starts the next one in a session of its own and ends at once, over
/// and over. It ends by itself, so that a failed test leaves nothing.
async fn handing_on(host: &ProcessHost, name: &str) -> (Process, LineReader<OutputPipe>) {
    let next = r#"[ "$1" -gt 0 ] && setsid /bin/sh -c "$0" "$0" $(($1-1)) "$2" </dev/null >/dev/null 2>&1 &"#;
    let script = format!("read go; next='{next}'; /bin/sh -c \"$next\" \"$next\" 8000 {name}; echo ENDED; read end");
    let process = host.spawn(vendor(&script)).await.unwrap();
    let mut lines = process.take_stdout().unwrap();
    process.write_line(b"go").await.unwrap();
    assert_eq!(line(&mut lines).await, "ENDED");
    until("the chain to run", || generations(name) > 0).await;
    (process, lines)
}

fn generations(name: &str) -> usize {
    let entries = std::fs::read_dir("/proc").unwrap().flatten();
    let cmdline = |entry: std::fs::DirEntry| std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
    entries.map(cmdline).filter(|line| line.split(|byte| *byte == 0).any(|held| held == name.as_bytes())).count()
}

/// Looked at many times: one read can miss what hands itself on.
fn still_seen(name: &str) -> bool {
    (0..20).any(|_| generations(name) > 0)
}

#[tokio::test]
async fn one_that_hands_itself_on_ends_with_its_session() {
    let (_turn, host) = adopting().await;
    let name = format!("fug655-stop-{}", std::process::id());
    let (process, _lines) = handing_on(&host, &name).await;
    process.stop(&CancellationToken::new()).await;
    assert!(!still_seen(&name));
}

#[tokio::test]
async fn one_that_hands_itself_on_ends_with_a_forced_exit() {
    let (_turn, host) = adopting().await;
    let name = format!("fug655-exit-{}", std::process::id());
    let (process, _lines) = handing_on(&host, &name).await;
    assert!(fugue_process::kill_adopted());
    assert!(!still_seen(&name));
    process.stop(&CancellationToken::new()).await;
}

/// Its main thread ends and another runs on: it reads as a zombie with an empty environment.
const MAIN_ENDS: &str = "python3 -c 'import ctypes,threading,time; threading.Thread(target=time.sleep, args=(600,)).start(); ctypes.CDLL(None).pthread_exit(None)'";

/// Whether `pid` has one thread that ended, the main one, and one that runs.
fn half_ended(pid: i32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    status.contains("State:\tZ") && status.contains("Threads:\t2")
}

/// One that `claims_orphans` of a vendor or of the host's own command left, once its main thread
/// has ended.
async fn half_dead(host: &ProcessHost, claims_orphans: bool) -> (Process, LineReader<OutputPipe>, Orphan) {
    let detached = detaching_of(host, MAIN_ENDS, claims_orphans).await;
    until("its main thread to end", || half_ended(detached.2.pid)).await;
    detached
}

#[tokio::test]
async fn one_whose_main_thread_ended_dies_with_its_session() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = half_dead(&host, true).await;
    process.stop(&CancellationToken::new()).await;
    until("the orphan to end with its session", || !running(orphan.pid)).await;
}

#[tokio::test]
async fn one_whose_main_thread_ended_does_not_fail_the_stop_of_another_session() {
    let (_turn, host) = adopting().await;
    let (first, _lines, orphan) = half_dead(&host, true).await;
    let other = host.spawn(vendor("read end")).await.unwrap();
    let outcome = other.stop(&CancellationToken::new()).await;
    assert_ne!(outcome.proof.reason, Reason::GroupNotEmpty);
    assert!(half_ended(orphan.pid), "not the other session's");
    first.stop(&CancellationToken::new()).await;
}

#[tokio::test]
async fn one_of_the_hosts_own_whose_main_thread_ended_outlives_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = half_dead(&host, false).await;
    assert!(host.kill_now());
    assert!(half_ended(orphan.pid));
    process.stop(&CancellationToken::new()).await;
}

/// Seen under its vendor while its parent lived: known from then on, whatever it cleared.
#[tokio::test]
async fn one_seen_under_its_vendor_ends_with_its_session_without_its_mark() {
    let (_turn, host) = adopting().await;
    let held = r#"env -i /usr/bin/setsid /bin/sleep 600 >/dev/null 2>&1 </dev/null & echo "$!"; read hold"#;
    let script = format!("read go; sh -c '{held}'; echo ENDED; read end");
    let process = host.spawn(vendor(&script)).await.unwrap();
    let mut lines = process.take_stdout().unwrap();
    process.write_line(b"go").await.unwrap();
    let pid: i32 = line(&mut lines).await.parse().unwrap();
    let orphan = Orphan { pid, start: stat(pid).unwrap().start };
    until("the orphan to leave the group", || getpgid(Pid::from_raw(pid)).is_ok_and(|group| group.as_raw_nonzero().get() == pid)).await;
    cleared(pid).await;
    assert!(process.owns_pid(pid).unwrap(), "read while its parent lives");
    process.write_line(b"hold").await.unwrap();
    assert_eq!(line(&mut lines).await, "ENDED");
    until("the orphan to be handed to the host", || stat(pid).is_ok_and(|now| now.ppid == me())).await;
    process.stop(&CancellationToken::new()).await;
    until("the orphan to end with its session", || !running(orphan.pid)).await;
}

#[tokio::test]
async fn an_adopted_process_that_ended_is_reaped() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching(&host, "sleep 600").await;
    orphan.kill();
    until("the zombie to be reaped", || {
        stat(orphan.pid).map_or_else(|err| err.kind() == io::ErrorKind::NotFound, |now| now.start != orphan.start)
    })
    .await;
    process.stop(&CancellationToken::new()).await;
}

#[tokio::test]
async fn an_own_child_keeps_its_status() {
    let (_turn, host) = adopting().await;
    let mut own = children::spawn(tokio::process::Command::new("/bin/sh").args(["-c", "exit 7"])).unwrap();
    let pid = i32::try_from(own.id().unwrap()).unwrap();
    until("the child to end", || stat(pid).is_ok_and(|now| now.zombie)).await;
    fugue_process::reap_adopted();
    assert_eq!(own.wait().await.unwrap().code(), Some(7));
    for code in 1..=40 {
        let script = format!("(setsid true &); (setsid true &); (setsid true &); exit {code}");
        let process = host.spawn(vendor(&script)).await.unwrap();
        let exit = tokio::time::timeout(Duration::from_secs(30), process.wait()).await.unwrap().unwrap();
        assert_eq!(exit.code, Some(code));
        process.stop(&CancellationToken::new()).await;
    }
}

/// Starts one program after another, and so is again and again between two of them, where it
/// reads as having no environment (FUG-680). Its environment is large, which makes the copying of
/// it in, where start and end of it are still the same, a long part of that.
const STARTING: &str =
    r#"/bin/sh -c 'i=0; while [ $i -lt 2000 ]; do export V$i=x; i=$((i+1)); done; exec /bin/sh -c "$0" "$0"' 'exec /bin/sh -c "$0" "$0"'"#;

/// Waits until the program of `STARTING` has its large environment, and so calls `exec` over and
/// over.
async fn starting(pid: i32) {
    let environ = format!("/proc/{pid}/environ");
    until("the programs to start", || std::fs::read(&environ).is_ok_and(|held| String::from_utf8_lossy(&held).contains("V1999="))).await;
}

#[tokio::test]
async fn one_of_the_hosts_own_that_keeps_starting_programs_outlives_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching_of(&host, STARTING, false).await;
    starting(orphan.pid).await;
    // Each kill goes on reading it for 20 ms at least: many reads find it between two programs.
    for _ in 0..20 {
        assert!(fugue_process::kill_adopted());
        assert!(running(orphan.pid), "killed for an environment that was not there to be read");
    }
    process.stop(&CancellationToken::new()).await;
}

#[tokio::test]
async fn a_vendors_that_keeps_starting_programs_ends_with_an_exit() {
    let (_turn, host) = adopting().await;
    let (process, _lines, orphan) = detaching(&host, STARTING).await;
    starting(orphan.pid).await;
    assert!(fugue_process::kill_adopted());
    until("the orphan to die", || !running(orphan.pid)).await;
    process.stop(&CancellationToken::new()).await;
}
