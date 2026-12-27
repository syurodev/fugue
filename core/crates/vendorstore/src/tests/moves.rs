//! A message that waited for the vendor takes the place where the vendor took it.

use super::*;
use crate::{refusal_of, Refusal, StoredItem};

fn ids(items: &[StoredItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

fn status(status: &str) -> ItemMetadata {
    ItemMetadata { origin: "user".into(), status: status.into(), ..ItemMetadata::default() }
}

/// The update that moves `id`, of revision 1, under `turn`.
fn moved(id: &str, kind: &str, turn: &str, metadata: ItemMetadata) -> Event {
    let mut event = Event::new("TranscriptItemUpdated");
    event.moves = true;
    let item = Item { id: id.into(), turn_id: turn.into(), kind: kind.into(), revision: 1, metadata, ..Item::default() };
    event.item = Some(item);
    event
}

#[tokio::test]
async fn a_waiting_message_moves_to_where_it_was_taken_with_what_it_holds() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let mut message = item("steer", "user_message", status("awaiting_vendor"));
    message.item.as_mut().unwrap().content = Some(Secret::new(br#"{"Text":"more"}"#.to_vec()));
    let tool = item("tool", "tool_call", ItemMetadata::default());
    let vendor = &fixture.vendor;
    vendor.append_batch("s", 1, vec![turn("t"), message, tool, turn("u")]).await.unwrap();
    assert_eq!(ids(&vendor.waiting_messages("s", 0).await.unwrap()), ["steer"]);
    let before = vendor.stored_item("s", "steer").await.unwrap();

    let at = vendor.append("s", 5, moved("steer", "user_message", "u", status(""))).await.unwrap();

    let after = vendor.stored_item("s", "steer").await.unwrap();
    assert_eq!((after.turn_id.as_str(), after.sequence, after.revision), ("u", at, 2));
    assert_eq!((&after.payload_id, &after.created_at), (&before.payload_id, &before.created_at));
    assert_eq!(after.metadata.status, "");
    assert_eq!(ids(&vendor.transcript("s", 0, 10).await.unwrap()), ["tool", "steer"]);
    assert!(vendor.waiting_messages("s", 0).await.unwrap().is_empty());
    // The revision it replaced is gone: a second move of it is refused and changes nothing.
    let again = vendor.append("s", at, moved("steer", "user_message", "t", status("awaiting_vendor"))).await;
    assert_eq!(refusal_of(&again.unwrap_err()), Some(Refusal::SequenceConflict));
    assert_eq!(vendor.stored_item("s", "steer").await.unwrap(), after);
}

#[tokio::test]
async fn only_a_user_message_moves_and_only_into_a_turn_the_session_has() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let events =
        vec![turn("t"), item("steer", "user_message", status("awaiting_vendor")), item("tool", "tool_call", ItemMetadata::default())];
    fixture.vendor.append_batch("s", 1, events).await.unwrap();
    let vendor = &fixture.vendor;
    let kept = vendor.stored_item("s", "steer").await.unwrap();

    assert!(vendor.append("s", 4, moved("tool", "tool_call", "t", ItemMetadata::default())).await.is_err());
    assert!(vendor.append("s", 4, moved("steer", "user_message", "no-such-turn", status(""))).await.is_err());
    assert!(vendor.append("s", 4, moved("steer", "user_message", "t", status("half"))).await.is_err());

    assert_eq!(vendor.stored_item("s", "steer").await.unwrap(), kept);
}
