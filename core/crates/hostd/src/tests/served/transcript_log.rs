//! A refused transcript read leaves one line in the host log.

use fugue_proto::generated::fugue::transcript::v1 as pb;

use super::{Host, Setup};

/// The shape of the ids the host gives.
const SESSION: &str = "0197c1a0-0000-7000-8000-000000000001";

#[tokio::test]
async fn a_refused_read_is_logged_once_by_operation_code_and_session() {
    let host = Host::start(Setup::default()).await;
    let app = host.app().await;
    let rows = |session: &str| pb::TranscriptRowsRequest { session_id: session.to_owned(), ..Default::default() };
    assert!(app.transcript_rows(rows(SESSION)).await.is_err());
    let line = format!("transcript rpc refused operation=transcript_rows error_code=transcript.session_not_found session_id={SESSION}");
    assert_eq!(host.log().matches(&line).count(), 1, "{}", host.log());
    // What is not an id of the host's never reaches the log.
    assert!(app.transcript_rows(rows("canary-text-9c1f")).await.is_err());
    assert!(!host.log().contains("canary-text-9c1f"));
    assert_eq!(host.log().matches("transcript rpc refused").count(), 2);
    host.stop().await;
}
