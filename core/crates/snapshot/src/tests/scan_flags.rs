//! Each reason the secret scan did not cover a turn is told apart in the counts the host logs.

use std::time::Duration;

use super::stubs::config;
use super::{write, Fixture};
use crate::limits::Limits;
use crate::store::Config;
use crate::turns::TurnEnd;

async fn turn(fx: &Fixture, config: Config, data: &[u8]) -> TurnEnd {
    let (turns, _) = fx.turns_with(config).await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "added", data);
    turns.end("s", "t", Some(&id)).await
}

fn flags(end: &TurnEnd) -> (bool, bool, bool, bool, u64) {
    let left = &end.left;
    (left.scan_long_line, left.scan_byte_budget, left.scan_time_cap, left.scan_failed, left.binary_files)
}

/// One byte over the longest line that is read whole.
fn long() -> Vec<u8> {
    vec![b'x'; (1 << 20) + 1]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_line_the_byte_budget_and_a_binary_file_are_told_apart() {
    let small = Limits { scan_bytes: 4, ..Limits::default() };
    for (limits, data, want) in [
        (Limits::default(), long(), (true, false, false, false, 0)),
        (small.clone(), b"one\ntwo\n".to_vec(), (false, true, false, false, 0)),
        // Both at once: the line is cut and what is left of it is over the budget.
        (small, long(), (true, true, false, false, 0)),
        (Limits::default(), b"a\0b\n".to_vec(), (false, false, false, false, 1)),
    ] {
        let fx = Fixture::new();
        let end = turn(&fx, fx.config(limits).await, &data).await;
        assert_eq!(flags(&end), want, "{}", end.left);
        assert!(end.scan_incomplete);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_that_git_fails_is_told() {
    let fx = Fixture::new();
    // Only the scan asks for a patch without context.
    let config = config(&fx, Limits::default(), "*\" -U0 \"*) exit 1;;").await;
    let end = turn(&fx, config, b"line\n").await;
    assert_eq!(flags(&end), (false, false, false, true, 0), "{}", end.left);
    assert!(end.scan_incomplete);
}

/// Takes the whole turn cap, 5 s, since a git of its own process knows no paused clock.
#[tokio::test(flavor = "multi_thread")]
async fn a_scan_that_runs_past_the_time_cap_is_told() {
    let fx = Fixture::new();
    let limits = Limits { turn_cap: Duration::from_secs(5), ..Limits::default() };
    let config = config(&fx, limits, "*\" -U0 \"*) exec sleep 60;;").await;
    let end = turn(&fx, config, b"line\n").await;
    assert_eq!(flags(&end), (false, false, true, false, 0), "{}", end.left);
    assert!(end.scan_incomplete);
}
