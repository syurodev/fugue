//! What a later refresh does: what is kept, what is left alone for a while, what is asked again,
//! the bounds of one refresh, and what the user dismissed.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::Clock;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_storage::db_error;
use fugue_workitems::LinkTargetKind;

use super::{link_branch, listed, refresh, repository, write, Rig, CONFIG, WAIT};
use crate::services::served::until;
use crate::services::workitems::gh::Limits;
use crate::services::workitems::rpc;
use crate::services::workitems::WorkItemHost;

impl Rig {
    pub(super) fn list_calls(&self) -> usize {
        self.calls().iter().filter(|call| call.starts_with("pr list")).count()
    }
}

/// How many items the request `number` of the made-up repository is linked to.
pub(super) async fn linked_to(work: &WorkItemHost, number: u32) -> usize {
    let reference = format!("acme/app#{number}");
    work.items.linked_items(LinkTargetKind::Pr, &reference, 100).await.unwrap().len()
}

/// The user's dismissal of the first request from an item.
fn dismissal(item: &str) -> pb::DismissLinkRequest {
    pb::DismissLinkRequest {
        item_id: item.to_owned(),
        target_kind: pb::WorkItemLinkTargetKind::WORK_ITEM_LINK_TARGET_KIND_PR.into(),
        target_ref: "acme/app#1".to_owned(),
        ..Default::default()
    }
}

#[tokio::test]
async fn one_repository_is_listed_once_a_minute_whichever_item_asks() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let (first, second) = (rig.item(&work, "One").await.item_id, rig.item(&work, "Two").await.item_id);
    refresh(&work, &[&first]).await;
    refresh(&work, &[&second]).await;
    assert_eq!(rig.list_calls(), 1);
    clock.advance(Duration::from_secs(60));
    refresh(&work, &[&first]).await;
    assert_eq!(rig.list_calls(), 2);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_repository_that_failed_is_left_alone_for_a_while() {
    let rig = Rig::new().await;
    rig.answers("broken", "");
    let (work, clock) = rig.service(WAIT, &[]);
    let mut ids = Vec::new();
    for title in ["One", "Two", "Three"] {
        ids.push(rig.item(&work, title).await.item_id);
    }
    refresh(&work, &[&ids[0]]).await;
    clock.advance(Duration::from_secs(29));
    refresh(&work, &[&ids[1]]).await;
    assert_eq!(rig.list_calls(), 1);
    clock.advance(Duration::from_secs(1));
    refresh(&work, &[&ids[2]]).await;
    assert_eq!(rig.list_calls(), 2);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_refresh_out_of_time_starts_no_more_gh_and_the_left_go_first_next() {
    let rig = Rig::new().await;
    let other = rig.host.path("repo2");
    repository(&other, true);
    rig.add_root("zz", &other).await;
    let asked = || std::fs::read_to_string(other.join(".fake-gh/calls")).unwrap_or_default();
    let time = Arc::new(Set(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600))));
    let limits = Limits { wait: WAIT, hard: WAIT, refresh: Duration::from_secs(3) };
    let work = rig.service_with(limits, &[], time.clone());
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("slow-list", "5");
    refresh(&work, &[&id]).await;
    assert!(!asked().contains("pr list"), "{}", asked());

    time.advance(61);
    rig.answers("slow-list", "5");
    refresh(&work, &[&id]).await;
    assert!(asked().contains("pr list"), "{}", asked());
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn one_refresh_asks_for_at_most_thirty_two_branches() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    for n in 0..40 {
        link_branch(&work, &id, &format!("app:b{n}")).await;
    }
    refresh(&work, &[&id]).await;
    assert_eq!(rig.calls().iter().filter(|call| call.contains("--head=")).count(), 32);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_request_with_a_key_that_has_nowhere_to_go_is_looked_at_again_only_after_a_while() {
    let rig = Rig::new().await;
    // With two sites a key that names nothing yet is not made: it is not known which.
    let two = CONFIG.replace("sites = [\"acme.atlassian.net\"]", "sites = [\"acme.atlassian.net\", \"second.atlassian.net\"]");
    write(&rig.host.path("home/Fugue/config.toml"), &two);
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "PAY-2 later")));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 1);
    // The item of the other key is made only now.
    rig.item(&work, "Later").await;
    clock.advance(Duration::from_secs(10 * 60 - 1));
    refresh(&work, &[&id]).await;
    assert_eq!((rig.list_calls(), linked_to(&work, 1).await), (2, 1));
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 2);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_request_already_seen_is_not_looked_up_again() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 1);
    // A lookup would make the link again.
    let drop = "DELETE FROM work_item_links WHERE target_kind = 'pr'";
    rig.host.core.store.call(move |conn| conn.execute(drop, []).map_err(|err| db_error("drop", err))).await.unwrap();
    clock.advance(Duration::from_secs(20 * 60));
    refresh(&work, &[&id]).await;
    assert_eq!((rig.list_calls(), linked_to(&work, 1).await), (2, 0));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_refresh_under_a_locked_vault_links_nothing_and_a_later_one_does() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.host.core.vault.lock();
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 0);
    rig.host.unlock(&rig.app).await;
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 1);
    work.close(WAIT).await;
    rig.stop().await;
}

/// A clock that can be set back.
struct Set(Mutex<SystemTime>);

impl Set {
    fn advance(&self, seconds: u64) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) += Duration::from_secs(seconds);
    }
}

impl Clock for Set {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[tokio::test]
async fn a_clock_set_back_makes_what_is_held_old() {
    let rig = Rig::new().await;
    let time = Arc::new(Set(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600))));
    let work = rig.service_with(Limits::waiting(WAIT), &[], time.clone());
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    assert!(refresh(&work, &[&id]).await.is_empty());
    *time.0.lock().unwrap() -= Duration::from_secs(3600);
    assert_eq!(refresh(&work, &[&id]).await.len(), 1);
    assert_eq!(rig.list_calls(), 2);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_dismissed_request_is_shown_no_more_by_that_item() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let work = Arc::new(work);
    let (first, other) = (rig.item(&work, "One").await.item_id, rig.item(&work, "Two").await.item_id);
    link_branch(&work, &other, "app:feat/PAY-1-x").await;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    refresh(&work, &[&first, &other]).await;
    let shown = || (work.prs.of(&first).len(), work.prs.of(&other).len());
    assert_eq!(shown(), (1, 1));

    rpc::dismiss(Arc::clone(&work), dismissal(&first)).await.unwrap();
    assert_eq!(shown(), (0, 1), "at once");
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&first, &other]).await;
    assert_eq!(shown(), (0, 1));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_request_dismissed_while_gh_runs_does_not_come_back() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let work = Arc::new(work);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    refresh(&work, &[&id]).await;
    assert_eq!(work.prs.of(&id).len(), 1);

    clock.advance(Duration::from_secs(61));
    rig.answers("slow-list", "3");
    work.prs.schedule(vec![id.clone()]).unwrap();
    until("gh was asked for the list", || rig.list_calls() == 2).await;
    rpc::dismiss(Arc::clone(&work), dismissal(&id)).await.unwrap();
    assert!(!rig.repo.join(".fake-gh/finished").exists(), "the list was still being read");
    until("the refresh", || work.prs.idle()).await;
    assert!(work.prs.of(&id).is_empty());
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn unknown_ids_are_told_of_in_one_line() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let ids: Vec<String> = (0..50).map(|n| format!("no-item-{n}")).collect();
    refresh(&work, &ids.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let log = rig.host.log();
    assert_eq!(log.matches("items to refresh were not read").count(), 1);
    assert_eq!(log.matches("work items:").count(), 1, "{log}");
    work.close(WAIT).await;
    rig.stop().await;
}
