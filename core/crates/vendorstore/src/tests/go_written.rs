//! A vendor session as the Go host stored it (`storage/testdata/go_written`): the session, the
//! items of its transcript, its events and their sealed payloads, each compared in full.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

use super::*;

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");
/// The turns of the session, in order; 0 stands for no turn.
const TURNS: [&str; 4] =
    ["", "01a2c0db-fd0e-7db5-9943-1a24c5c3c93e", "01a2c0dc-016c-7714-a506-8857604d7067", "01a2c0dc-0320-7965-bdfe-b425f9dfb87d"];
const APPROVAL: &str = "{\"operation_id\":\"vendor:MDFhMmMwZGItZmI3MC03MzBkLWE4M2EtZjU1YjBkZWVkNmZk:MDFhMmMwZGMtMDE2Yy03NzE0LWE1MDYtODg1NzYwNGQ3MDY3:Y2xpLWZpeHR1cmU\",\"method\":\"can_use_tool\",\"request_id\":\"cli-fixture\",\"decision\":\"allow\"}";

/// Kind, turn, revision, metadata and the stored text of an item; empty when it has none.
fn items() -> Vec<(&'static str, usize, i64, ItemMetadata, &'static str)> {
    vec![
        ("user_message", 1, 1, ItemMetadata { origin: "user".into(), ..ItemMetadata::default() }, "{\"Text\":\"go written history of a session\",\"Attachments\":null}"),
        ("reasoning", 1, 1, ItemMetadata { reasoning_state: "plain".into(), ..ItemMetadata::default() }, "{\"Text\":\"weigh both ways\"}"),
        ("assistant_message", 1, 1, ItemMetadata { model: "fake-model".into(), ..ItemMetadata::default() }, "{\"Text\":\"Looking at the files.\"}"),
        ("tool_call", 1, 2, ItemMetadata { tool: "Bash".into(), status: "succeeded".into(), ..ItemMetadata::default() }, "{\"Title\":\"Bash\",\"Input\":\"{\\\"command\\\":\\\"ls -la\\\",\\\"description\\\":\\\"list the files\\\"}\",\"Output\":\"total 0\"}"),
        ("tool_call", 1, 2, ItemMetadata { tool: "Edit".into(), status: "succeeded".into(), ..ItemMetadata::default() }, "{\"Title\":\"Edit\",\"Input\":\"{\\\"file_path\\\":\\\"notes.txt\\\",\\\"old_string\\\":\\\"one\\\",\\\"new_string\\\":\\\"uno\\\"}\",\"Output\":\"updated\"}"),
        ("file_change", 1, 1, ItemMetadata { change_kind: "modify".into(), lines_added: 1, lines_removed: 1, ..ItemMetadata::default() }, "{\"Path\":\"notes.txt\",\"OldPath\":\"\",\"Diff\":\"diff --git a/notes.txt b/notes.txt\\n--- a/notes.txt\\n+++ b/notes.txt\\n-one\\n+uno\\n\"}"),
        ("plan", 1, 1, ItemMetadata { step_count: 2, current_step: 2, ..ItemMetadata::default() }, "{\"Steps\":[\"read the code\",\"change it\"]}"),
        ("notice", 1, 1, ItemMetadata { level: "info".into(), code: "unsupported_event".into(), ..ItemMetadata::default() }, "{\"Text\":\"user/tool_result\"}"),
        ("subagent", 1, 2, ItemMetadata { status: "succeeded".into(), ..ItemMetadata::default() }, "{\"Name\":\"Explore\",\"Description\":\"look around\",\"Result\":\"two callers\"}"),
        ("notice", 1, 1, ItemMetadata { level: "warning".into(), code: "vendor_informational".into(), ..ItemMetadata::default() }, "{\"Text\":\"the disk is nearly full\"}"),
        ("usage", 1, 1, ItemMetadata::default(), ""),
        ("turn_diff", 1, 1, ItemMetadata { status: "complete".into(), ..ItemMetadata::default() }, ""),
        ("user_message", 2, 1, ItemMetadata { origin: "user".into(), ..ItemMetadata::default() }, "{\"Text\":\"contract ask cli-fixture\",\"Attachments\":null}"),
        ("usage", 2, 1, ItemMetadata::default(), ""),
        ("turn_diff", 2, 1, ItemMetadata { status: "complete".into(), ..ItemMetadata::default() }, ""),
        ("user_message", 3, 1, ItemMetadata { origin: "user".into(), ..ItemMetadata::default() }, "{\"Text\":\"contract edit\",\"Attachments\":null}"),
        ("assistant_message", 3, 1, ItemMetadata { model: "fake-model".into(), ..ItemMetadata::default() }, "{\"Text\":\"edited\"}"),
        ("usage", 3, 1, ItemMetadata::default(), ""),
        ("turn_diff", 3, 1, ItemMetadata { status: "complete".into(), lines_added: 3, lines_removed: 1, files_added: 2, files_modified: 1, files_deleted: 1, ..ItemMetadata::default() }, "{\"Files\":[{\"Path\":\"added.txt\",\"Change\":\"add\",\"Added\":1,\"Removed\":0},{\"Path\":\"changed.txt\",\"Change\":\"modify\",\"Added\":1,\"Removed\":0},{\"Path\":\"deleted.txt\",\"Change\":\"delete\",\"Added\":0,\"Removed\":1},{\"Path\":\"deploy.cfg\",\"Change\":\"add\",\"Added\":1,\"Removed\":0}],\"Skipped\":0}"),
        ("notice", 3, 1, ItemMetadata { level: "warning".into(), code: "possible_secret".into(), finding_count: 1, finding_files: 1, ..ItemMetadata::default() }, "{\"Text\":\"Possible secrets in lines added this turn: 1 in 1 files. Values are masked.\\n- aws-access-key deploy.cfg:1 AKIA…WX\\n\"}"),
    ]
}

/// Type, state, turn, item kind, outcome, stop proof and item revision of an event.
type Recorded = (&'static str, &'static str, usize, &'static str, &'static str, &'static str, i64);

const EVENTS: [Recorded; 38] = [
    ("VendorSessionStarted", "", 0, "", "", "", 0),
    ("VendorSessionStateChanged", "ready", 0, "", "", "", 0),
    ("VendorSessionStateChanged", "ready", 0, "", "", "", 0),
    ("VendorSessionStateChanged", "", 0, "", "", "", 0),
    ("VendorSessionStateChanged", "ready", 0, "", "", "", 0),
    ("VendorTurnStarted", "running", 1, "", "", "", 0),
    ("TranscriptItemRecorded", "", 0, "user_message", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "reasoning", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "assistant_message", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "tool_call", "", "", 1),
    ("TranscriptItemUpdated", "", 0, "tool_call", "", "", 2),
    ("TranscriptItemRecorded", "", 0, "tool_call", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "file_change", "", "", 1),
    ("TranscriptItemUpdated", "", 0, "tool_call", "", "", 2),
    ("TranscriptItemRecorded", "", 0, "plan", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "notice", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "subagent", "", "", 1),
    ("TranscriptItemUpdated", "", 0, "subagent", "", "", 2),
    ("TranscriptItemRecorded", "", 0, "notice", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "usage", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "turn_diff", "", "", 1),
    ("VendorTurnEnded", "ready", 1, "", "completed", "", 0),
    ("VendorSessionStateChanged", "ready", 0, "", "", "", 0),
    ("VendorTurnStarted", "running", 2, "", "", "", 0),
    ("TranscriptItemRecorded", "", 0, "user_message", "", "", 1),
    ("ApprovalDecided", "", 2, "approval", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "usage", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "turn_diff", "", "", 1),
    ("VendorTurnEnded", "ready", 2, "", "completed", "", 0),
    ("VendorTurnStarted", "running", 3, "", "", "", 0),
    ("TranscriptItemRecorded", "", 0, "user_message", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "assistant_message", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "usage", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "turn_diff", "", "", 1),
    ("TranscriptItemRecorded", "", 0, "notice", "", "", 1),
    ("VendorTurnEnded", "ready", 3, "", "completed", "", 0),
    ("VendorProcessExited", "", 0, "", "", "proved", 0),
    ("VendorSessionClosed", "closed", 0, "", "", "proved", 0),
];

/// The events that recorded a tool call or a subagent before its result, and the text each sealed.
const EARLIER: [(i64, &str); 3] =
    [(10, "d86e9180a3c5b219015518f5a7b87706"), (12, "d5cc05cd9bd83551eee47c1718827da8"), (17, "cf6cc1305c2887849b87ff2dd4013d3d")];

#[tokio::test]
async fn a_session_the_go_host_ran_is_listed_and_its_items_and_events_open() {
    let dir = TempDir::new();
    let database = dir.path().join(fugue_storage::DB_FILE_NAME);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(database).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let fx = fixture(&dir).await;
    let text = |value: Secret<Vec<u8>>| String::from_utf8(value.reveal().clone()).unwrap();

    let sessions = fx.vendor.list_sessions().await.unwrap();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    let stored = [
        &session.vendor,
        &session.account_id,
        &session.role,
        &session.state,
        &session.resume_handle,
        &session.approval_mode,
        &session.close_reason,
        &session.stop_proof,
        &session.workspace_id,
        &session.workspace_root,
        &session.permission_mode,
    ];
    let resume = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    let expected =
        ["claude", "default", "assistant", "closed", resume, "auto", "user_request", "proved", "contract-ws-1", "repo", "default"];
    assert_eq!(stored, expected);
    assert_eq!(fx.vendor.session_title(session).await.unwrap().reveal(), "Go written title");

    let stored = fx.vendor.transcript(&session.id, 0, 100).await.unwrap();
    assert_eq!(stored.len(), items().len());
    for (item, (kind, turn, revision, metadata, content)) in stored.iter().zip(items()) {
        assert_eq!((item.kind.as_str(), item.turn_id.as_str(), item.revision), (kind, TURNS[turn], revision), "{}", item.id);
        assert_eq!(item.metadata, metadata, "{}", item.id);
        let (_, read) = fx.vendor.read_item(&session.id, &item.id).await.unwrap();
        assert_eq!(read.map(text).unwrap_or_default(), content, "{}", item.id);
    }

    let events = fx.vendor.events_since(&session.id, 0, 100).await.unwrap();
    assert_eq!(events.len(), EVENTS.len());
    for (event, expected) in events.iter().zip(EVENTS) {
        let m = &event.metadata;
        let (kind, state, turn, item_kind, outcome, proof, revision) = expected;
        assert_eq!(
            (event.kind.as_str(), m.state.as_str(), m.turn_id.as_str(), m.item_kind.as_str(), m.outcome.as_str(), m.stop_proof.as_str()),
            (kind, state, TURNS[turn], item_kind, outcome, proof),
            "event {}",
            event.sequence
        );
        assert_eq!(m.item_revision, revision, "event {}", event.sequence);
        // An item event names its item and the sealed text of it.
        if let Some(item) = stored.iter().find(|item| item.id == m.item_id) {
            assert_eq!(m.item_turn_id, item.turn_id, "event {}", event.sequence);
            let (mut metadata, mut content_id) = (item.metadata.clone(), item.payload_id.as_str());
            if let Some((_, sealed)) = EARLIER.iter().find(|(sequence, _)| *sequence == event.sequence) {
                (metadata.status, content_id) = ("pending".to_owned(), sealed);
            }
            assert_eq!((m.content_id.as_str(), m.item_metadata.as_ref()), (content_id, Some(&metadata)), "event {}", event.sequence);
        } else {
            assert!(!kind.starts_with("TranscriptItem"), "event {} names no stored item", event.sequence);
        }
        if kind == "ApprovalDecided" {
            assert_eq!(text(fx.vendor.open_payload(&session.id, &event.payload_id).await.unwrap()), APPROVAL);
        }
    }

    // The session goes on: resumed, what this host appends follows what the Go host stored.
    let last = events.last().unwrap().sequence;
    let resumed = Event { state: "starting".to_owned(), ..Event::new("VendorSessionStateChanged") };
    let turn = "01a2c0dd-0000-7000-8000-000000000004";
    let started = Event { turn_id: turn.to_owned(), ..Event::new("VendorTurnStarted") };
    let item = Item {
        id: "rust-said".to_owned(),
        turn_id: turn.to_owned(),
        kind: "assistant_message".to_owned(),
        content: Some(Secret::new(b"{\"Text\":\"added by this host\"}".to_vec())),
        ..Item::default()
    };
    let recorded = Event { item: Some(item), ..Event::new("TranscriptItemRecorded") };
    let appended = fx.vendor.append_batch(&session.id, last, vec![resumed, started, recorded]).await.unwrap();
    assert_eq!(appended, last + 3);
    let all = fx.vendor.transcript(&session.id, 0, 100).await.unwrap();
    assert_eq!(all.len(), items().len() + 1);
    let (added, read) = fx.vendor.read_item(&session.id, "rust-said").await.unwrap();
    assert_eq!((added.turn_id.as_str(), read.map(text).unwrap()), (turn, "{\"Text\":\"added by this host\"}".to_owned()));
    fx.shutdown().await;
}
