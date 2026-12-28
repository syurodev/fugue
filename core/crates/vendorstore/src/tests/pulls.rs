//! The pull requests of a session: the cap, the order, what stands for them on a row, the purge and
//! the calls the one pass over a transcript reads.

use super::*;
use crate::{PullSummary, SessionPull, MAX_SESSION_PULLS};

fn link(number: i64) -> (String, i64) {
    ("acme/widgets".to_owned(), number)
}

fn said(number: i64, state: &str, additions: i64) -> SessionPull {
    SessionPull { repo: "acme/widgets".into(), number, state: state.into(), additions, deletions: 2 }
}

async fn numbers(fixture: &Fixture, session: &str) -> Vec<i64> {
    fixture.vendor.session_pulls(session).await.unwrap().iter().map(|pull| pull.number).collect()
}

#[tokio::test]
async fn a_session_keeps_each_request_once_up_to_the_cap_the_last_linked_first() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let vendor = &fixture.vendor;
    assert_eq!(vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(1), link(2)]).await.unwrap(), 2);
    assert_eq!(vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(2), link(3)]).await.unwrap(), 1);
    assert_eq!(numbers(&fixture, "s").await, [3, 2, 1]);
    let many: Vec<_> = (10..80).map(link).collect();
    assert_eq!(vendor.link_pulls(&fixture.vault.snapshot(), "s", many).await.unwrap(), MAX_SESSION_PULLS);
    assert_eq!(numbers(&fixture, "s").await, (48..80).rev().collect::<Vec<_>>(), "the newest are kept");
    assert_eq!(vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(500)]).await.unwrap(), 1);
    let held = numbers(&fixture, "s").await;
    assert_eq!((held.len(), held[0], held.contains(&48)), (MAX_SESSION_PULLS, 500, false), "the oldest made room");
    assert!(vendor.link_pulls(&fixture.vault.snapshot(), "none", vec![link(1)]).await.is_err(), "no such session");
    fixture.shutdown().await;
}

#[tokio::test]
async fn what_gh_said_is_recorded_for_every_session_and_one_state_stands_for_a_row() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    fixture.session("t").await;
    fixture.session("none").await;
    let vendor = &fixture.vendor;
    vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(1), link(2), link(3)]).await.unwrap();
    vendor.link_pulls(&fixture.vault.snapshot(), "t", vec![link(1)]).await.unwrap();
    let summary = |count, state: &str| Some(PullSummary { count, state: state.into() });
    let of = |session: &'static str| async move { vendor.pull_summaries().await.unwrap().remove(session) };
    assert_eq!(of("s").await, summary(3, ""));
    assert_eq!(of("none").await, None);

    assert!(vendor.record_pull(&fixture.vault.snapshot(), said(1, "closed", 5)).await.unwrap());
    assert!(!vendor.record_pull(&fixture.vault.snapshot(), said(1, "closed", 5)).await.unwrap(), "the same again changes nothing");
    assert_eq!(of("t").await, summary(1, "closed"), "one request is the same for all sessions");
    assert_eq!(of("s").await, summary(3, "closed"));
    vendor.record_pull(&fixture.vault.snapshot(), said(2, "merged", 0)).await.unwrap();
    assert_eq!(of("s").await, summary(3, "merged"));
    vendor.record_pull(&fixture.vault.snapshot(), said(3, "draft", 0)).await.unwrap();
    assert_eq!(of("s").await, summary(3, "draft"));
    vendor.record_pull(&fixture.vault.snapshot(), said(2, "open", 0)).await.unwrap();
    assert_eq!(of("s").await, summary(3, "open"));
    assert!(vendor.record_pull(&fixture.vault.snapshot(), said(2, "gone", 0)).await.is_err());

    vendor.purge_session("s").await.unwrap();
    assert_eq!(fixture.column("SELECT session_id FROM vendor_session_pulls").await, ["t"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_session_is_looked_through_once_and_only_its_finished_shell_calls_are_read() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let tool = |name: &str, status: &str| ItemMetadata { tool: name.into(), status: status.into(), ..ItemMetadata::default() };
    let events = vec![
        turn("t"),
        item("bash", "tool_call", tool("Bash", "succeeded")),
        item("read", "tool_call", tool("Read", "succeeded")),
        item("failed", "tool_call", tool("Bash", "failed")),
        item("codex", "tool_call", tool("commandExecution", "succeeded")),
    ];
    fixture.vendor.append_batch("s", 1, events).await.unwrap();
    let vendor = &fixture.vendor;
    let tools = ["Bash", "commandExecution"];
    let found = vendor.succeeded_calls("s", tools, i64::MAX, 10).await.unwrap();
    assert_eq!(found.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["codex", "bash"]);
    let older = vendor.succeeded_calls("s", tools, found[0].1, 10).await.unwrap();
    assert_eq!(older.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["bash"]);

    assert_eq!(vendor.unscanned_sessions(10).await.unwrap(), ["s"]);
    vendor.mark_scanned("s").await.unwrap();
    vendor.mark_scanned("s").await.unwrap();
    assert!(vendor.unscanned_sessions(10).await.unwrap().is_empty());

    let horizon = vendor.session_horizon().await.unwrap();
    for later in ["watched", "missed"] {
        fixture.session(later).await;
    }
    vendor.mark_scanned_above(horizon, vec!["missed".to_owned()]).await.unwrap();
    assert_eq!(vendor.unscanned_sessions(10).await.unwrap(), ["missed"]);
    fixture.shutdown().await;
}

/// Times as text do not sort by time: `.1Z` stands after the later `.15Z`.
#[tokio::test]
async fn the_order_of_linking_holds_whatever_the_times_read() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let vendor = &fixture.vendor;
    let first: Vec<_> = (1..=MAX_SESSION_PULLS as i64).map(link).collect();
    vendor.link_pulls(&fixture.vault.snapshot(), "s", first).await.unwrap();
    let times = "UPDATE vendor_session_pulls SET linked_at=CASE number WHEN 1 THEN '2026-01-01T00:00:00.1Z' \
                 ELSE '2026-01-01T00:00:00.15Z' END";
    assert!(fixture.execute(times).await);
    assert_eq!(numbers(&fixture, "s").await[0], MAX_SESSION_PULLS as i64);
    vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(100)]).await.unwrap();
    let held = numbers(&fixture, "s").await;
    assert_eq!((held[0], held.contains(&1), held.contains(&2)), (100, false, true));
    fixture.shutdown().await;
}

/// A write accepted before a lock is not committed after it, also once the vault is open again.
#[tokio::test]
async fn a_write_accepted_under_an_earlier_epoch_is_not_committed() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let vendor = &fixture.vendor;
    vendor.link_pulls(&fixture.vault.snapshot(), "s", vec![link(1)]).await.unwrap();
    let before = fixture.vault.snapshot();
    fixture.vault.lock();
    fixture.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    let at = || "2026-11-02T10:00:00Z".to_owned();
    assert!(vendor.link_pulls(&before, "s", vec![link(2)]).await.is_err());
    assert!(vendor.record_pull(&before, said(1, "open", 1)).await.is_err());
    assert!(vendor.add_candidates(&before, "s", vec![link(3)], at(), at()).await.is_err());
    let now = fixture.vault.snapshot();
    assert_eq!(vendor.add_candidates(&now, "s", vec![link(4)], at(), at()).await.unwrap(), 1);
    assert!(vendor.tried(&before, "s", "acme/widgets", 4, true, true).await.is_err());
    assert!(vendor.decide(&before, "s", "acme/widgets", 4, Some("acme/widgets".to_owned())).await.is_err());
    assert_eq!(numbers(&fixture, "s").await, [1]);
    assert_eq!(vendor.session_pulls("s").await.unwrap()[0].state, "");
    assert_eq!(vendor.candidates("s").await.unwrap().len(), 1);
    fixture.shutdown().await;
}
