#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::support::real_token;
use crate::{in_recorded_group, Identity};

/// A record of a leader says nothing once its pid is another process's, or its group is empty.
#[test]
fn a_recorded_group_is_told_apart_from_a_reused_pid() {
    // The command reads a pipe only this test holds, so it ends with the test.
    let script = "exec 3<&0; cat <&3 >/dev/null 2>&1 & echo $!; wait";
    let mut leader = Command::new("sh").args(["-c", script]).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(leader.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let command: i32 = line.trim().parse().unwrap();
    let pid = i32::try_from(leader.id()).unwrap();
    let recorded = |token: String| Identity { pid, start_token: token, scope_unit: String::new() };
    let ours = recorded(real_token(pid).unwrap());
    let myself = i32::try_from(std::process::id()).unwrap();
    assert_eq!(in_recorded_group(&ours, command).unwrap(), Some(true));
    assert_eq!(in_recorded_group(&ours, myself).unwrap(), Some(false));
    assert_eq!(in_recorded_group(&recorded("another start".to_owned()), command).unwrap(), None);
    let _input = leader.stdin.take();
    leader.kill().unwrap();
    leader.wait().unwrap();
    assert_eq!(in_recorded_group(&ours, command).unwrap(), Some(true), "the group outlives its leader");
    let nobody = Identity { pid: 2_147_483_600, start_token: "none".to_owned(), scope_unit: String::new() };
    assert_eq!(in_recorded_group(&nobody, command).unwrap(), None);
}
