//! An answer whose session closes, or whose CLI exits, before it is finished.

use std::time::Duration;

use fugue_transcript::{Content, Item, Metadata};
use fugue_vendor_contract::{CloseReason, Events, Session};

use super::session::{input, open, until, Dir};
use crate::{ClaudeEvents, ClaudeSession};

/// `(id, text, cut off)` of every answer and thought the events still tell.
async fn answers(events: &mut ClaudeEvents) -> Vec<(String, String, bool)> {
    let mut told = Vec::new();
    while let Some(observation) = events.recv().await {
        told.extend(observation.records.iter().filter_map(answer));
    }
    told
}

fn answer(item: &Item) -> Option<(String, String, bool)> {
    let (text, cut) = match (&item.metadata, &item.content) {
        (Some(Metadata::AssistantMessage(meta)), Some(Content::AssistantMessage(content))) => (&content.text, meta.cut_off),
        (Some(Metadata::Reasoning(meta)), Some(Content::Reasoning(content))) => (&content.text, meta.cut_off),
        _ => return None,
    };
    Some((item.id.clone(), text.clone(), cut))
}

fn told(id: &str, text: &str) -> (String, String, bool) {
    (id.to_owned(), text.to_owned(), true)
}

/// A session of `scenario`, once the text of its answer streams.
async fn streaming(dir: &Dir, scenario: &str) -> (ClaudeSession, ClaudeEvents) {
    let (session, mut events) = open(dir, scenario).await;
    session.send(input("go")).await.unwrap();
    until(&mut events, |o| o.partial.as_ref().is_some_and(|p| p.text.as_str() == "hel")).await;
    (session, events)
}

#[tokio::test]
async fn a_closed_session_keeps_the_answer_as_far_as_the_cli_gave_it() {
    let dir = Dir::new();
    let (session, mut events) = streaming(&dir, "cut").await;
    session.close(CloseReason::UserRequest).await.unwrap();
    // The thought from the stream, the text from the CLI's own frame, each once.
    assert_eq!(answers(&mut events).await, [told("m1-thinking-1", "pondering"), told("m1-text-1", "hello wo")]);
}

#[tokio::test]
async fn a_closed_session_keeps_what_streamed_when_the_cli_gives_no_frame() {
    let dir = Dir::new();
    let (session, mut events) = streaming(&dir, "cut-mute").await;
    session.close(CloseReason::HostStop).await.unwrap();
    assert_eq!(answers(&mut events).await, [told("m1-thinking-1", "pondering"), told("m1-text-1", "hel")]);
}

#[tokio::test]
async fn a_cli_that_exits_mid_answer_leaves_the_answer() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "cut-exit").await;
    session.send(input("go")).await.unwrap();
    assert_eq!(answers(&mut events).await, [told("m1-thinking-1", "pondering"), told("m1-text-1", "hel")]);
    session.close(CloseReason::VendorExit).await.unwrap();
}

#[tokio::test]
async fn text_that_is_not_to_be_held_is_gone() {
    let dir = Dir::new();
    let (session, mut events) = streaming(&dir, "cut-mute").await;
    session.hold_text(false);
    session.close(CloseReason::UserRequest).await.unwrap();
    assert_eq!(answers(&mut events).await, []);
}

#[tokio::test]
async fn a_live_text_queued_before_a_lock_is_not_put_together_after_it() {
    let dir = Dir::new();
    let (session, mut events) = open(&dir, "cut-queued").await;
    session.send(input("go")).await.unwrap();
    // The line after the deltas is routed, so both wait in the queue.
    let routed = async {
        while session.permission_mode() != "plan" {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), routed).await.unwrap();
    session.hold_text(false);
    events.forget_text();
    session.close(CloseReason::UserRequest).await.unwrap();
    let mut live = Vec::new();
    while let Some(observation) = events.recv().await {
        live.extend(observation.partial.map(|partial| partial.text.to_string()));
    }
    assert_eq!(live, Vec::<String>::new());
}

#[tokio::test]
async fn a_lock_drops_an_answer_settled_and_not_read_yet() {
    let dir = Dir::new();
    let (session, mut events) = streaming(&dir, "cut-mute").await;
    session.close(CloseReason::UserRequest).await.unwrap();
    session.hold_text(false);
    session.hold_text(true);
    assert_eq!(answers(&mut events).await, []);
}
