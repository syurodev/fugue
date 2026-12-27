//! A login and a check under a host that adopts orphans (FUG-655): what they detach is the
//! host's own, so it outlives the command and a host exit. This test binary is the host.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::time::Duration;

use fugue_platform::children::stat;
use fugue_process::{Env, ProcessHost};
use fugue_vendor_contract::{run_command, start_login, Command};
use rustix::process::{kill_process, Pid, Signal};
use tokio_util::sync::CancellationToken;

/// Waited for a command that takes milliseconds. A stop that signalled what was detached, which
/// ignores `SIGINT`, would take 5 seconds more.
const AT_ONCE: Duration = Duration::from_secs(4);

/// Prints the pid of a `sleep` it detaches as `( setsid sleep & )` does.
const DETACHES: &str = r#"(setsid sleep 30 </dev/null >/dev/null 2>&1 & echo "$!")"#;

/// What a command of this test detached. Killed when the test ends.
struct Orphan(i32, u64);

impl Orphan {
    fn of(line: &str) -> Self {
        let pid = line.trim().parse().unwrap();
        Self(pid, stat(pid).unwrap().start)
    }

    fn runs(&self) -> bool {
        stat(self.0).is_ok_and(|now| now.start == self.1 && !now.zombie)
    }
}

impl Drop for Orphan {
    fn drop(&mut self) {
        if self.runs() {
            let _ = kill_process(Pid::from_raw(self.0).unwrap(), Signal::KILL);
        }
    }
}

fn command() -> Command {
    let path = std::env::var_os("PATH").unwrap_or_default();
    Command {
        name: "claude",
        path: "/bin/sh".into(),
        args: ["-c", DETACHES].map(OsString::from).to_vec(),
        env: [("PATH", path)].into_iter().collect::<Env>(),
        process_id: "fug655".to_owned(),
        ..Command::default()
    }
}

#[tokio::test]
async fn what_a_login_or_a_check_detaches_outlives_it_and_a_host_exit() {
    fugue_process::adopt_orphans().unwrap();
    // No periodic read: a sweep could catch the child while its parent still lives.
    let host = ProcessHost::unswept(std::env::var_os("PATH").unwrap_or_default(), |_| {});
    let cancel = CancellationToken::new();

    let checking = command();
    let check = run_command(&host, &checking, 1024, Duration::from_secs(30), &cancel);
    let checked = tokio::time::timeout(AT_ONCE, check).await.unwrap().unwrap();
    let of_check = Orphan::of(&checked.stdout);
    assert!(of_check.runs(), "stopped with the check");

    let login = async {
        let mut run = start_login(&host, &command()).await.unwrap();
        let line = run.next_line().await.unwrap();
        let orphan = Orphan::of(line.reveal());
        run.wait().await;
        run.stop(&cancel).await.unwrap();
        orphan
    };
    let of_login = tokio::time::timeout(AT_ONCE, login).await.unwrap();
    assert!(of_login.runs(), "stopped with the login");

    assert!(host.kill_now());
    assert!(of_check.runs() && of_login.runs(), "killed by a host exit");
}
