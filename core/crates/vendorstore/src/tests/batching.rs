//! What bounds a batch, what reaches it and what an append that was taken still does.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::StatementStatus;

use super::*;
use crate::{refusal_of, Refusal};

const MIB: usize = 1 << 20;

#[tokio::test]
async fn a_batch_stops_taking_requests_at_its_plaintext_cap() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let held = fixture.hold_storage().await;
    let tasks: Vec<_> = (1..=12)
        .map(|at| {
            let vendor = Arc::clone(&fixture.vendor);
            tokio::spawn(async move { vendor.append("a", at, sealed(&vec![7; MIB])).await })
        })
        .collect();
    tokio::task::yield_now().await;
    held.release().await;
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(fixture.vendor.context.probe.commits(), 2);
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_oversized_payload_is_refused_without_waiting_for_the_writer() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let held = fixture.hold_storage().await;
    let large = || Some(Secret::new(vec![0; MIB + 1]));
    let mut content = item("i", "plan", ItemMetadata::default());
    content.item.as_mut().unwrap().content = large();
    let mut raw = item("i", "plan", ItemMetadata::default());
    raw.item.as_mut().unwrap().raw = large();
    for event in [Event { payload: large(), ..plain() }, content, raw] {
        let outcome = tokio::time::timeout(Duration::ZERO, fixture.vendor.append("a", 1, event)).await;
        assert_eq!(outcome.unwrap().unwrap_err().code(), Code::InvalidArgument);
    }
    held.release().await;
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_append_made_once_close_has_started_is_refused() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    {
        // Polled by hand: an await would let the writer task run and close its queue.
        let mut context = Context::from_waker(Waker::noop());
        let mut closing = pin!(fixture.vendor.close(DEADLINE));
        assert!(closing.as_mut().poll(&mut context).is_pending());
        let late = pin!(fixture.vendor.append("a", 1, plain())).poll(&mut context);
        let Poll::Ready(Err(refused)) = late else { panic!("not refused at once: {late:?}") };
        assert_eq!(refused.code(), Code::Unavailable);
        closing.await.unwrap();
    }
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events").await, ["a1"]);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_resume_of_a_closed_session_may_carry_sealed_content() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let close = Event { stop_proof: "proved".into(), ..Event::new("VendorSessionClosed") };
    assert_eq!(fixture.vendor.append("a", 1, close).await.unwrap(), 2);
    let resume = Event { state: "starting".into(), title: Secret::new("resumed".into()), ..sealed(b"resume body") };
    let resume = Event { kind: "VendorSessionStateChanged".into(), ..resume };
    assert_eq!(fixture.vendor.append("a", 2, resume).await.unwrap(), 3);
    let info = fixture.vendor.snapshot("a").await.unwrap();
    assert_eq!(info.state, "starting");
    assert_eq!(fixture.vendor.session_title(&info).await.unwrap().reveal(), "resumed");
    let events = fixture.vendor.events_since("a", 2, 10).await.unwrap();
    assert_eq!(fixture.vendor.open_payload("a", &events[0].payload_id).await.unwrap().reveal(), b"resume body");
    fixture.shutdown().await;
}

/// Both callers leave while the first request is being written: after both joined the batch.
#[tokio::test]
async fn a_request_whose_caller_leaves_after_it_joined_still_commits() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    fixture.session("b").await;
    let (entered, inside) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let mut entered = Some(entered);
    fixture.vendor.context.probe.set_key_hook(move || {
        if let Some(entered) = entered.take() {
            let _ = entered.send(());
            let _ = released.recv();
        }
    });
    let held = fixture.hold_storage().await;
    let callers = [("a", sealed(b"body")), ("b", plain())].map(|(session, event)| {
        let vendor = Arc::clone(&fixture.vendor);
        tokio::spawn(async move { vendor.append(session, 1, event).await })
    });
    tokio::task::yield_now().await;
    held.release().await;
    inside.await.unwrap();
    for caller in callers {
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
    }
    drop(release);
    assert_eq!(fixture.column("SELECT session_id || sequence FROM vendor_events ORDER BY 1").await, ["a1", "a2", "b1", "b2"]);
    assert_eq!(fixture.vendor.context.probe.commits(), 1);
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_lock_while_a_request_seals_is_reported_as_the_lock() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let vault = fixture.vault.clone();
    fixture.vendor.context.probe.set_key_hook(move || vault.lock());
    let refused = fixture.vendor.append("a", 1, sealed(b"secret")).await.unwrap_err();
    assert_eq!((refused.code(), refusal_of(&refused)), (Code::Unavailable, Some(Refusal::VaultLocked)));
    assert_eq!(fixture.column("SELECT session_id FROM vendor_payloads").await, Vec::<String>::new());
    fixture.shutdown().await;
}

/// A statement that was prepared once and reused counts every run; one prepared afresh counts none.
#[tokio::test]
async fn the_append_statements_are_prepared_once_and_reused() {
    use crate::{append, batch, changes, payload, project};

    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let pending = || ItemMetadata { status: "pending".into(), ..ItemMetadata::default() };
    let update = |id: &str| {
        let mut event = item(id, "tool_call", pending());
        event.kind = "TranscriptItemUpdated".into();
        event.item.as_mut().unwrap().revision = 1;
        event
    };
    let ready = || Event { state: "ready".into(), model: Some("m".into()), ..Event::new("VendorSessionStateChanged") };
    let end = |id: &str| Event { turn_id: id.into(), outcome: "completed".into(), ..Event::new("VendorTurnEnded") };
    let events = vec![
        turn("t"),
        turn("u"),
        end("t"),
        end("u"),
        item("i", "tool_call", pending()),
        item("j", "tool_call", pending()),
        update("i"),
        update("j"),
        ready(),
        ready(),
        sealed(b"one"),
        sealed(b"two"),
    ];
    fixture.vendor.append_batch("a", 1, events).await.unwrap();
    let statements = [
        (batch::SAVEPOINT, 1),
        (batch::RELEASE, 1),
        (append::ADVANCE, 12),
        (append::PURGE_BARRIER, 12),
        (append::INSERT_EVENT, 12),
        (project::INSERT_TURN, 2),
        (project::END_TURN, 2),
        (project::INSERT_ITEM, 2),
        (project::UPDATE_ITEM, 2),
        (project::PROJECT_COLUMNS, 2),
        (project::PROJECT_STATE, 2),
        (changes::RECORD, 2),
        (changes::PRUNE, 2),
        (payload::RESERVE, 2),
        (payload::SESSION_KEY, 2),
        (payload::INSERT_KEY, 1),
        (payload::INSERT_PAYLOAD, 2),
    ];
    let runs = fixture
        .store
        .call(move |conn| {
            Ok(statements.map(|(sql, at_least)| (sql, at_least, conn.prepare_cached(sql).unwrap().get_status(StatementStatus::Run))))
        })
        .await
        .unwrap();
    for (sql, at_least, run) in runs {
        assert!(run >= at_least, "{sql}: {run} runs");
    }
    fixture.shutdown().await;
}

#[tokio::test]
async fn an_append_gives_back_each_item_as_its_event_left_it() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("a").await;
    let status = |status: &str| ItemMetadata { status: status.into(), ..ItemMetadata::default() };
    let mut finished = item("call", "tool_call", status("succeeded"));
    "TranscriptItemUpdated".clone_into(&mut finished.kind);
    finished.item.as_mut().unwrap().revision = 1;
    let events = vec![turn("t"), item("call", "tool_call", status("running")), finished];
    let appended = fixture.vendor.append_items("a", 1, events).await.unwrap();
    assert_eq!(appended.sequence, 4);
    let left: Vec<_> = appended.items.iter().map(|row| (row.sequence, row.revision, row.metadata.status.as_str())).collect();
    assert_eq!(left, [(3, 1, "running"), (3, 2, "succeeded")]);
    assert_eq!(appended.items[1], fixture.vendor.stored_item("a", "call").await.unwrap());
    assert_eq!(fixture.vendor.context.probe.commits(), 1);
    // A refused one gives nothing and stores nothing.
    let events = vec![item("next", "tool_call", status("running")), turn("t")];
    assert!(fixture.vendor.append_items("a", 4, events).await.is_err());
    assert_eq!(refusal_of(&fixture.vendor.stored_item("a", "next").await.unwrap_err()), Some(Refusal::ItemNotFound));
    fixture.shutdown().await;
}
