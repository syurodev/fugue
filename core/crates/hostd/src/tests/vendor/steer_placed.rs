//! Where a steered message stands: after what the vendor wrote before it took it, and what it says when it never
//! did or nobody knows (FUG-666).

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata};
use fugue_vendor_contract::{Observation, SteerReport, MAX_WAITING_STEERS};

use super::*;

/// An assistant text the vendor finished, under `turn`.
fn wrote(session: &str, turn: &str, id: &str) -> Observation {
    let item = Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::AssistantMessage,
        metadata: Some(Metadata::AssistantMessage(AssistantMessageMetadata::default())),
        content: Some(Content::AssistantMessage(AssistantMessageContent { text: id.to_owned() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

/// What the vendor says became of the message `token`.
fn became(token: &str, taken: Option<&str>) -> Observation {
    let report = SteerReport { token: token.to_owned(), taken: taken.map(str::to_owned) };
    Observation { steer: Some(report), ..Default::default() }
}

/// The messages of the transcript in their order, each as `name turn status`; a message of the person by its text.
async fn placed(host: &Host, session: &str) -> Vec<String> {
    let records = host.transcripts.records();
    let mut out = Vec::new();
    for item in records.transcript(session, 0, 100).await.unwrap() {
        let name = match item.kind.as_str() {
            "assistant_message" => item.id.clone(),
            "user_message" => {
                let content = records.read_item(session, &item.id).await.unwrap().1.unwrap();
                String::from_utf8(content.reveal().clone()).unwrap().split('"').nth(3).unwrap().to_owned()
            }
            _ => continue,
        };
        let turn = if item.turn_id.starts_with("vendor-") { "vendor" } else { item.turn_id.as_str() };
        out.push(format!("{name} {turn} {}", item.metadata.status).trim_end().to_owned());
    }
    out
}

/// Until the vendor's last word is stored.
async fn settled(host: &Host, session: &str, expected: &[&str]) {
    let mut topic = host.hub.subscribe(&format!("transcript:{session}"), None).await.unwrap();
    loop {
        let seen = placed(host, session).await;
        if seen == expected {
            return;
        }
        let woken = tokio::time::timeout(Duration::from_secs(30), topic.next()).await;
        assert!(woken.is_ok(), "{seen:?} is not {expected:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steered_message_waits_and_then_stands_where_the_vendor_took_it() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    assert_eq!(placed(&host, &session).await, ["hello turn-1", "more turn-1 awaiting_vendor"]);
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    host.vendor.emit(became("steer-1", Some("turn-1")));
    host.vendor.emit(wrote(&session, "turn-1", "after"));
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1", "after turn-1"]).await;
    // Said again, it moves nothing.
    host.vendor.emit(became("steer-1", None));
    host.vendor.emit(wrote(&session, "turn-1", "last"));
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1", "after turn-1", "last turn-1"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_taken_after_its_turn_stands_in_the_turn_that_answers_it() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "story"));
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let late = "vendor-11111111-1111-4111-8111-111111111111";
    host.vendor.emit(became("steer-1", Some(late)));
    host.vendor.emit(wrote(&session, late, "answer"));
    settled(&host, &session, &["hello turn-1", "story turn-1", "more vendor", "answer vendor"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_the_vendor_drops_is_not_delivered_and_one_it_never_takes_may_not_be() {
    let (host, session) = running().await;
    steer(&host, "steer-1", &session, "dropped").await.unwrap();
    steer(&host, "steer-2", &session, "closed on").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    host.vendor.emit(became("steer-1", None));
    let waits = "closed on turn-1 awaiting_vendor";
    settled(&host, &session, &["hello turn-1", waits, "text turn-1", "dropped turn-1 not_delivered"]).await;
    host.service.close_command("close-1", &session).await.unwrap();
    let after = ["hello turn-1", "text turn-1", "dropped turn-1 not_delivered", "closed on turn-1 delivery_unknown"];
    assert_eq!(placed(&host, &session).await, after);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_that_waited_when_the_host_died_may_not_be_delivered_after_the_resume() {
    let (host, session) = running().await;
    host.report_handle(&session).await;
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    // The fake records no process, so the start of the next host settles nothing and the resume does.
    let (host, _dead) = host.crashed().await;
    host.service.resume_command("resume-1", &session, host.target()).await.unwrap();
    settled(&host, &session, &["hello turn-1", "text turn-1", "more turn-1 delivery_unknown"]).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_of_a_session_held_back_may_not_be_delivered_and_no_longer_waits() {
    let host = Host::start().await;
    // A process no reap can read: the next host holds the session back.
    *host.vendor.pid.lock().unwrap() = fake::UNREAPABLE;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    steer(&host, "steer-1", &session, "more").await.unwrap();
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    settled(&host, &session, &["hello turn-1", "more turn-1 awaiting_vendor", "text turn-1"]).await;
    let (host, _dead) = host.crashed().await;
    assert_eq!(placed(&host, &session).await, ["hello turn-1", "text turn-1", "more turn-1 delivery_unknown"]);
    assert!(host.service.resume_command("resume-1", &session, host.target()).await.is_err(), "it is held back");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_past_the_most_that_may_wait_is_refused_and_none_is_given_up() {
    let (host, session) = running().await;
    for n in 0..MAX_WAITING_STEERS {
        steer(&host, &format!("steer-{n}"), &session, "more").await.unwrap();
    }
    let refused = steer(&host, "one-too-many", &session, "more").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::TOO_MANY_WAITING));
    assert_eq!(host.vendor.steered().len(), MAX_WAITING_STEERS);
    // The vendor takes the oldest, which is still followed, and there is room again.
    host.vendor.emit(became("steer-1", Some("turn-1")));
    host.vendor.emit(wrote(&session, "turn-1", "text"));
    loop {
        match steer(&host, "one-more", &session, "more").await {
            Ok(()) => break,
            Err(refused) => assert_eq!(refused.message(), failure::TOO_MANY_WAITING),
        }
        tokio::task::yield_now().await;
    }
    host.stop().await;
}
