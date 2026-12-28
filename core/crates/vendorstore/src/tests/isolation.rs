//! Every read of a session returns that session's rows only, although its neighbours use the same
//! turn, item and task ids.

use fugue_platform::redact::Secret;

use super::*;
use crate::{StoredItem, TurnState};

const TURN: &str = "vendor-00000000-0000-4000-8000-000000000000";

/// The same turn and items in every session: a pending tool call nested under a running subagent,
/// and a plan. The content names the session.
fn rows(session: &str, origin: &str) -> Vec<Event> {
    let metadata = |status: &str, task: &str| ItemMetadata { status: status.into(), task_id: task.into(), ..ItemMetadata::default() };
    let events = [
        item("tool", "tool_call", metadata("pending", "sub")),
        item("sub", "subagent", metadata("running", "task")),
        item("plan", "plan", ItemMetadata::default()),
    ];
    let mut all = vec![Event { turn_origin: origin.into(), ..turn(TURN) }];
    for mut event in events {
        let item = event.item.as_mut().unwrap();
        item.turn_id = TURN.into();
        item.content = Some(Secret::new(session.as_bytes().to_vec()));
        all.push(event);
    }
    all
}

/// `padding` shifts the sequences, so that a row of another session cannot pass for one of these.
async fn fill(fixture: &Fixture, session: &str, origin: &str, padding: usize) {
    fixture.session(session).await;
    let mut events: Vec<Event> = std::iter::repeat_with(plain).take(padding).collect();
    events.extend(rows(session, origin));
    fixture.vendor.append_batch(session, 1, events).await.unwrap();
}

fn ids(items: &[StoredItem]) -> Vec<(&str, i64, &str)> {
    items.iter().map(|item| (item.id.as_str(), item.sequence, item.turn_origin.as_str())).collect()
}

const TOOL: (&str, i64, &str) = ("tool", 8, "fugue");
const SUB: (&str, i64, &str) = ("sub", 9, "fugue");
const PLAN: (&str, i64, &str) = ("plan", 10, "fugue");

#[tokio::test]
async fn reads_are_scoped_to_their_session() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    // One neighbour before and one after, in row order and in key order. The first has the lowest
    // sequences and the last the highest, and rows of one id do not end up side by side, where the
    // removal of repeats would hide them.
    fill(&fixture, "0", "vendor", 0).await;
    fill(&fixture, "a", "fugue", 5).await;
    let revision = fixture.vendor.command_revision("a").await.unwrap();
    fill(&fixture, "z", "vendor", 20).await;
    let ended = Event { turn_id: "zz".into(), outcome: "failed".into(), failure_code: "x".into(), ..Event::new("VendorTurnEnded") };
    let ready = Event { state: "ready".into(), ..Event::new("VendorSessionStateChanged") };
    fixture.vendor.append_batch("z", 25, vec![turn("zz"), ended, ready]).await.unwrap();
    let vendor = &fixture.vendor;
    let all = [TOOL, SUB, PLAN];

    let events = vendor.events_since("a", 0, 100).await.unwrap();
    let origins: Vec<_> = events.iter().map(|event| (event.sequence, event.turn_origin.as_str())).collect();
    assert_eq!(origins, [(1, ""), (2, ""), (3, ""), (4, ""), (5, ""), (6, ""), (7, "fugue"), (8, "fugue"), (9, "fugue"), (10, "fugue")]);
    assert_eq!(ids(&vendor.transcript("a", 0, 100).await.unwrap()), all);
    assert_eq!(ids(&vendor.transcript("a", 100, 100).await.unwrap()), all);
    let ranges = vendor.reading(|reads| {
        let after = reads.transcript_after("a", 0, 100)?;
        let open = reads.transcript_range("a", 1, 0, 100)?;
        let bounded = reads.transcript_range("a", 1, 100, 100)?;
        Ok((after, open, bounded, reads.turn_start("a", TURN)?))
    });
    let (after, open, bounded, start) = ranges.await.unwrap();
    assert_eq!([ids(&after), ids(&open), ids(&bounded)], [all, all, all]);
    assert_eq!(start, Some(8));
    assert_eq!(ids(&[vendor.stored_item("a", "tool").await.unwrap()]), [TOOL]);
    let (plan, content) = vendor.read_item("a", "plan").await.unwrap();
    assert_eq!((ids(&[plan])[0], content.unwrap().reveal().as_slice()), (PLAN, b"a".as_slice()));
    let (plan, content) = vendor.latest_plan_item("a").await.unwrap().unwrap();
    assert_eq!((ids(&[plan])[0], content.unwrap().reveal().as_slice()), (PLAN, b"a".as_slice()));
    let parents = vendor.reading(|reads| reads.parent_candidates("a", &["tool".into(), "task".into()])).await.unwrap();
    assert_eq!(ids(&parents), [TOOL, SUB]);
    assert_eq!(ids(&vendor.subagent_related("a", 100).await.unwrap()), [TOOL, SUB]);
    assert_eq!(ids(&vendor.subagent_run("a", "sub", 0, 100).await.unwrap().unwrap().items), [TOOL, SUB]);
    assert_eq!(ids(&vendor.subagent_items("a", 100).await.unwrap()), [SUB]);
    let mut unsettled = vendor.unsettled_items("a").await.unwrap();
    unsettled.sort_by_key(|item| item.sequence);
    assert_eq!(ids(&unsettled), [TOOL, SUB]);
    let running = TurnState { id: TURN.into(), origin: "fugue".into(), state: "running".into(), outcome: String::new() };
    let (info, turns, open) = vendor.overview("a").await.unwrap();
    assert_eq!((info.id.as_str(), info.last_sequence, turns), ("a", 10, vec![running.clone()]));
    assert_eq!(ids(&open), [TOOL, SUB]);
    assert_eq!(vendor.session_turns("a").await.unwrap(), [running]);
    assert_eq!(vendor.last_turn_outcome("a").await.unwrap(), "");
    assert_eq!(vendor.command_revision("a").await.unwrap(), revision);

    // Another session cannot open the payload: it is not found, before any key is tried.
    let stored = vendor.stored_item("a", "tool").await.unwrap();
    for other in ["0", "z"] {
        let refused = vendor.open_payload(other, &stored.payload_id).await.unwrap_err();
        assert!(refused.to_string().contains("read the payload"), "{refused}");
    }
    fixture.shutdown().await;
}
