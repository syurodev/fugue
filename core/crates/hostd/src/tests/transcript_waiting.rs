//! A steered message the vendor has not taken is drawn after everything else, until it has its place (FUG-666).

use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_transcript::Kind;
use fugue_vendorstore::{Event as StoreEvent, Item, ItemMetadata};

use super::super::content;
use super::super::encode::encode;
use super::{rows_request, Host};

/// The message `id` of turn `t`, stored with `status`.
async fn message(host: &Host, expected: i64, id: &str, status: &str) -> i64 {
    let content = content::decode(Kind::UserMessage, br#"{"Text":"more"}"#).unwrap().unwrap();
    let metadata = ItemMetadata { origin: "user".to_owned(), status: status.to_owned(), ..ItemMetadata::default() };
    let item = Item {
        id: id.to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::UserMessage.as_str().to_owned(),
        content: Some(Secret::new(encode(&content).into_bytes())),
        metadata,
        ..Item::default()
    };
    let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
    host.service.store.append("s", expected, event).await.unwrap()
}

/// The ids of the items a rows answer draws, in row order, each with its sequence and its chips.
fn drawn(response: &pb::TranscriptRowsResponse) -> Vec<(String, u64, Vec<String>)> {
    let item = |id: &str| {
        let item = response.items.iter().find(|item| item.item_id == id).unwrap();
        let chips = item.spec.as_option().map(|spec| spec.chips.iter().map(|chip| chip.label.clone()).collect());
        (id.to_owned(), item.sequence, chips.unwrap_or_default())
    };
    response.rows.iter().filter(|row| !row.item_id.is_empty()).map(|row| item(&row.item_id)).collect()
}

#[tokio::test]
async fn a_waiting_message_is_drawn_last_until_it_has_its_place() {
    let host = Host::start().await;
    host.service.register_session("s").unwrap();
    let at = host.turn().await;
    let at = message(&host, at, "asked", "").await;
    // Said before the message is stored, as the actor says it.
    host.service.set_waiting("s", vec!["sent".to_owned()]);
    let at = message(&host, at, "sent", "awaiting_vendor").await;
    let at = host.item(at, "answer", Kind::AssistantMessage, r#"{"Text":"the story"}"#).await;
    let answer = u64::try_from(at).unwrap();
    let waiting = ("sent".to_owned(), 0, vec!["Waiting".to_owned()]);
    let rows = host.service.rows(&rows_request()).await.unwrap();
    assert_eq!(drawn(&rows)[1..], [("answer".to_owned(), answer, vec![]), waiting.clone()]);
    let again = host.service.rows(&pb::TranscriptRowsRequest { from_sequence: answer, ..rows_request() }).await.unwrap();
    assert_eq!(drawn(&again), drawn(&rows));

    let mut moved = StoreEvent { moves: true, ..StoreEvent::new("TranscriptItemUpdated") };
    let stored = host.service.store.stored_item("s", "sent").await.unwrap();
    let metadata = ItemMetadata { status: String::new(), ..stored.metadata };
    let (id, turn_id, kind, revision) = (stored.id, stored.turn_id, stored.kind, stored.revision);
    moved.item = Some(Item { metadata, id, turn_id, kind, revision, ..Item::default() });
    let at = host.service.store.append("s", at, moved).await.unwrap();
    let placed = host.service.rows(&rows_request()).await.unwrap();
    assert_eq!(drawn(&placed)[1..], [("answer".to_owned(), answer, vec![]), ("sent".to_owned(), u64::try_from(at).unwrap(), vec![])]);
    host.stop().await;
}

/// Only a read that reaches the newest item says which message still waits for an answer (FUG-711).
#[tokio::test]
async fn the_rows_say_which_message_still_waits() {
    let host = Host::start().await;
    host.service.register_session("s").unwrap();
    let at = host.turn().await;
    let at = message(&host, at, "asked", "").await;
    let marks =
        |response: pb::TranscriptRowsResponse| response.rows.iter().map(|row| (row.current_turn, row.unanswered)).collect::<Vec<_>>();
    assert_eq!(marks(host.service.rows(&rows_request()).await.unwrap()).last(), Some(&(true, true)));
    let older = pb::TranscriptRowsRequest { before_sequence: at + 1, ..rows_request() };
    host.item(at, "answer", Kind::AssistantMessage, r#"{"Text":"the story"}"#).await;
    assert!(marks(host.service.rows(&older).await.unwrap()).iter().all(|mark| *mark == (false, false)));
    host.stop().await;
}
