//! The harness itself: a test that dies leaves no host behind.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use rustix::process::Pid;

use crate::support::{until, Home};
use crate::vendor::{alive, until_gone};

const REPORT: &str = "FUGUE_BLACK_BOX_REPORT";
const PANIC: &str = "FUGUE_BLACK_BOX_PANIC";

#[test]
#[ignore = "the test that dies in a_test_that_dies_leaves_no_host"]
fn the_test_that_dies() {
    let Some(report) = std::env::var_os(REPORT).map(PathBuf::from) else { return };
    let home = Home::new();
    let host = home.serve();
    let unfinished = report.with_extension("tmp");
    fs::write(&unfinished, format!("{}\n{}", host.proc.child.id(), home.path("").display())).unwrap();
    fs::rename(unfinished, report).unwrap();
    assert!(std::env::var_os(PANIC).is_none(), "as asked");
    // Killed long before; the bound is for a parent that died first.
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_test_that_dies_leaves_no_host() {
    for panics in [false, true] {
        let home = Home::new();
        let report = home.path("report");
        let mut test = Command::new(std::env::current_exe().unwrap());
        test.args(["parent::the_test_that_dies", "--exact", "--ignored"]).env(REPORT, &report);
        if panics {
            test.env(PANIC, "1");
        }
        let mut test = test.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        until("the test starts its host", || report.exists());
        let told = fs::read_to_string(&report).unwrap();
        let (pid, left) = told.split_once('\n').unwrap();
        let host = Pid::from_raw(pid.parse().unwrap()).unwrap();
        if !panics {
            assert!(alive(host));
            test.kill().unwrap();
        }
        assert!(!test.wait().unwrap().success());
        until_gone("the host of the dead test", host);
        // What a killed test could not remove itself.
        let _ = fs::remove_dir_all(left);
    }
}
