//! The automatic writes: all of one or none, and none after a lock or without the link that
//! allows them.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::errcode::Code;

use super::store::refused;
use super::Fixture;
use crate::{AutoItem, AutoLink, DismissInput, LinkSource, LinkState, LinkTargetKind, Snapshot, SnapshotSource, StatusCategory, WorkItem};

fn issue(key: &str, state: LinkState) -> AutoLink {
    AutoLink {
        item: AutoItem::Jira { workspace_id: "ws-1".into(), site: "acme.atlassian.net".into(), key: key.into() },
        targets: vec![(LinkTargetKind::Branch, "repo-a:feat/x".into()), (LinkTargetKind::Session, "s-1".into())],
        source: LinkSource::Branch,
        state,
    }
}

async fn item_of(fixture: &Fixture, key: &str) -> Option<WorkItem> {
    match fixture.items.find_jira_by_key(key).await.unwrap().first() {
        Some(found) => Some(fixture.items.get_work_item(&found.item_id).await.unwrap()),
        None => None,
    }
}

#[tokio::test]
async fn an_item_and_its_links_are_made_together_or_not_at_all() {
    let fixture = Fixture::unlocked().await;
    let under = fixture.vault.snapshot();
    assert!(fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under.clone()).await.unwrap());
    assert_eq!(item_of(&fixture, "ENG-1").await.unwrap().links.len(), 2);
    assert_eq!(fixture.events.0.lock().unwrap().len(), 3);

    fixture.sql("CREATE TRIGGER no_links BEFORE INSERT ON work_item_links BEGIN SELECT RAISE(ABORT, 'no'); END").await;
    assert!(fixture.items.link_automatically(issue("ENG-2", LinkState::Linked), under).await.is_err());
    assert!(item_of(&fixture, "ENG-2").await.is_none(), "an item without its link stayed");
    assert_eq!(fixture.events.0.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn nothing_is_linked_automatically_after_a_lock() {
    let fixture = Fixture::unlocked().await;
    let under = fixture.vault.snapshot();
    fixture.lock_vault_before_the_next_answer();
    let during = fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under.clone()).await;
    refused(during, Code::FailedPrecondition);
    // Locked and unlocked again is not the vault the text was read under.
    fixture.unlock().await;
    refused(fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under).await, Code::FailedPrecondition);
    assert!(item_of(&fixture, "ENG-1").await.is_none());
    fixture.vault.lock();
    let locked = fixture.vault.snapshot();
    refused(fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), locked).await, Code::FailedPrecondition);
    assert!(fixture.events.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_automatic_link_confirms_a_suggestion_and_leaves_any_other_link() {
    let fixture = Fixture::unlocked().await;
    let under = fixture.vault.snapshot();
    fixture.items.link_automatically(issue("ENG-1", LinkState::Suggested), under.clone()).await.unwrap();
    assert!(!fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under.clone()).await.unwrap());
    let item = item_of(&fixture, "ENG-1").await.unwrap();
    assert!(item.links.iter().all(|link| link.state == LinkState::Linked));
    let told = fixture.events.0.lock().unwrap().len();
    fixture.clock.fake.advance(Duration::from_secs(60));
    fixture.items.link_automatically(issue("ENG-1", LinkState::Suggested), under.clone()).await.unwrap();
    assert_eq!(item_of(&fixture, "ENG-1").await.unwrap().links, item.links);
    assert_eq!(fixture.events.0.lock().unwrap().len(), told);

    let dismiss = DismissInput { item_id: item.item_id.clone(), target_kind: LinkTargetKind::Session, target_ref: "s-1".into() };
    fixture.items.dismiss_link(dismiss).await.unwrap();
    fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under).await.unwrap();
    let session = fixture.items.link_state(&item.item_id, LinkTargetKind::Session, "s-1").await.unwrap();
    assert_eq!(session, Some(LinkState::Dismissed));
}

fn read(title: &str, at: u64) -> Snapshot {
    Snapshot {
        source: SnapshotSource::Transcript,
        status_name: "In Progress".into(),
        status_category: StatusCategory::InProgress,
        fetched_at: UNIX_EPOCH + Duration::from_secs(at),
        title: title.into(),
        assignee: String::new(),
        fields: BTreeMap::new(),
    }
}

#[tokio::test]
async fn a_snapshot_of_a_session_is_written_only_while_it_is_linked() {
    let fixture = Fixture::unlocked().await;
    let under = fixture.vault.snapshot();
    fixture.items.link_automatically(issue("ENG-1", LinkState::Linked), under.clone()).await.unwrap();
    let id = item_of(&fixture, "ENG-1").await.unwrap().item_id;
    let title = || async { fixture.items.get_work_item(&id).await.unwrap().snapshot.map(|kept| kept.title) };
    let items = &fixture.items;
    items.upsert_snapshot_from(&id, read("another's", 1), "s-2", under.clone()).await.unwrap();
    assert_eq!(title().await, None);
    items.upsert_snapshot_from(&id, read("first", 2), "s-1", under.clone()).await.unwrap();
    assert_eq!(title().await.as_deref(), Some("first"));

    fixture.vault.lock();
    fixture.unlock().await;
    refused(items.upsert_snapshot_from(&id, read("late", 3), "s-1", under).await, Code::FailedPrecondition);

    let under = fixture.vault.snapshot();
    let revision = items.get_work_item(&id).await.unwrap().revision;
    let dismiss = DismissInput { item_id: id.clone(), target_kind: LinkTargetKind::Session, target_ref: "s-1".into() };
    items.dismiss_link(dismiss).await.unwrap();
    items.upsert_snapshot_from(&id, read("dismissed", 4), "s-1", under).await.unwrap();
    assert_eq!((title().await.as_deref(), items.get_work_item(&id).await.unwrap().revision), (Some("first"), revision));
}
