//! Protected content, append-only storage, purge and the limits.

use std::fs;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;

use super::*;
use crate::{refusal_of, Refusal};

const MARKER: &str = "planted-vendor-marker-9a36";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

/// A turn and an item of every protected kind of content, each holding the marker.
async fn plant(fixture: &Fixture, session: &str) {
    fixture.session(session).await;
    let mut tool = item("i", "tool_call", ItemMetadata { status: "pending".into(), ..ItemMetadata::default() });
    let content = Some(Secret::new(MARKER.as_bytes().to_vec()));
    let tool_item = tool.item.as_mut().unwrap();
    (tool_item.content, tool_item.raw) = (content.clone(), content);
    tool.payload = Some(Secret::new(MARKER.as_bytes().to_vec()));
    tool.title = Secret::new(MARKER.to_owned());
    assert_eq!(fixture.vendor.append_batch(session, 1, vec![turn("t"), tool]).await.unwrap(), 3);
}

#[tokio::test]
async fn protected_content_is_sealed_and_never_printed() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    plant(&fixture, "s").await;
    let database = fs::read(dir.path().join(fugue_storage::DB_FILE_NAME)).unwrap();
    assert!(!contains(&database, MARKER.as_bytes()));
    let info = fixture.vendor.snapshot("s").await.unwrap();
    assert_eq!(fixture.vendor.session_title(&info).await.unwrap().reveal(), MARKER);
    let (stored, content) = fixture.vendor.read_item("s", "i").await.unwrap();
    assert_eq!(content.as_ref().unwrap().reveal(), MARKER.as_bytes());
    assert!(!format!("{stored:?}{content:?}{:?}", sealed(MARKER.as_bytes())).contains(MARKER));

    fixture.vault.lock();
    assert!(fixture.vendor.session_title(&info).await.is_none());
    let locked = fixture.vendor.open_payload("s", &stored.payload_id).await.unwrap_err();
    assert_eq!((locked.code(), refusal_of(&locked)), (Code::FailedPrecondition, Some(Refusal::VaultLocked)));
    let locked = fixture.vendor.read_item("s", "i").await.unwrap_err();
    assert_eq!(refusal_of(&locked), Some(Refusal::VaultLocked));
    assert!(fixture.vendor.latest_plan_item("s").await.unwrap().is_none());
    assert_eq!(fixture.vendor.stored_item("s", "i").await.unwrap(), stored);
    let refused = fixture.vendor.append("s", 3, sealed(MARKER.as_bytes())).await.unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable);
    assert!(!refused.to_string().contains(MARKER));
    fixture.shutdown().await;
}

#[tokio::test]
async fn only_a_purge_may_change_what_was_appended() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    plant(&fixture, "s").await;
    for statement in [
        "UPDATE vendor_events SET event_type='x'",
        "DELETE FROM vendor_events",
        "UPDATE vendor_payloads SET size=0",
        "DELETE FROM vendor_payloads",
        "UPDATE vendor_session_keys SET wrapped_key=zeroblob(length(wrapped_key))",
        "DELETE FROM vendor_session_keys",
        "INSERT INTO vendor_events(session_id,sequence,event_type,recorded_at) VALUES ('s',9,'x','t')",
    ] {
        assert!(!fixture.execute(statement).await, "{statement}");
    }
    fixture.shutdown().await;
}

const COUNTS: &str = "SELECT 'events ' || session_id FROM vendor_events UNION ALL
    SELECT 'items ' || session_id FROM vendor_transcript_items UNION ALL
    SELECT 'turns ' || session_id FROM vendor_turns UNION ALL
    SELECT 'payloads ' || session_id FROM vendor_payloads UNION ALL
    SELECT 'keys ' || session_id FROM vendor_session_keys UNION ALL
    SELECT 'sessions ' || session_id FROM vendor_sessions UNION ALL
    SELECT 'changes ' || session_id FROM vendor_session_changes UNION ALL
    SELECT 'purges ' || session_id FROM vendor_purges ORDER BY 1";

#[tokio::test]
async fn purge_removes_exactly_one_session_and_its_key() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    plant(&fixture, "keep").await;
    plant(&fixture, "gone").await;
    let wrapped = fixture
        .store
        .call(|conn| {
            conn.query_row("SELECT wrapped_key FROM vendor_session_keys WHERE session_id='gone'", [], |row| row.get::<_, Vec<u8>>(0))
                .map_err(|err| fugue_storage::db_error("read", err))
        })
        .await
        .unwrap();
    let before = fixture.column(COUNTS).await;
    let item = fixture.vendor.stored_item("gone", "i").await.unwrap();
    // No vault is needed to revoke.
    fixture.vault.lock();
    fixture.vendor.purge_session("gone").await.unwrap();
    let after = fixture.column(COUNTS).await;
    let expected: Vec<&String> = before.iter().filter(|row| !row.ends_with(" gone") || row.starts_with("changes ")).collect();
    let without_barrier: Vec<&String> = after.iter().filter(|row| !row.starts_with("purges ")).collect();
    assert_eq!(without_barrier, expected);
    assert!(after.contains(&"purges gone".to_owned()));
    let database = fs::read(dir.path().join(fugue_storage::DB_FILE_NAME)).unwrap();
    assert!(!contains(&database, &wrapped));

    for refused in [
        fixture.vendor.append("gone", 3, plain()).await.unwrap_err(),
        fixture.vendor.create_session(session("gone")).await.unwrap_err(),
        fixture.vendor.update_policy("gone", 0, "ask").await.unwrap_err(),
    ] {
        assert_eq!(refusal_of(&refused), Some(Refusal::Purged));
    }
    assert!(fixture.vendor.open_payload("gone", &item.payload_id).await.is_err());
    // Purging again changes nothing.
    fixture.vendor.purge_session("gone").await.unwrap();
    assert_eq!(fixture.column(COUNTS).await, after);
    fixture.shutdown().await;
    // The row, not only the memory of this process, is the barrier.
    let again = super::fixture(&dir).await;
    let refused = again.vendor.create_session(session("gone")).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::Purged));
    again.shutdown().await;
}

#[tokio::test]
async fn a_purge_that_fails_before_its_commit_keeps_everything() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    plant(&fixture, "s").await;
    let before = fixture.column(COUNTS).await;
    fixture.vendor.context.probe.set_hook(|| Err(crate::error::unavailable("injected")));
    assert!(fixture.vendor.purge_session("s").await.is_err());
    fixture.vendor.context.probe.clear_hook();
    assert_eq!(fixture.column(COUNTS).await, before);
    assert_eq!(fixture.vendor.append("s", 3, sealed(b"still here")).await.unwrap(), 4);
    for id in [String::new(), "x".repeat(129)] {
        assert_eq!(fixture.vendor.purge_session(&id).await.unwrap_err().code(), Code::InvalidArgument);
    }
    fixture.shutdown().await;
}

#[tokio::test]
async fn payload_limits_are_typed_refusals() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let large = vec![0; (1 << 20) + 1];
    assert_eq!(fixture.vendor.append("s", 1, sealed(&large)).await.unwrap_err().code(), Code::InvalidArgument);
    assert!(fixture.execute("UPDATE vendor_sessions SET payload_bytes=(1<<30)-3").await);
    let refused = fixture.vendor.append("s", 1, sealed(b"four")).await.unwrap_err();
    assert_eq!(refusal_of(&refused), Some(Refusal::PayloadLimit));
    assert_eq!(fixture.vendor.append("s", 1, sealed(b"two")).await.unwrap(), 2);
    let missing = fixture.vendor.append("none", 1, sealed(b"x")).await.unwrap_err();
    assert_eq!(refusal_of(&missing), Some(Refusal::SessionNotFound));
    fixture.shutdown().await;
}

#[tokio::test]
async fn invalid_events_are_refused_before_they_join_a_batch() {
    let dir = TempDir::new();
    let fixture = fixture(&dir).await;
    fixture.session("s").await;
    let bad = [
        Event::new("Nonsense"),
        Event { state: "nonsense".into(), ..plain() },
        Event { waiting_reason: "quota".into(), ..plain() },
        Event { process_pid: 3, ..plain() },
        Event { turn_origin: "vendor".into(), ..turn("vendor-nope") },
        Event::new("VendorTurnEnded"),
        Event { permission_mode: "two words".into(), ..plain() },
        Event { title: Secret::new("two\nlines".into()), ..plain() },
        item("i", "nonsense", ItemMetadata::default()),
        item("i", "plan", ItemMetadata { tool: "shell".into(), ..ItemMetadata::default() }),
        item("i", "tool_call", ItemMetadata { status: "nonsense".into(), ..ItemMetadata::default() }),
        item("i", "plan", ItemMetadata { content_truncated: true, ..ItemMetadata::default() }),
    ];
    for event in bad {
        let kind = format!("{event:?}");
        let refused = fixture.vendor.append("s", 1, event).await.unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument, "{kind}");
    }
    assert_eq!(fixture.vendor.append_batch("s", 1, Vec::new()).await.unwrap_err().code(), Code::InvalidArgument);
    assert_eq!(fixture.vendor.context.probe.commits(), 0);
    let closing = Event { state: "closed".into(), ..plain() };
    assert_eq!(fixture.vendor.append("s", 1, closing).await.unwrap_err().code(), Code::InvalidArgument);
    fixture.shutdown().await;
}
