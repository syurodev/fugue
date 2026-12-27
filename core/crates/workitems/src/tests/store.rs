//! The protections of the writes: one transaction, a lock under way, a caller that goes away and
//! the bounds.

use std::pin::pin;
use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;
use serde_json::Value;

use super::{start, Fixture};
use crate::{
    ChangesError, CreateLocalInput, DismissInput, Failure, LinkInput, LinkSource, LinkState, LinkTargetKind, ListFilter, Snapshot,
    SnapshotSource, StatusCategory, StepInput, JOURNAL_RETENTION,
};

fn step(content: &str) -> StepInput {
    StepInput { content: content.into(), ..Default::default() }
}

fn link(item_id: &str, target_ref: &str) -> LinkInput {
    LinkInput {
        item_id: item_id.into(),
        target_kind: LinkTargetKind::Session,
        target_ref: target_ref.into(),
        source: LinkSource::Prompt,
        state: LinkState::Linked,
    }
}

fn snapshot(title: &str) -> Snapshot {
    Snapshot {
        source: SnapshotSource::OAuth,
        status_name: "Done".into(),
        status_category: StatusCategory::Done,
        fetched_at: std::time::UNIX_EPOCH,
        title: title.into(),
        assignee: String::new(),
        fields: Default::default(),
    }
}

fn input(title: &str) -> CreateLocalInput {
    CreateLocalInput { workspace_id: "ws-1".into(), title: title.into(), ..Default::default() }
}

#[track_caller]
pub(super) fn refused<T: std::fmt::Debug>(result: Result<T, Failure>, code: Code) -> String {
    let failure = result.unwrap_err();
    assert_eq!(failure.code(), code, "{failure}");
    failure.to_string()
}

/// A local item `id-1` with a step, a note and a root, and a Jira item.
async fn worked_on() -> (Fixture, String) {
    let fixture = Fixture::unlocked().await;
    let local = fixture.local("title").await;
    fixture.items.update_steps(&local.item_id, 1, vec![step("one")]).await.unwrap();
    fixture.items.update_note(&local.item_id, 0, "note".into()).await.unwrap();
    fixture.items.set_roots(&local.item_id, 2, vec!["repo-a".into()]).await.unwrap();
    let (jira, _) = fixture.items.get_or_create_jira_item("ws-1", "a.example", "AB-1").await.unwrap();
    (fixture, jira.item_id)
}

#[tokio::test]
async fn a_write_that_cannot_record_its_change_writes_nothing() {
    let (fixture, jira) = worked_on().await;
    let items = &fixture.items;
    let (before, events) = (fixture.rows().await, fixture.events.0.lock().unwrap().len());
    fixture.sql("CREATE TRIGGER refuse BEFORE INSERT ON work_item_events BEGIN SELECT RAISE(ABORT, 'refused'); END").await;

    refused(items.create_local_item(input("new")).await, Code::Internal);
    refused(items.get_or_create_jira_item("ws-1", "a.example", "AB-2").await, Code::Internal);
    refused(items.upsert_snapshot(&jira, snapshot("s")).await, Code::Internal);
    refused(items.update_steps("id-1", 3, vec![step("two")]).await, Code::Internal);
    refused(items.update_note("id-1", 1, "other".into()).await, Code::Internal);
    refused(items.set_local_status("id-1", 3, StatusCategory::Done).await, Code::Internal);
    refused(items.archive_work_item("id-1", 3).await, Code::Internal);
    refused(items.set_roots("id-1", 3, vec!["repo-b".into()]).await, Code::Internal);
    refused(items.link_item(link("id-1", "s")).await, Code::Internal);
    let dismiss = DismissInput { item_id: "id-1".into(), target_kind: LinkTargetKind::Session, target_ref: "s".into() };
    refused(items.dismiss_link(dismiss).await, Code::Internal);
    refused(items.record_pr_updated("id-1").await, Code::Internal);

    assert_eq!(fixture.rows().await, before);
    assert_eq!(fixture.events.0.lock().unwrap().len(), events);
}

#[tokio::test]
async fn a_lock_between_sealing_and_committing_writes_nothing() {
    let (fixture, jira) = worked_on().await;
    let items = &fixture.items;
    let (before, events) = (fixture.rows().await, fixture.events.0.lock().unwrap().len());
    // The clock is read after the content is sealed and before the commit.
    fixture.clock.lock_vault_on_next_read();
    refused(items.create_local_item(input("new")).await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.clock.lock_vault_on_next_read();
    refused(items.update_steps("id-1", 3, vec![step("two")]).await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.clock.lock_vault_on_next_read();
    refused(items.update_note("id-1", 1, "other".into()).await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.clock.lock_vault_on_next_read();
    refused(items.upsert_snapshot(&jira, snapshot("s")).await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.clock.lock_vault_on_next_read();
    refused(items.get_or_create_jira_item("ws-1", "a.example", "AB-2").await, Code::FailedPrecondition);
    fixture.unlock().await;
    assert_eq!(fixture.rows().await, before);
    assert_eq!(fixture.events.0.lock().unwrap().len(), events);

    // A change of an item answers with its content, which a lock under way withholds too.
    fixture.clock.lock_vault_on_next_read();
    refused(items.set_local_status("id-1", 3, StatusCategory::Done).await, Code::FailedPrecondition);
    fixture.unlock().await;
    assert_eq!(fixture.rows().await, before);
}

#[tokio::test]
async fn a_lock_under_way_withholds_the_answer() {
    let (fixture, _) = worked_on().await;
    let items = &fixture.items;
    fixture.lock_vault_before_the_next_answer();
    refused(items.get_work_item("id-1").await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.lock_vault_before_the_next_answer();
    refused(items.list_work_items_page(ListFilter::default()).await, Code::FailedPrecondition);
    fixture.unlock().await;
    fixture.lock_vault_before_the_next_answer();
    refused(items.topic_snapshot().await, Code::FailedPrecondition);
    fixture.unlock().await;
    // The Jira item that is already there.
    fixture.lock_vault_before_the_next_answer();
    refused(items.get_or_create_jira_item("ws-1", "a.example", "AB-1").await, Code::FailedPrecondition);
}

#[tokio::test]
async fn emptying_the_note_or_the_steps_is_refused_while_locked() {
    let (fixture, _) = worked_on().await;
    let before = fixture.rows().await;
    fixture.vault.lock();
    refused(fixture.items.update_note("id-1", 1, String::new()).await, Code::FailedPrecondition);
    refused(fixture.items.update_steps("id-1", 3, Vec::new()).await, Code::FailedPrecondition);
    fixture.unlock().await;
    assert_eq!(fixture.rows().await, before);
}

#[tokio::test]
async fn roots_are_not_written_over_a_change_made_while_they_were_checked() {
    let (fixture, _) = worked_on().await;
    let (release, gate) = tokio::sync::oneshot::channel();
    *fixture.roots.gate.lock().unwrap() = Some(gate);
    let mut roots = pin!(fixture.items.set_roots("id-1", 3, vec!["repo-b".into()]));
    // The revision is read, then the checker holds the call.
    while fixture.roots.gate.lock().unwrap().is_some() {
        assert!(!start(roots.as_mut()).await);
        tokio::task::yield_now().await;
    }
    fixture.items.set_local_status("id-1", 3, StatusCategory::Done).await.unwrap();
    release.send(()).unwrap();
    assert_eq!(
        refused(roots.await, Code::WorkitemsRevisionConflict),
        "workitems.revision_conflict: work item revision conflict (current 4)"
    );
    assert_eq!(fixture.items.get_work_item("id-1").await.unwrap().roots, ["repo-a"]);
}

#[tokio::test]
async fn a_checker_that_fails_or_a_caller_that_goes_away_writes_no_root() {
    let (fixture, _) = worked_on().await;
    let before = fixture.rows().await;
    fixture.roots.fail.store(true, Ordering::SeqCst);
    let message = refused(fixture.items.set_roots("id-1", 3, vec!["repo-b".into()]).await, Code::Internal);
    assert!(message.starts_with("internal: check workspace root"), "{message}");
    fixture.roots.fail.store(false, Ordering::SeqCst);

    let (_release, gate) = tokio::sync::oneshot::channel();
    *fixture.roots.gate.lock().unwrap() = Some(gate);
    {
        let mut roots = pin!(fixture.items.set_roots("id-1", 3, vec!["repo-b".into()]));
        while fixture.roots.gate.lock().unwrap().is_some() {
            assert!(!start(roots.as_mut()).await);
            tokio::task::yield_now().await;
        }
    }
    assert_eq!(fixture.rows().await, before);
}

#[tokio::test]
async fn a_queued_write_ends_and_tells_its_change_when_its_caller_goes_away() {
    let fixture = Fixture::unlocked().await;
    let release = fixture.hold_storage().await;
    {
        let mut create = pin!(fixture.items.create_local_item(input("dropped")));
        assert!(!start(create.as_mut()).await);
    }
    release.send(()).unwrap();
    assert_eq!(fixture.items.get_work_item("id-1").await.unwrap().title, "dropped");
    assert_eq!(fixture.events.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn creations_at_once_get_keys_of_their_own() {
    let fixture = Fixture::unlocked().await;
    let creations: Vec<_> = (0..12)
        .map(|_| {
            let items = fixture.items.clone();
            tokio::spawn(async move { items.create_local_item(input("t")).await.unwrap().board_key })
        })
        .collect();
    let mut keys = std::collections::BTreeSet::new();
    for creation in creations {
        keys.insert(creation.await.unwrap());
    }
    assert_eq!(keys.len(), 12);
    assert_eq!(fixture.items.get_board("ws-1").await.unwrap().next_number, 13);
    // The news is in the order of the writes.
    let sequences: Vec<u64> = fixture.events.0.lock().unwrap().iter().map(|change| change.sequence).collect();
    assert_eq!(sequences, (1..=12).collect::<Vec<_>>());
}

#[tokio::test]
async fn the_step_ids_of_one_list_are_its_own() {
    let (fixture, _) = worked_on().await;
    let taken = fixture.items.get_work_item("id-1").await.unwrap().steps[0].step_id.clone();
    let other = fixture.local("other").await;
    let before = fixture.rows().await;
    let named = |step_id: &str| StepInput { step_id: step_id.into(), done: false, content: "c".into() };
    let twice = fixture.items.update_steps("id-1", 3, vec![named("x"), named("x")]).await;
    assert_eq!(refused(twice, Code::InvalidArgument), "invalid_argument: a step_id is named twice");
    let foreign = fixture.items.update_steps(&other.item_id, 1, vec![named(&taken)]).await;
    assert_eq!(refused(foreign, Code::InvalidArgument), "invalid_argument: a step_id belongs to another work item");
    assert_eq!(fixture.rows().await, before);
}

#[tokio::test]
async fn an_empty_note_clears_the_note() {
    let (fixture, _) = worked_on().await;
    let cleared = fixture.items.update_note("id-1", 1, String::new()).await.unwrap();
    assert_eq!((cleared.revision, cleared.markdown.as_str()), (2, ""));
    let note = fixture.items.get_work_item("id-1").await.unwrap().note.unwrap();
    assert_eq!((note.revision, note.markdown.as_str()), (2, ""));
}

#[tokio::test]
async fn what_is_too_long_or_too_many_is_refused_and_nothing_is_written() {
    let (fixture, jira) = worked_on().await;
    let items = &fixture.items;
    let before = fixture.rows().await;
    let long = |length: usize| "a".repeat(length);
    let invalid = Code::InvalidArgument;

    refused(items.create_local_item(CreateLocalInput { workspace_id: long(257), title: "t".into(), ..Default::default() }).await, invalid);
    refused(items.get_or_create_jira_item("ws-1", &long(254), "AB-9").await, invalid);
    refused(items.link_item(link("id-1", &long(8 * 1024 + 1))).await, invalid);
    refused(items.link_item(link(&long(257), "s")).await, invalid);
    refused(items.set_roots("id-1", 3, vec!["repo-a".into(); 257]).await, invalid);
    refused(items.set_roots("id-1", 3, vec![format!("repo-{}", long(512))]).await, invalid);
    refused(items.update_steps("id-1", 3, vec![StepInput { step_id: long(257), done: false, content: "c".into() }]).await, invalid);
    for over in [
        Snapshot { title: long(4097), ..snapshot("t") },
        Snapshot { status_name: long(257), ..snapshot("t") },
        Snapshot { assignee: long(1025), ..snapshot("t") },
        Snapshot { fields: [("f".to_owned(), long(4097))].into(), ..snapshot("t") },
        Snapshot { fields: [(long(257), "v".to_owned())].into(), ..snapshot("t") },
        Snapshot { fields: (0..33).map(|n| (n.to_string(), "v".to_owned())).collect(), ..snapshot("t") },
    ] {
        refused(items.upsert_snapshot(&jira, over).await, invalid);
    }
    let cursor = ListFilter { cursor: long(769), ..Default::default() };
    refused(items.list_work_items_page(cursor).await, invalid);
    assert_eq!(fixture.rows().await, before);

    // The largest of each is taken.
    let largest = Snapshot {
        title: long(4096),
        assignee: long(1024),
        fields: (0..32).map(|n| (format!("{n}{}", long(254)), "\u{1}".repeat(4096))).collect(),
        ..snapshot("t")
    };
    items.upsert_snapshot(&jira, largest).await.unwrap();
}

#[tokio::test]
async fn a_page_holds_200_items_at_the_most() {
    let fixture = Fixture::unlocked().await;
    fixture
        .sql(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 201)
             INSERT INTO work_items (item_id, kind, external_key, external_site, board_key, workspace_id,
                 status_category, archived_at, revision, created_at, updated_at, sealed)
             SELECT printf('n%03d', i), 'jira', 'AB-' || i, 'a.example', '', 'ws-1', 'todo', NULL, 1, i, i, x'' FROM n",
        )
        .await;
    for limit in [0, 200, 100_000] {
        let page = fixture.items.list_work_items_page(ListFilter { limit, ..Default::default() }).await.unwrap();
        assert_eq!(page.items.len(), 200, "{limit}");
        let rest = ListFilter { cursor: page.next_cursor, ..Default::default() };
        let rest = fixture.items.list_work_items_page(rest).await.unwrap();
        assert_eq!((rest.items.len(), rest.next_cursor.as_str()), (1, ""));
    }
    assert_eq!(fixture.items.topic_snapshot().await.unwrap().items.len(), 200);
}

#[tokio::test]
async fn the_journal_keeps_its_last_rows_and_says_when_a_reader_is_behind_them() {
    let fixture = Fixture::unlocked().await;
    let item = fixture.local("t").await;
    fixture
        .sql(
            "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < 4096)
             INSERT INTO work_item_events (seq, item_id, workspace_id, kind, at) SELECT i, 'id-1', 'ws-1', 'k', 0 FROM n",
        )
        .await;
    fixture.items.record_pr_updated(&item.item_id).await.unwrap();
    fixture.items.record_pr_updated(&item.item_id).await.unwrap();
    let count = fixture.rows().await["work_item_events"].as_array().map_or(0, Vec::len);
    assert_eq!(count, usize::try_from(JOURNAL_RETENTION).unwrap());
    // The oldest row is 3: a reader at 2 misses none, one at 1 misses row 2.
    assert!(matches!(fixture.items.changes_since(1).await, Err(ChangesError::TooOld)));
    assert_eq!(fixture.items.changes_since(2).await.unwrap().len(), count);
    assert_eq!(fixture.items.changes_since(0).await.unwrap().len(), count);
    assert!(fixture.items.changes_since(u64::MAX).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_word_this_build_does_not_know_fails_the_read() {
    let (fixture, _) = worked_on().await;
    fixture.sql("PRAGMA ignore_check_constraints = ON; UPDATE work_items SET kind = 'other' WHERE item_id = 'id-1'").await;
    refused(fixture.items.get_work_item("id-1").await, Code::Internal);
    refused(fixture.items.list_work_items_page(ListFilter::default()).await, Code::Internal);
}

#[tokio::test]
async fn no_debug_output_prints_what_is_sealed() {
    let fixture = Fixture::unlocked().await;
    let item = fixture.local("zz-title").await;
    fixture.items.update_steps(&item.item_id, 1, vec![step("zz-step")]).await.unwrap();
    fixture.items.update_note(&item.item_id, 0, "zz-note".into()).await.unwrap();
    let (jira, _) = fixture.items.get_or_create_jira_item("ws-1", "a.example", "AB-1").await.unwrap();
    let secret = Snapshot { assignee: "zz-who".into(), fields: [("f".into(), "zz-field".into())].into(), ..snapshot("zz-snapshot") };
    fixture.items.upsert_snapshot(&jira.item_id, secret).await.unwrap();
    let shown = format!(
        "{:?}{:?}{:?}{:?}{:?}",
        fixture.items.get_work_item(&item.item_id).await.unwrap(),
        fixture.items.get_work_item(&jira.item_id).await.unwrap(),
        fixture.items.list_work_items_page(ListFilter::default()).await.unwrap(),
        input("zz-input"),
        step("zz-input"),
    );
    assert!(!shown.contains("zz-"), "{shown}");
    assert_ne!(fixture.rows().await, Value::Null);
}
