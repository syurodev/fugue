//! What another agent sent is stored as a notice with its sender and its run, and read back as a row of its own
//! (FUG-677).

use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_transcript::{
    Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata, SubagentContent, SubagentMetadata, NOTICE_SUBAGENT_REPORT,
};
use fugue_vendor_contract::Observation;
use pb::transcript_row_spec::Detail;

use super::*;

fn report(session: &str, text: &str) -> Observation {
    let metadata = NoticeMetadata {
        level: "info".to_owned(),
        code: NOTICE_SUBAGENT_REPORT.to_owned(),
        run: "toolu_1".to_owned(),
        ..Default::default()
    };
    let content = NoticeContent { text: text.to_owned(), sender: "general-purpose".to_owned(), ..Default::default() };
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

async fn row(host: &Host, session: &str, id: &str) -> pb::TranscriptRowItem {
    host.until(session, |event| event.metadata.item_id == id).await;
    let request = pb::TranscriptRowsRequest { session_id: session.to_owned(), ..Default::default() };
    let response = host.transcripts.rows(&request).await.unwrap();
    response.items.into_iter().find(|item| item.item_id == id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_stored_whole_and_read_when_its_row_is_opened() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    // Past the preview of a detail, under the store's cap.
    let text = format!("{}END", "word ".repeat(8_000));
    host.vendor.emit(report(&session, &text));
    let item = row(&host, &session, "notice-p1").await;
    let Some(Detail::Report(shown)) = &item.spec.detail else { panic!("{:?}", item.spec.detail) };
    assert_eq!((shown.title.as_str(), shown.sender.as_str(), shown.run_id.as_str()), ("Subagent report", "general-purpose", "toolu_1"));
    assert!(item.spec.opens);
    assert!(item.message.as_option().is_none(), "a report reads as a message");
    let detail = host.transcripts.item_detail(&session, "notice-p1", true).await.unwrap();
    assert!(format!("{detail:?}").contains("word END"), "the end of the report is not read");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mark_of_a_sent_report_is_stored_with_the_run() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let metadata = SubagentMetadata { status: "succeeded".to_owned(), report_sent: "toolu_hb".to_owned(), ..Default::default() };
    let content = SubagentContent { name: "general-purpose".to_owned(), result: "RED".to_owned(), ..Default::default() };
    let run = Item {
        id: "toolu_1".to_owned(),
        session_id: session.clone(),
        turn_id: "turn-1".to_owned(),
        kind: Kind::Subagent,
        metadata: Some(Metadata::Subagent(metadata)),
        content: Some(Content::Subagent(content)),
        ..Item::default()
    };
    host.vendor.emit(Observation { records: vec![run], ..Default::default() });
    let item = row(&host, &session, "toolu_1").await;
    assert!(item.spec.status_line.contains("report sent as a message"), "{}", item.spec.status_line);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_arrives_while_the_vault_is_locked_leaves_a_row_that_says_so() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.data.vault.lock();
    host.vendor.emit(report(&session, "RED"));
    let item = row(&host, &session, "notice-p1").await;
    let Some(Detail::Report(shown)) = &item.spec.detail else { panic!("{:?}", item.spec.detail) };
    assert_eq!(shown.title, "A subagent's report was not kept because the vault was locked.");
    assert!(shown.sender.is_empty() && !item.spec.opens);
    host.stop().await;
}
