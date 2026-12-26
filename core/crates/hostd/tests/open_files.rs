//! The host as a program: it raises its open file limit as it starts, and run as the launcher of a
//! child it becomes that program under the limit it is given.

use std::fs::{self, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fugue_platform::nofile::LAUNCH_ARG;

const HOSTD: &str = env!("CARGO_BIN_EXE_fugue-hostd");

#[test]
fn run_to_start_a_child_it_becomes_that_program_under_the_limit_given() {
    let output = Command::new(HOSTD)
        .args([LAUNCH_ARG, "200", "/bin/sh", "named", "-c", "echo \"$0\"; ulimit -Sn; echo \"$KEPT\""])
        .env_clear()
        .env("KEPT", "kept")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "named\n200\nkept\n");
    assert!(output.status.success());
}

#[test]
fn a_child_that_cannot_be_started_is_said_so_without_its_path() {
    let output = Command::new(HOSTD).args([LAUNCH_ARG, "200", "/nonexistent/private-name", "x"]).output().unwrap();
    assert_eq!(output.status.code(), Some(127));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("could not be started") && !said.contains("private-name"), "{said}");
}

#[test]
fn a_host_started_with_256_open_files_raises_its_limit() {
    let dir: PathBuf = std::env::temp_dir().join(format!("fgh-nf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    // The shell lowers the limit and becomes the host, with no launcher in between.
    let mut host = Command::new("/bin/sh")
        .args(["-c", "ulimit -Sn 256 && exec \"$0\" serve", HOSTD])
        .env_clear()
        .env("HOME", &dir)
        .env("SYNX_FUGUE_DATA_DIR", dir.join("data"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(dir.join("stderr")).unwrap())
        .spawn()
        .unwrap();
    let said = || {
        let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
        read("data/logs/host-1.log") + &read("stderr")
    };
    // The log is the one sign of it from outside: a guard against a hang, not a speed limit.
    let deadline = Instant::now() + Duration::from_secs(120);
    while !said().contains("open file limit raised from 256 to ") && host.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::park_timeout(Duration::from_millis(10));
    }
    #[cfg(target_os = "linux")]
    let limits = fs::read_to_string(format!("/proc/{}/limits", host.id())).unwrap_or_default();
    host.kill().unwrap();
    host.wait().unwrap();
    let said = said();
    assert!(said.contains("open file limit raised from 256 to "), "{said}");
    #[cfg(target_os = "linux")]
    {
        let soft = limits.lines().find_map(|line| line.strip_prefix("Max open files")?.split_whitespace().next()?.parse::<u64>().ok());
        assert!(soft.is_some_and(|soft| soft > 256), "{limits}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
