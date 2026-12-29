//! Each reason the secret scan did not cover a turn is told apart in the counts the host logs.

use std::time::Duration;

use super::stubs::{config, Signal};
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

/// The clock is moved past the cap once git says it is in the scan.
#[tokio::test]
async fn a_scan_that_runs_past_the_time_cap_is_told() {
    let fx = Fixture::new();
    let signal = Signal::new(&fx.temp.0.join("scanning"));
    // Under the bound of one git command, so it is the turn's cap that ends the scan.
    let limits = Limits { turn_cap: Duration::from_secs(20), ..Limits::default() };
    let config = config(&fx, limits, "*\" -U0 \"*) echo >\"$T/scanning\"; exec sleep 60;;").await;
    let (turns, _) = fx.turns_with(config).await;
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    write(&fx.tree, "added", "line\n");
    let ending = tokio::spawn(async move { turns.end("s", "t", Some(&id)).await });
    signal.wait(1).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(21)).await;
    tokio::time::resume();
    let end = ending.await.unwrap();
    assert_eq!(flags(&end), (false, false, true, false, 0), "{}", end.left);
    assert!(end.scan_incomplete);
}
