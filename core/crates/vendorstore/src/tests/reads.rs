//! The reads, their bounds and their indexes, recovery and the change journal.

use fugue_platform::errcode::Code;

use super::*;
use crate::read::{NEWEST, NEWEST_BEFORE, NEWEST_BETWEEN, NEWEST_FROM};
use crate::rows::{
    COMPACTABLE, NESTED_ITEMS, NESTED_UNDER, PARENT_CANDIDATES, SUBAGENT_ITEMS, UNSETTLED, UNSETTLED_CALLS, WAITING_MESSAGES,
};
use crate::{refusal_of, ChangeKind, Refusal, StoredItem};

fn ids(items: &[StoredItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

/// A turn, a subagent run with three nested calls and a plan.
async fn run_of_three(fixture: &Fixture) {
    fixture.session("s").await;
    let status = |status: &str, task: &str| ItemMetadata { status: status.into(), task_id: task.into(), ..ItemMetadata::default() };
    let events = vec![
        turn("t"),
        item("run", "subagent", status("running", "task")),
        item("one", "tool_call", status("succeeded", "task")),
        item("two", "tool_call", status("pending", "task")),
        item("three", "tool_call", status("running", "run")),
        item("plan", "plan", ItemMetadata { step_count: 2, ..ItemMetadata::default() }),
    ];
    fixture.vendor.append_batch("s", 1, events).await.unwrap();
}

#[tokio::test]
async fn transcript_reads_are_ranges_in_order() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    run_of_three(&fixture).await;
    let vendor = &fixture.vendor;
    assert_eq!(ids(&vendor.transcript("s", 0, 2).await.unwrap()), ["three", "plan"]);
    assert_eq!(ids(&vendor.transcript("s", 5, 2).await.unwrap()), ["run", "one"]);
    let read = vendor.reading(|reads| {
        let ranges = [reads.transcript_after("s", 4, 2)?, reads.transcript_range("s", 4, 6, 10)?, reads.transcript_range("s", 6, 0, 10)?];
        let starts = (reads.turn_start("s", "t")?, reads.turn_start("s", "none")?);
        Ok((ranges, starts, reads.parent_candidates("s", &["task".into(), "one".into()])?))
    });
    let ([after, bounded, open], starts, parents) = read.await.unwrap();
    assert_eq!([ids(&after), ids(&bounded), ids(&open)], [["two", "three"], ["one", "two"], ["three", "plan"]]);
    assert_eq!(starts, (Some(3), None));
    assert_eq!(ids(&parents), ["run", "one"]);
    assert_eq!(ids(&vendor.subagent_items("s", 5).await.unwrap()), ["run"]);
    assert_eq!(ids(&vendor.subagent_related("s", 3).await.unwrap()), ["one", "two", "three"]);
    let page = vendor.subagent_run("s", "run", 0, 2).await.unwrap().unwrap();
    assert_eq!((ids(&page.items), page.truncated), (vec!["run", "two", "three"], true));
    let older = vendor.subagent_run("s", "run", 5, 2).await.unwrap().unwrap();
    assert_eq!((ids(&older.items), older.truncated), (vec!["run", "one"], false));
    assert!(vendor.subagent_run("s", "one", 0, 2).await.unwrap().is_none());
    assert_eq!(ids(&vendor.unsettled_items("s").await.unwrap()), ["run", "two", "three"]);
    let (row, turns, open) = vendor.overview("s").await.unwrap();
    assert_eq!((row.last_sequence, turns.len(), ids(&open)), (7, 1, vec!["run", "two", "three"]));
    assert_eq!(vendor.latest_plan_item("s").await.unwrap().unwrap().0.id, "plan");

    for refused in [
        vendor.transcript("s", 0, 0).await.map(drop),
        vendor.transcript("s", 0, 1001).await.map(drop),
        vendor.reading(|reads| reads.transcript_after("s", -1, 1)).await.map(drop),
        vendor.reading(|reads| reads.transcript_range("s", 0, 0, 5001)).await.map(drop),
        vendor.events_since("s", 0, 1001).await.map(drop),
        vendor.reading(|reads| reads.parent_candidates("s", &vec![String::new(); 6001])).await.map(drop),
        vendor.subagent_related("s", 50_001).await.map(drop),
        vendor.subagent_items("s", 0).await.map(drop),
        vendor.session_changes_since(0, 0).await.map(drop),
    ] {
        assert_eq!(refused.unwrap_err().code(), Code::InvalidArgument);
    }
    assert_eq!(refusal_of(&vendor.stored_item("s", "none").await.unwrap_err()), Some(Refusal::ItemNotFound));
    assert_eq!(refusal_of(&vendor.snapshot("none").await.unwrap_err()), Some(Refusal::SessionNotFound));
    assert_eq!(refusal_of(&vendor.overview("none").await.unwrap_err()), Some(Refusal::SessionNotFound));
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_unsettled_calls_are_the_sessions_own_that_have_not_ended() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    run_of_three(&fixture).await;
    let status = |status: &str| ItemMetadata { status: status.into(), ..ItemMetadata::default() };
    let events = vec![
        item("done", "tool_call", status("succeeded")),
        item("waits", "tool_call", status("pending")),
        item("runs", "tool_call", status("running")),
    ];
    fixture.vendor.append_batch("s", 7, events).await.unwrap();
    // Those under a task id are the other read's.
    assert_eq!(ids(&fixture.vendor.unsettled_calls("s", 0).await.unwrap()), ["waits", "runs"]);
    // The call at the bound itself is settled already, the one after it is not.
    let at = fixture.vendor.stored_item("s", "waits").await.unwrap().sequence;
    assert_eq!(ids(&fixture.vendor.unsettled_calls("s", at - 1).await.unwrap()), ["waits", "runs"]);
    assert_eq!(ids(&fixture.vendor.unsettled_calls("s", at).await.unwrap()), ["runs"]);
    assert_eq!(ids(&fixture.vendor.unsettled_items("s").await.unwrap()), ["run", "two", "three"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn row_reads_use_their_indexes() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    for (statement, index) in [
        (NEWEST, "vendor_transcript_session_sequence"),
        (NEWEST_BEFORE, "vendor_transcript_session_sequence"),
        (NEWEST_FROM, "vendor_transcript_session_sequence"),
        (NEWEST_BETWEEN, "vendor_transcript_session_sequence"),
        (PARENT_CANDIDATES, "idx_vendor_items_task"),
        (NESTED_UNDER, "idx_vendor_items_task"),
        (SUBAGENT_ITEMS, "idx_vendor_items_subagents"),
        (NESTED_ITEMS, "idx_vendor_items_nested"),
        (UNSETTLED, "idx_vendor_items_nested"),
        (UNSETTLED_CALLS, "idx_vendor_items_tool_calls (session_id=? AND sequence>?)"),
        (WAITING_MESSAGES, "vendor_transcript_session_sequence (session_id=? AND sequence>?)"),
        (COMPACTABLE, "vendor_transcript_session_sequence (session_id=?)"),
    ] {
        let plan = fixture
            .store
            .call(move |conn| {
                let mut explain = conn.prepare(&format!("EXPLAIN QUERY PLAN {statement}")).unwrap();
                for at in 1..=explain.parameter_count() {
                    explain.raw_bind_parameter(at, "1").unwrap();
                }
                let mut rows = explain.raw_query();
                let mut plan = String::new();
                while let Some(row) = rows.next().unwrap() {
                    plan.push_str(&row.get::<_, String>(3).unwrap());
                    plan.push('\n');
                }
                Ok(plan)
            })
            .await
            .unwrap();
        assert!(plan.contains(index), "{statement}: {plan}");
    }
    fixture.shutdown().await;
}

#[tokio::test]
async fn recovery_detaches_and_reports_the_processes() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    for id in ["running", "closed", "idle"] {
        fixture.session(id).await;
    }
    let started = Event { process_pid: 41, process_start_token: "token".into(), state: "running".into(), ..plain() };
    fixture.vendor.append_batch("running", 1, vec![started, turn("t")]).await.unwrap();
    let close = Event { stop_proof: "unknown".into(), ..Event::new("VendorSessionClosed") };
    fixture.vendor.append("closed", 1, close).await.unwrap();
    let running_at = fixture.vendor.snapshot("running").await.unwrap().updated_at;
    let idle_at = fixture.vendor.snapshot("idle").await.unwrap().updated_at;
    fixture.clock.advance(Duration::from_secs(3600));
    let identities = fixture.vendor.recover().await.unwrap();
    // A start of the host is no activity: what was last done keeps its time.
    for (id, at) in [("running", &running_at), ("idle", &idle_at)] {
        assert_eq!(&fixture.vendor.snapshot(id).await.unwrap().updated_at, at, "{id}");
    }
    // Nor is a quiet event, and the next event of a person or of the vendor is.
    fixture.vendor.append("idle", 1, Event { quiet: true, ..plain() }).await.unwrap();
    assert_eq!(fixture.vendor.snapshot("idle").await.unwrap().updated_at, idle_at);
    fixture.vendor.append("idle", 2, plain()).await.unwrap();
    assert!(fixture.vendor.snapshot("idle").await.unwrap().updated_at > idle_at);
    let found: Vec<_> = identities.iter().map(|one| (one.session_id.as_str(), one.pid, one.closed_unproved)).collect();
    assert_eq!(found, [("closed", 0, true), ("running", 41, false)]);
    assert_eq!(fixture.vendor.snapshot("running").await.unwrap().state, "detached");
    assert_eq!(fixture.vendor.last_turn_outcome("running").await.unwrap(), "unknown");
    // A later start proves the stop: the close keeps its time.
    let closed_at = fixture.vendor.snapshot("closed").await.unwrap().updated_at;
    fixture.clock.advance(Duration::from_secs(8 * 86400));
    fixture.vendor.prove_closed_stop("closed").await.unwrap();
    let proved = fixture.vendor.snapshot("closed").await.unwrap();
    assert_eq!((proved.stop_proof.as_str(), proved.updated_at), ("proved", closed_at));
    // Only a resume reopens a closed session.
    let refused = fixture.vendor.append("closed", 2, plain()).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::SessionClosed));
    let refused = fixture.vendor.update_policy("closed", 0, "ask").await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::SessionClosed));
    let resume = Event { state: "starting".into(), ..Event::new("VendorSessionStateChanged") };
    assert_eq!(fixture.vendor.append("closed", 2, resume).await.unwrap(), 3);
    assert_eq!(fixture.vendor.list_sessions().await.unwrap().len(), 3);
    fixture.shutdown().await;
}

#[tokio::test]
async fn the_change_journal_is_bounded_and_a_stale_cursor_is_refused() {
    let dir = TempDir::new();
    let fixture = open(dir.path(), Config { change_retention: 3 }).await;
    for id in ["a", "b", "c"] {
        fixture.session(id).await;
    }
    let changes = fixture.vendor.session_changes_since(0, 10).await.unwrap();
    assert!(changes.iter().all(|change| change.kind == ChangeKind::Created));
    fixture.vendor.recover().await.unwrap();
    let (sessions, last) = fixture.vendor.session_list().await.unwrap();
    assert_eq!((sessions.len(), last), (3, 6));
    assert_eq!(fixture.vendor.command_revision("a").await.unwrap(), 4);
    let changes = fixture.vendor.session_changes_since(3, 10).await.unwrap();
    assert_eq!(changes.iter().map(|change| change.sequence).collect::<Vec<_>>(), [4, 5, 6]);
    let stale = fixture.vendor.session_changes_since(2, 10).await.unwrap_err();
    assert_eq!(refusal_of(&stale), Some(Refusal::ChangeCursorTooOld));
    fixture.shutdown().await;
}

#[test]
fn numbers_are_written_as_go_writes_them() {
    for (number, written) in
        [(1.0, "1"), (0.25, "0.25"), (1e-7, "1e-7"), (-2.5e-9, "-2.5e-9"), (1e21, "1e+21"), (1e20, "100000000000000000000")]
    {
        assert_eq!(crate::metadata::go_float(number).unwrap(), written);
    }
    assert!(crate::metadata::go_float(f64::NAN).is_err());
}

/// A cost the default JSON float parser reads back one unit off.
#[tokio::test]
async fn a_stored_cost_reads_back_exactly() {
    const COST: f64 = 1.140_863_999_999_999_9;
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let usage = item("u", "usage", ItemMetadata { cost: COST, ..ItemMetadata::default() });
    fixture.vendor.append_batch("a", 1, vec![turn("t"), usage]).await.unwrap();
    let stored = fixture.vendor.stored_item("a", "u").await.unwrap();
    assert_eq!(stored.metadata.cost.to_bits(), COST.to_bits());
    let events = fixture.vendor.events_since("a", 2, 1).await.unwrap();
    assert_eq!(events[0].metadata.item_metadata.as_ref().unwrap().cost.to_bits(), COST.to_bits());
    fixture.shutdown().await;
}
