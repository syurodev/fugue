//! The items the Go host stored (`storage/testdata/go_written`), read through the host's own
//! content decoder.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::Store;
use fugue_transcript::{
    AssistantMessageContent, Content, FileChangeContent, Kind, NoticeContent, PlanContent, ReasoningContent, SubagentContent,
    ToolCallContent, TurnDiffContent, TurnDiffFile, UserMessageContent,
};
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::{Config, VendorStore};

use super::content::decode;

const DATABASE: &[u8] = include_bytes!("../../../../../storage/testdata/go_written/database.fixture");

fn file(path: &str, change: &str, added: i64, removed: i64) -> TurnDiffFile {
    TurnDiffFile { path: path.into(), change: change.into(), added, removed }
}

/// The content of every item that has one, in the order of the session.
fn expected() -> Vec<Content> {
    vec![
        Content::UserMessage(UserMessageContent { text: "go written history of a session".into(), ..Default::default() }),
        Content::Reasoning(ReasoningContent { text: "weigh both ways".into() }),
        Content::AssistantMessage(AssistantMessageContent { text: "Looking at the files.".into() }),
        Content::ToolCall(ToolCallContent {
            title: "Bash".into(),
            input: "{\"command\":\"ls -la\",\"description\":\"list the files\"}".into(),
            output: "total 0".into(),
        }),
        Content::ToolCall(ToolCallContent {
            title: "Edit".into(),
            input: "{\"file_path\":\"notes.txt\",\"old_string\":\"one\",\"new_string\":\"uno\"}".into(),
            output: "updated".into(),
        }),
        Content::FileChange(FileChangeContent {
            path: "notes.txt".into(),
            diff: "diff --git a/notes.txt b/notes.txt\n--- a/notes.txt\n+++ b/notes.txt\n-one\n+uno\n".into(),
            ..Default::default()
        }),
        Content::Plan(PlanContent { steps: vec!["read the code".into(), "change it".into()] }),
        Content::Notice(NoticeContent { text: "user/tool_result".into(), ..Default::default() }),
        Content::Subagent(SubagentContent {
            name: "Explore".into(),
            description: "look around".into(),
            result: "two callers".into(),
            ..Default::default()
        }),
        Content::Notice(NoticeContent { text: "the disk is nearly full".into(), ..Default::default() }),
        Content::UserMessage(UserMessageContent { text: "contract ask cli-fixture".into(), ..Default::default() }),
        Content::UserMessage(UserMessageContent { text: "contract edit".into(), ..Default::default() }),
        Content::AssistantMessage(AssistantMessageContent { text: "edited".into() }),
        Content::TurnDiff(TurnDiffContent {
            files: vec![
                file("added.txt", "add", 1, 0),
                file("changed.txt", "modify", 1, 0),
                file("deleted.txt", "delete", 0, 1),
                file("deploy.cfg", "add", 1, 0),
            ],
            ..Default::default()
        }),
        Content::Notice(NoticeContent {
            text: "Possible secrets in lines added this turn: 1 in 1 files. Values are masked.\n- aws-access-key deploy.cfg:1 AKIA…WX\n"
                .into(),
            ..Default::default()
        }),
    ]
}

#[tokio::test]
async fn the_items_the_go_host_stored_decode() {
    let dir = std::env::temp_dir().join(format!("fugue-hostd-go-items-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("fugue.db")).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    let vault =
        Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
    vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();
    let vendor = VendorStore::new(Arc::clone(&store), vault, Arc::new(SystemClock), Arc::new(OsRandom), Config::default()).unwrap();

    let session = vendor.list_sessions().await.unwrap().remove(0);
    let mut decoded = Vec::new();
    for item in vendor.transcript(&session.id, 0, 100).await.unwrap() {
        let (_, content) = vendor.read_item(&session.id, &item.id).await.unwrap();
        if let Some(content) = content {
            decoded.push(decode(Kind::parse(&item.kind), content.reveal()).unwrap().unwrap());
        }
    }
    let want = expected();
    assert_eq!(decoded.len(), want.len());
    for (at, (read, want)) in decoded.iter().zip(&want).enumerate() {
        assert!(read == want, "item {at} of kind {:?} does not decode as stored", want.kind());
    }

    vendor.close(std::time::Duration::from_secs(10)).await.unwrap();
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
