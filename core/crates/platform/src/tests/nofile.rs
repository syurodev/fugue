//! The open file limit. Raising it changes the whole process, so that test runs itself again.

#![allow(clippy::disallowed_methods)]

use std::ffi::OsStr;

use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};

use super::*;

const CHILD: &str = "FUGUE_NOFILE_CHILD";

#[test]
fn the_limit_asked_for_is_the_hard_one_or_what_the_system_takes() {
    let of = |current, maximum| Rlimit { current, maximum };
    assert_eq!(target(&of(Some(256), None), Some(10_240)), Some(10_240));
    assert_eq!(target(&of(Some(1024), Some(524_288)), None), Some(524_288));
    assert_eq!(target(&of(Some(256), Some(4096)), Some(10_240)), Some(4096));
    assert_eq!(target(&of(Some(20_000), None), Some(10_240)), None, "a limit is never lowered");
    assert_eq!(target(&of(Some(4096), Some(4096)), None), None);
    assert_eq!(target(&of(None, None), Some(10_240)), None);
}

fn raised_host() {
    let limit = getrlimit(Resource::Nofile);
    setrlimit(Resource::Nofile, Rlimit { current: Some(256), ..limit }).unwrap();
    let (program, name) = (OsStr::new("/bin/sh"), OsStr::new("named"));
    assert_eq!(command(program, Some(name)).get_program(), program, "nothing was raised yet");

    let change = raise_for_host().unwrap().unwrap();
    assert_eq!(change.from, 256);
    assert!(change.to > 256, "{change:?}");
    assert_eq!(getrlimit(Resource::Nofile).current, Some(change.to));
    assert_eq!(raise_for_host().unwrap(), None);
    let child = command(program, Some(name));
    assert_eq!(child.get_program(), this_program().unwrap());
    assert_eq!(child.get_args().collect::<Vec<_>>(), [LAUNCH_ARG, "256", "/bin/sh", "named"]);
}

#[test]
fn a_host_that_raised_its_limit_starts_children_through_itself_with_the_old_one() {
    if std::env::var_os(CHILD).is_some() {
        raised_host();
        return;
    }
    let name = "nofile::tests::a_host_that_raised_its_limit_starts_children_through_itself_with_the_old_one";
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let said = [String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)].concat();
    assert!(output.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
fn a_launcher_that_is_gone_is_not_used() {
    let raised = Raised { launcher: "/nonexistent/fugue-hostd".into(), before: 256 };
    let child = made(Some(&raised), OsStr::new("/bin/sh"), OsStr::new("sh"));
    assert_eq!((child.get_program(), child.get_args().count()), (OsStr::new("/bin/sh"), 0));
}

#[test]
fn other_arguments_start_nothing() {
    assert!(launch([].into_iter()).is_none());
    assert!(launch(["serve".into(), LAUNCH_ARG.into()].into_iter()).is_none());
    // Without a limit and a program there is nothing to start.
    assert!(launch([LAUNCH_ARG.into()].into_iter()).is_some());
}
