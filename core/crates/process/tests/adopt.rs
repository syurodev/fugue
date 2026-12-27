//! A host that adopts orphans (FUG-655), for real: this test binary is the host. A test signals
//! only what its own fake vendor started and printed, or what it started itself.

#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::ffi::OsString;
use std::io;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use fugue_platform::children::{self, stat};
use fugue_process::{Env, LineReader, Options, OutputPipe, Process, ProcessHost, StopTimeouts};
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
    Options { argv, env: [("PATH", search_path())].into_iter().collect::<Env>(), timeouts, ..Options::default() }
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
    // The second line comes once the subshell, the parent of the child, has ended.
    let script = format!("read go; (setsid {program} >/dev/null 2>&1 </dev/null & echo \"$!\"); echo ENDED; read end");
    let process = host.spawn(vendor(&script)).await.unwrap();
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
    process.stop(&CancellationToken::new()).await;
    until("the orphan to end with its session", || !running(orphan.pid)).await;
}

#[tokio::test]
async fn one_that_cleared_its_environment_is_refused_and_dies_on_a_forced_exit() {
    let (_turn, host) = adopting().await;
    let mut own = children::spawn(tokio::process::Command::new("sleep").arg("600").kill_on_drop(true)).unwrap();
    let (process, _lines, orphan) = detaching(&host, "env -i /bin/sleep 600").await;
    // Until `env` has started the program it still carries the vendor's environment.
    let environ = format!("/proc/{}/environ", orphan.pid);
    until("the environment to be cleared", || std::fs::read(&environ).is_ok_and(|held| held.is_empty())).await;
    process.stop(&CancellationToken::new()).await;
    assert!(running(orphan.pid), "no session can be told to be its own");
    assert!(host.owns_pid(orphan.pid).unwrap(), "no client all the same");
    host.kill_now();
    until("the orphan to die with the host", || !running(orphan.pid)).await;
    assert!(own.try_wait().unwrap().is_none(), "a child the host started itself is not adopted");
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
