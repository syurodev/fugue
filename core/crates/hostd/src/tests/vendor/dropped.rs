//! A record the host does not store is logged, by kind and reason (FUG-674).

use fugue_transcript::{AssistantMessageMetadata, Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::Observation;

use super::*;

/// A turn the vendor opened by itself is named so.
const VENDOR: &str = "vendor-aaaaaaaa-0000-4000-8000-000000000001";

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
    host.vendor.emit(Observation { records: vec![notice(&session, VENDOR)], ..Default::default() });
    host.until(&session, |event| event.kind == "TranscriptItemRecorded").await;
    let log = host.log();
    assert_eq!(log.matches("vendor item dropped kind=notice reason=no_turn").count(), 2, "{log}");
    assert!(!log.contains(SAID), "{log}");
    host.stop().await;
}

#[tokio::test]
async fn what_the_adapter_says_of_a_frame_is_logged() {
    let host = Host::start().await;
    let session = host.session().await;
    let line = "vendor frame not shown kind=user origin=none flags=";
    host.vendor.emit(Observation { diagnostics: vec![line.to_owned()], ..Default::default() });
    host.vendor.emit(Observation { records: vec![notice(&session, VENDOR)], ..Default::default() });
    host.until(&session, |event| event.kind == "TranscriptItemRecorded").await;
    assert_eq!(host.log().matches(line).count(), 1, "{}", host.log());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mark_the_vault_locked_out_on_its_way_to_the_store_is_logged() {
    let host = Host::start().await;
    let session = host.session().await;
    let mut mark = notice(&session, VENDOR);
    mark.kind = Kind::AssistantMessage;
    mark.metadata = Some(Metadata::AssistantMessage(AssistantMessageMetadata { cut_off: true, ..Default::default() }));
    mark.content = None;
    // The vault locks between the look that lets the turn open and the write.
    host.snapshots.gate.hold();
    host.vendor.emit(Observation { records: vec![mark], ..Default::default() });
    host.snapshots.gate.entered.notified().await;
    host.data.vault.lock();
    host.snapshots.gate.release();
    host.vendor.emit(completed(VENDOR));
    host.until(&session, of("VendorTurnEnded")).await;
    assert!(host.log().contains("vendor item dropped kind=assistant_message reason=vault_locked"), "{}", host.log());
    host.stop().await;
}
