//! What the runtime asks of the turn snapshots, and what it does when they are slow.

use std::future::Future;
use std::sync::atomic::Ordering;

use fugue_transcript::{Content, Item, Kind, Metadata};
use fugue_vendor_contract::Observation;

use super::*;

/// Timers fire on whole milliseconds, rounded up.
const TICK: Duration = Duration::from_millis(2);
/// A turn the vendor opened by itself is named so.
const VENDOR: &str = "vendor-0197a3b0-0000-7000-8000-000000000001";

/// `what`, or a failure after a long real time: under a frozen clock no timer of the runtime ends
/// a wait that should have ended.
async fn in_time<T>(what: impl Future<Output = T>) -> T {
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    let late = tokio::task::spawn_blocking(move || waiting.recv_timeout(Duration::from_secs(20)));
    tokio::select! {
        biased;
        out = what => {
            drop(done);
            out
        }
        _ = late => panic!("the wait did not end"),
    }
}

fn answer(session: &str, turn: &str) -> Observation {
    let item = Item {
        id: "said-1".to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(Default::default())),
        content: Some(Content::AssistantMessage(fugue_transcript::AssistantMessageContent { text: "done".to_owned() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

async fn kinds(host: &Host, session: &str) -> Vec<(String, String)> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.into_iter().map(|item| (item.kind, item.metadata.status)).collect()
}

fn ends(journal: &[RecordedEvent]) -> usize {
    journal.iter().filter(|event| event.kind == "VendorTurnEnded").count()
}

fn diffs(kinds: &[(String, String)]) -> Vec<&str> {
    kinds.iter().filter(|(kind, _)| kind == "turn_diff").map(|(_, status)| status.as_str()).collect()
}

/// A session with a turn of Fugue's and one of the vendor's, both open.
async fn two_turns(host: &Host) -> String {
    *host.snapshots.baseline.lock().unwrap() = Some("b".to_owned());
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(answer(&session, VENDOR));
    host.until(&session, |event| event.kind == "TranscriptItemRecorded" && event.metadata.item_id == "said-1").await;
    session
}

#[tokio::test(flavor = "multi_thread")]
async fn the_snapshots_hear_of_a_session_and_its_turns() {
    let host = Host::start().await;
    *host.snapshots.baseline.lock().unwrap() = Some("b".to_owned());
    host.snapshots.finds_secret.store(true, Ordering::SeqCst);
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let turn = host.until(&session, of("VendorTurnStarted")).await.metadata.turn_id;
    host.vendor.emit(completed(&turn));
    host.until(&session, of("VendorTurnEnded")).await;
    host.service.close_command("close-1", &session).await.unwrap();
    host.until(&session, of("VendorSessionClosed")).await;
    let released = format!("release {session}");
    tokio::time::timeout(Duration::from_secs(30), async {
        while !host.snapshots.calls().contains(&released) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let asked = [format!("attach {session} repo"), "begin".to_owned(), format!("track {turn} repo"), format!("end {turn}"), released];
    assert_eq!(host.snapshots.calls(), asked);
    let recorded: Vec<String> = kinds(&host, &session).await.into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(recorded, ["user_message", "turn_diff", "notice"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_is_not_sent_releases_its_baseline() {
    let host = Host::start().await;
    *host.snapshots.baseline.lock().unwrap() = Some("b".to_owned());
    let session = host.session().await;
    host.snapshots.gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.snapshots.gate.entered.notified().await;
    host.data.vault.lock();
    host.snapshots.gate.release();
    assert!(sending.await.unwrap().is_err());
    assert_eq!(host.snapshots.calls().last().unwrap(), "discard b");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_whose_start_is_not_recorded_releases_its_baseline() {
    let host = Host::start().await;
    *host.snapshots.baseline.lock().unwrap() = Some("b".to_owned());
    let session = host.session().await;
    let fail = "CREATE TRIGGER no_turn BEFORE INSERT ON vendor_turns BEGIN SELECT RAISE(ABORT, 'no'); END";
    host.data.store.call(move |conn| conn.execute(fail, []).map_err(|err| db_error("arrange a failure", err))).await.unwrap();
    assert!(host.send("send-1", &session, "hello").await.is_err());
    assert!(host.snapshots.calls().contains(&"discard b".to_owned()), "{:?}", host.snapshots.calls());
    host.stop().await;
}

/// The clock never moves here: the wait ends by the stop or the close alone.
#[tokio::test]
async fn a_stop_or_a_close_ends_the_wait_for_the_baseline() {
    for way in ["stop", "close", "host stop"] {
        let host = Host::start().await;
        let session = host.session().await;
        let frozen = freeze_time();
        host.snapshots.gate.hold();
        let (service, id) = (Arc::clone(&host.service), session.clone());
        let sending = tokio::spawn(async move {
            let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
            service.send_command("send-1", message).await
        });
        host.snapshots.gate.entered.notified().await;
        let (service, id) = (Arc::clone(&host.service), session.clone());
        let ending = tokio::spawn(async move {
            match way {
                "stop" => drop(service.interrupt_command("stop-1", &id).await.unwrap()),
                "close" => drop(service.close_command("close-1", &id).await.unwrap()),
                _ => service.close(Duration::from_secs(10)).await,
            }
        });
        assert!(in_time(sending).await.unwrap().is_err(), "{way}");
        assert!(host.vendor.sent().is_empty(), "{way}");
        in_time(ending).await.unwrap();
        drop(frozen);
        tokio::time::resume();
        host.stop().await;
    }
}

/// The host does not wait for the difference of turns it is cutting short.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_stops_takes_no_end_snapshot() {
    let host = Host::start().await;
    let session = two_turns(&host).await;
    host.snapshots.end_gate.hold();
    host.service.close(Duration::from_secs(5)).await;
    let row = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!((row.state.as_str(), row.close_reason.as_str()), ("closed", "host_stop"));
    assert_eq!(ends(&host.journal(&session).await), 2);
    assert_eq!(diffs(&kinds(&host, &session).await), ["unavailable", "unavailable"]);
    let calls = host.snapshots.calls();
    assert!(!calls.iter().any(|call| call.starts_with("end ")), "{calls:?}");
    assert_eq!(calls.iter().filter(|call| *call == "discard b").count(), 2, "{calls:?}");
    host.stop().await;
}

/// Also one whose end is already being taken.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_stop_gives_up_an_end_snapshot_that_is_under_way() {
    let host = Host::start().await;
    *host.snapshots.baseline.lock().unwrap() = Some("b".to_owned());
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let turn = host.until(&session, of("VendorTurnStarted")).await.metadata.turn_id;
    host.snapshots.end_gate.hold();
    host.vendor.emit(completed(&turn));
    host.snapshots.end_gate.entered.notified().await;
    let stopped = tokio::time::timeout(Duration::from_secs(5), host.service.close(Duration::from_secs(30))).await;
    assert!(stopped.is_ok());
    assert_eq!(diffs(&kinds(&host, &session).await), ["unavailable"]);
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn the_turns_of_a_session_that_ends_share_one_deadline() {
    let host = Host::start().await;
    let session = two_turns(&host).await;
    let frozen = freeze_time();
    host.snapshots.end_gate.hold();
    host.vendor.crash();
    host.snapshots.end_gate.entered.notified().await;
    tokio::time::advance(deliver::SNAPSHOT_CAP + TICK).await;
    // Without one deadline the second turn would wait for the clock, which stands still.
    in_time(host.until(&session, of("VendorSessionClosed"))).await;
    assert_eq!(diffs(&kinds(&host, &session).await), ["unavailable", "unavailable"]);
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}
