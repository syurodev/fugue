//! What a later refresh makes good: a link a lock kept from being made, keys that are known only
//! now, a change of who is signed in, and news the journal could not take.

use std::time::Duration;

use fugue_storage::db_error;

use super::again::linked_to;
use super::{link_branch, listed, refresh, told, write, Rig, CONFIG, WAIT};

impl Rig {
    async fn sql(&self, statement: &'static str) {
        let run = move |conn: &mut fugue_storage::rusqlite::Connection| conn.execute(statement, []).map_err(|err| db_error("sql", err));
        self.host.core.store.call(run).await.unwrap();
    }
}

#[tokio::test]
async fn what_a_lock_kept_from_being_linked_is_linked_from_the_list_that_is_held() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let (first, second) = (rig.item(&work, "One").await.item_id, rig.item(&work, "Two").await.item_id);
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.host.core.vault.lock();
    refresh(&work, &[&first]).await;
    assert_eq!(linked_to(&work, 1).await, 0);
    rig.host.unlock(&rig.app).await;
    // Within the minute: the repository is not listed again.
    refresh(&work, &[&second]).await;
    assert_eq!((rig.list_calls(), linked_to(&work, 1).await), (1, 1));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn what_a_lock_kept_from_being_linked_is_linked_from_the_branch_that_is_held() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    link_branch(&work, &id, "app:feat/other").await;
    rig.answers("head-feat_other.json", &format!("[{}]", listed(7, "feat/other", "PAY-1 by branch")));
    rig.host.core.vault.lock();
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 7).await, 0);
    rig.host.unlock(&rig.app).await;
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 7).await, 1);
    // Seen now, also when the repository is listed again: no lookup makes the link once more.
    rig.sql("DELETE FROM work_item_links WHERE target_kind = 'pr'").await;
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 7).await, 0);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_request_is_looked_at_again_when_a_project_of_its_key_is_configured() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/x", "OPS-7 fix")));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 0);
    let both = CONFIG.replace("projects = [\"ENG\"]", "projects = [\"ENG\", \"OPS\"]");
    write(&rig.host.path("home/Fugue/config.toml"), &both);
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(linked_to(&work, 1).await, 1);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn signing_out_and_in_is_told_of_every_item_that_shows_requests() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let (first, second) = (rig.item(&work, "One").await.item_id, rig.item(&work, "Two").await.item_id);
    let prs = format!("[{},{}]", listed(1, "feat/PAY-1-x", "one"), listed(2, "feat/PAY-2-x", "two"));
    rig.answers("list.json", &prs);
    refresh(&work, &[&first, &second]).await;
    assert_eq!(told(&work, &first).await, 1);
    // Only the second item is asked about from here on.
    rig.answers("logged-out", "");
    clock.advance(Duration::from_secs(5 * 60));
    refresh(&work, &[&second]).await;
    assert_eq!((told(&work, &first).await, work.prs.of(&first).len()), (2, 0));
    rig.forget("logged-out");
    clock.advance(Duration::from_secs(5 * 60));
    refresh(&work, &[&second]).await;
    assert_eq!((told(&work, &first).await, work.prs.of(&first).len()), (3, 1));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn news_the_journal_could_not_take_is_told_at_the_next_refresh() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.sql("ALTER TABLE work_item_events RENAME TO work_item_events_gone").await;
    refresh(&work, &[&id]).await;
    rig.sql("ALTER TABLE work_item_events_gone RENAME TO work_item_events").await;
    assert_eq!((told(&work, &id).await, work.prs.of(&id).len()), (0, 1));
    // The same requests as before: only what was not told makes it news.
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(told(&work, &id).await, 1);
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(told(&work, &id).await, 1);
    work.close(WAIT).await;
    rig.stop().await;
}
