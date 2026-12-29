//! What another agent sent is stored as a notice with its sender and its run, and read back as a row of its own
//! (FUG-677).

use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_transcript::{Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata, NOTICE_SUBAGENT_REPORT};
use fugue_vendor_contract::Observation;
use pb::transcript_row_spec::Detail;

use super::*;

fn report(session: &str) -> Observation {
    let metadata = NoticeMetadata {
        level: "info".to_owned(),
        code: NOTICE_SUBAGENT_REPORT.to_owned(),
        run: "toolu_1".to_owned(),
        ..Default::default()
    };
    let content = NoticeContent { text: "RED".to_owned(), sender: "general-purpose".to_owned(), ..Default::default() };
    let item = Item {
        id: "notice-p1".to_owned(),
        session_id: session.to_owned(),
        turn_id: "turn-1".to_owned(),
        kind: Kind::Notice,
        metadata: Some(Metadata::Notice(metadata)),
        content: Some(Content::Notice(content)),
        ..Item::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_stored_with_its_sender_and_run_and_read_back_as_its_row() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(report(&session));
    host.until(&session, |event| event.metadata.item_id == "notice-p1").await;
    let request = pb::TranscriptRowsRequest { session_id: session.clone(), ..Default::default() };
    let response = host.transcripts.rows(&request).await.unwrap();
    let item = response.items.into_iter().find(|item| item.item_id == "notice-p1").unwrap();
    let Some(Detail::Report(shown)) = &item.spec.detail else { panic!("{:?}", item.spec.detail) };
    assert_eq!((shown.title.as_str(), shown.sender.as_str()), ("Subagent report", "general-purpose"));
    assert_eq!((shown.text.as_str(), shown.run_id.as_str()), ("RED", "toolu_1"));
    assert!(item.message.as_option().is_none(), "a report reads as a message");
    host.stop().await;
}
