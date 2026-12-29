//! A vendor session as the Go host stored it (`storage/testdata/go_written`): the session, the
//! items of its transcript and their sealed payloads.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

use super::*;

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");

#[tokio::test]
async fn a_session_the_go_host_ran_is_listed_and_its_items_open() {
    let dir = TempDir::new();
    let database = dir.path().join(fugue_storage::DB_FILE_NAME);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(database).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let fx = fixture(&dir).await;

    let sessions = fx.vendor.list_sessions().await.unwrap();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert_eq!((session.vendor.as_str(), session.state.as_str(), session.workspace_id.as_str()), ("claude", "closed", "contract-ws-1"));

    let items = fx.vendor.transcript(&session.id, 0, 100).await.unwrap();
    let mut texts = Vec::new();
    for item in &items {
        let (_, content) = fx.vendor.read_item(&session.id, &item.id).await.unwrap();
        if let Some(content) = content {
            texts.push((item.kind.clone(), String::from_utf8_lossy(content.reveal()).into_owned()));
        }
    }
    // What was sent, in the message that stored it.
    assert!(texts.iter().any(|(_, text)| text.contains("contract reply")), "{} items have content", texts.len());
    fx.shutdown().await;
}
