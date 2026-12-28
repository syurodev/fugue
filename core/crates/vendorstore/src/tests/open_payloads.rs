//! Several payloads opened in one store call, up to the bounds of a call.

use super::*;
use crate::reading::{OPEN_BYTES, OPEN_COUNT};

#[tokio::test]
async fn one_call_opens_up_to_its_bytes_and_ends_at_the_first_payload_it_cannot() {
    let dir = TempDir::new();
    let f = fixture(&dir).await;
    f.session("s").await;
    // Five of these reach the bytes of one call.
    let size = OPEN_BYTES / 5 + 1;
    let mut at = f.vendor.snapshot("s").await.unwrap().last_sequence;
    let started = Event { turn_id: "t".to_owned(), ..Event::new("VendorTurnStarted") };
    at = f.vendor.append("s", at, started).await.unwrap();
    for n in 0..7u8 {
        let item = Item {
            id: format!("i{n}"),
            turn_id: "t".to_owned(),
            kind: "assistant_message".to_owned(),
            content: Some(Secret::new(vec![b'a' + n; size])),
            ..Item::default()
        };
        let event = Event { item: Some(item), ..Event::new("TranscriptItemRecorded") };
        at = f.vendor.append("s", at, event).await.unwrap();
    }
    let ids: Vec<String> = f.vendor.transcript("s", 0, 10).await.unwrap().into_iter().map(|item| item.payload_id).collect();

    let first = f.vendor.open_payloads("s", ids.clone()).await.unwrap();
    let opened: Vec<u8> = first.into_iter().map(|plain| plain.unwrap().reveal()[0]).collect();
    assert_eq!(opened, b"abcde");

    let broken = vec![ids[0].clone(), "none".to_owned(), ids[1].clone()];
    let answered = f.vendor.open_payloads("s", broken).await.unwrap();
    assert_eq!(answered.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, false]);

    f.vault.lock();
    let locked = f.vendor.open_payloads("s", ids).await.unwrap();
    assert_eq!(locked.len(), 1);
    assert_eq!(locked[0].as_ref().err().and_then(crate::refusal_of), Some(crate::Refusal::VaultLocked));
    f.shutdown().await;
}

#[tokio::test]
async fn one_call_opens_no_more_payloads_than_its_count() {
    let dir = TempDir::new();
    let f = fixture(&dir).await;
    f.session("s").await;
    let mut at = f.vendor.snapshot("s").await.unwrap().last_sequence;
    let started = Event { turn_id: "t".to_owned(), ..Event::new("VendorTurnStarted") };
    at = f.vendor.append("s", at, started).await.unwrap();
    let item = Item {
        id: "i".to_owned(),
        turn_id: "t".to_owned(),
        kind: "assistant_message".to_owned(),
        content: Some(Secret::new(b"small".to_vec())),
        ..Item::default()
    };
    f.vendor.append("s", at, Event { item: Some(item), ..Event::new("TranscriptItemRecorded") }).await.unwrap();
    // One payload asked for again and again counts as that many.
    let id = f.vendor.stored_item("s", "i").await.unwrap().payload_id;
    let opened = f.vendor.open_payloads("s", vec![id; OPEN_COUNT + 1]).await.unwrap();
    assert_eq!((opened.len(), OPEN_COUNT), (1024, 1024));
    f.shutdown().await;
}
