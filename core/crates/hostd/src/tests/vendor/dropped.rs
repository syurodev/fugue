//! A record the host does not store is logged, by kind and reason (FUG-674).

use fugue_transcript::{Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::Observation;

use super::*;

const SAID: &str = "a banner nobody may read in a log";

fn notice(session: &str, turn: &str) -> Item {
    Item {
        id: format!("notice-{turn}"),
        session_id: session.to_owned(),
        turn_id: turn.to_owned(),
        kind: Kind::Notice,
        metadata: Some(Metadata::Notice(NoticeMetadata { level: "info".to_owned(), ..Default::default() })),
        content: Some(Content::Notice(NoticeContent { text: SAID.to_owned(), ..Default::default() })),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_record_with_no_turn_is_logged_by_kind() {
    let host = Host::start().await;
    let session = host.session().await;
    // One in a group, one with an observation that is handled alone.
    host.vendor.emit(Observation { records: vec![notice(&session, "")], ..Default::default() });
    let ended = vec!["agent-1".to_owned()];
    host.vendor.emit(Observation { records: vec![notice(&session, "")], ended_agents: ended, ..Default::default() });
    let turn = "vendor-aaaaaaaa-0000-4000-8000-000000000001";
    host.vendor.emit(Observation { records: vec![notice(&session, turn)], ..Default::default() });
    host.until(&session, |event| event.kind == "TranscriptItemRecorded").await;
    let log = host.log();
    assert_eq!(log.matches("vendor item dropped kind=notice reason=no_turn").count(), 2, "{log}");
    assert!(!log.contains(SAID), "{log}");
    host.stop().await;
}
